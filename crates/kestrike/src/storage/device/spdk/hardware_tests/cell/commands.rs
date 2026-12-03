use std::io::Write;
use std::path::Path;
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::binding::{Binder, Host, Manifest, OwnerLock, Recorded};
use super::channel::{Call, Remote, SOCKET, dial};
use super::device::{Spdk, arena, authorities, finish, no_iommu_allowed, reported, unbound};
use super::exercise::{
    Ended, Exercise, Scene, USAGE, clean, end_record, end_status, identity_serial, in_host_time,
    last_start, open_record, opening, record_name, serial_held, serve, start_reading, start_record,
    started, successor_pattern,
};
use super::inputs::{Base, Reader, Workload};
use super::ledger::{Book, Header, Ledger, MAX_LEDGER};
use super::measure::{
    Admitted, IDENTITY_UNSYNCED, NODE_POLL, Reads, Standing, Steps, Stopped, Untenured, admit,
    bind, clock_us, collides, custody_begun, custody_ended, handed_back, handed_serial, held_to,
    marked, placed, release, state_rule, tagged, unrecorded_read,
};
use super::owner::{FORM, OpenRecord, Opened, Refused, Shape, Storages, open};
use super::pattern::Pattern;
use super::record::Released;
use super::rules::{Case, Event, Opening};
use super::state;
use super::tools::{children_awaited, limits_as_errors, sha256_of};
use super::units::{
    OWNER_CASE, POLL, Systemd, Units, awaited, cased_words, ended, prefix, stop_exit, unit_name,
};
use crate::net::serving::Serving;
use crate::storage::os::clock_ticks;
use crate::storage::owner_fixture::TestPlatform;

const ORDINAL: &str = "ORDINAL";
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

type Var<'v> = &'v dyn Fn(&str) -> Option<String>;

fn usage(why: &str) -> i32 {
    eprintln!("cell: {why}\n{USAGE}");
    2
}

fn failed(why: &str) -> i32 {
    eprintln!("cell: {why}");
    1
}

/// The deadline of one wait: `limit_s` seconds after the clock's reading at the call, so each wait has its own window.
fn window(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) -> Option<u64> {
    clock()?.checked_add(limit_s.checked_mul(1_000_000)?)
}

const NOT_ROOT: &str = "the command runs as root";
const NOT_HOST_PID: &str = "the command runs in the host's PID namespace";

pub(crate) fn ruled_by(base: &Base, owner: u32) -> Result<(), String> {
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
    state_rule(&base.state, owner).map_err(stated)?;
    if !placed(&base.state) {
        return Err(stated("a directory outside /run".to_owned()));
    }
    super::binding::private_state_dir(&base.state, owner)
        .map_err(|shared| stated(format!("{} is writable by another user", shared.display())))
}

/// `ruled` requires effective UID 0 in the initial PID namespace before reading `base.state`.
pub(crate) fn ruled(base: &Base, owner: u32, (euid, host): (u32, &Host)) -> Result<(), String> {
    if euid != 0 {
        return Err(NOT_ROOT.to_owned());
    }
    if !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return Err(NOT_HOST_PID.to_owned());
    }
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
    units.stop(&unit)?;
    while (units.active(&prefix(base))?.iter()).any(|live| live.unit == unit) {
        if !clock().is_some_and(|now| now < limit) {
            return Err(format!("the unit {unit} stayed active past the limit"));
        }
        std::thread::sleep(POLL);
    }
    Ok(())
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

    fn recorded_serial(&self) -> Result<Option<String>, String>;

    fn releases_whole(&self) -> bool {
        true
    }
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

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        super::binding::recorded_serial(Binder::state_dir(self))
    }

    fn releases_whole(&self) -> bool {
        false
    }
}

pub(crate) fn unit_env(var: Var<'_>, ordinal: u64) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = (PASSED.iter())
        .filter_map(|short| Some((Reader::name(short), Reader(var).set(short)?)))
        .collect();
    env.push((Reader::name(ORDINAL), ordinal.to_string()));
    env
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

fn own_euid() -> u32 {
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
    let mut next = None;
    let admitted = admit(base, owner, |lock| {
        let last = last_start(&base.state)
            .map_err(|error| format!("the start history: {:?}", error.kind()))?;
        super::units::none_above(&base.state, last)?;
        next = Some(
            last.checked_add(1)
                .ok_or("the cycle's starts are past u64")?,
        );
        probe(lock)
    });
    let Admitted { device, lock, left } = admitted.map_err(|why| (2, why))?;
    if let Some(left) = left {
        return Err((1, format!("{IDENTITY_UNSYNCED}: {left}")));
    }
    let next = next.ok_or((2, "the start history".to_owned()))?;
    Ok((device, lock, next))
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

pub(crate) fn settle_of(dir: &Path, pair: Option<(String, String)>) -> Settle {
    settle_by(dir, pair, &Host::system())
}

pub(crate) fn settle_by(dir: &Path, pair: Option<(String, String)>, kind: &dyn Reads) -> Settle {
    settle_held(dir, pair, kind).0
}

/// `settle_held` returns [`settle_by`]'s step with the record it read under the owner lock.
pub(crate) fn settle_held(
    dir: &Path,
    pair: Option<(String, String)>,
    kind: &dyn Reads,
) -> (Settle, Option<Recorded>) {
    let held = OwnerLock::acquire(dir)
        .map_err(|error| format!("the owner lock: {:?}", error.kind()))
        .and_then(|lock| {
            let (instance, boot) = pair.ok_or_else(|| "the host's identity".to_owned())?;
            kind.held(&lock, (&instance, &boot))
        });
    let (held, read) = match held {
        Ok(Some((record, current))) => (Ok(Some(current)), Some(record)),
        Ok(None) => (Ok(None), None),
        Err(why) => (Err(why), None),
    };
    if let Ok(Some(false)) = held {
        eprintln!("cell: the mappings file is of an earlier boot: stop reads the block node");
    }
    (settle_step(held), read)
}

/// `within_state` reports whether `path`, as its entry or as the file it resolves to, lies under the state directory
/// `state`.
pub(crate) fn within_state(state: &Path, path: &Path) -> bool {
    let Ok(state) = std::fs::canonicalize(state) else {
        return false;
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

/// Each `(short, path)` of `given` pairs a variable's short name with its input path. `outside_state` refuses a path
/// that [`within_state`] places under `state`, or whose walk [`collides`] with an owned entry of `state` or fails, and
/// names the first refused path's variable. If canonicalizing `state` fails, the error includes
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
    let refused =
        |path: &Path| within_state(&resolved, path) || collides(&resolved, path).unwrap_or(true);
    match given.iter().find(|(_, path)| refused(path)) {
        Some((short, _)) => Err(format!(
            "{}: a path outside the state directory",
            Reader::name(short)
        )),
        None => Ok(()),
    }
}

fn settled(
    binder: &dyn Owner,
    serial: &str,
    whole: Option<&Recorded>,
    limit_us: u64,
) -> (String, Result<(), String>) {
    let dir = binder.state_dir();
    let (step, read) = settle_held(dir, binder.host().instance_and_boot(), binder);
    let whole = whole.or(read.as_ref().filter(|_| binder.releases_whole()));
    settled_by(
        step,
        || release(serial, whole, binder, || limit_us),
        || unrecorded_read(binder, serial),
        (&mut clock_us, limit_us),
    )
}

/// The label and status are independent: a block-node label can accompany an error. A refused release still waits
/// up to `limit_us` for `read` to return a label, and a read with no release settles only where its label is `ok`.
pub(crate) fn settled_by(
    step: Settle,
    release: impl FnOnce() -> Released,
    read: impl FnMut() -> Option<String>,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
) -> (String, Result<(), String>) {
    let refused = match step {
        Settle::Release => match release() {
            Ok(label) => return (label, Ok(())),
            Err(why) => Err(why),
        },
        Settle::Read => Ok(()),
        Settle::Refuse(why) => Err(why),
    };
    let pause = || std::thread::sleep(NODE_POLL);
    match (
        super::measure::awaited(read, clock, limit_us, pause),
        refused,
    ) {
        (Some(label), refused) => {
            let verified = match label.as_str() {
                "ok" => Ok(()),
                other => Err(format!("the volume's block node read {other}")),
            };
            (label, refused.and(verified))
        }
        (None, refused) => {
            let late = "the volume's block node did not return inside the limit";
            let why = refused
                .err()
                .map_or_else(|| late.to_owned(), |why| format!("{why}; {late}"));
            ("Unopened".to_owned(), Err(why))
        }
    }
}

fn released(binder: &dyn Owner, serial: &str, whole: Option<&Recorded>, limit_us: u64) -> bool {
    let settled = settled(binder, serial, whole, limit_us);
    released_by(settled, &mut std::io::stdout().lock())
}

pub(crate) fn released_by(
    (read, released): (String, Result<(), String>),
    out: &mut impl std::io::Write,
) -> bool {
    if let Err(error) = &released {
        eprintln!("cell: {error}");
    }
    let line = serde_json::json!({"kernel_read": read}).to_string();
    let written = tagged(out, "RELEASE", &line);
    if let Err(error) = &written {
        eprintln!("cell: standard output: {:?}", error.kind());
    }
    released.is_ok() && written.is_ok()
}

fn refusal(code: &str) -> OpenRecord {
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
        None => no_iommu || custody_held(dir, ""),
    };
    if held { 1 } else { exit }
}

/// For `Stopped::Unproven(_)`, `yielded` retains `lock` until process exit because the driver may still reach the device.
pub(crate) fn yielded(
    dir: &Path,
    (boot, early): (Option<String>, bool),
    stopped: Stopped,
    lock: OwnerLock,
    release: impl FnOnce() -> Result<(), String>,
) -> bool {
    if matches!(stopped, Stopped::Unproven(_)) {
        let kept = match boot {
            Some(boot) => custody_ended(dir, &boot, early, Ok(((), stopped))),
            None => Err(Untenured::refused(
                "a driver's stop is unproven and the host's boot id is unreadable".to_owned(),
            )),
        };
        match kept {
            Ok((_, Stopped::Unproven(why) | Stopped::Unfinished(why))) => {
                eprintln!("cell: {why}");
            }
            Err(refused) => eprintln!("cell: {}", refused.why()),
            Ok((_, Stopped::Clean)) => {}
        }
        std::mem::forget(lock);
        return false;
    }
    let cleared = match early {
        true => mark_cleared(dir, boot),
        false => took_cleared(dir),
    };
    drop(lock);
    let freed = release().map_err(|error| eprintln!("cell: {error}"));
    match stopped {
        Stopped::Clean => cleared && freed.is_ok(),
        Stopped::Unfinished(why) | Stopped::Unproven(why) => {
            eprintln!("cell: {why}");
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

/// On refusal, `refused_cleared` uses start's took record of `ordinal` and `boot` as proof of custody before
/// attempting to clear the custody mark.
pub(crate) fn refused_cleared(dir: &Path, ordinal: u64, boot: Option<String>) -> bool {
    let name = record_name("took", ordinal);
    let own = boot.as_deref().is_some_and(|boot| {
        let read = state::read(dir, &name);
        read.is_ok_and(|text| text.as_deref() == Some(took_record(ordinal, boot).as_str()))
    });
    if !own {
        eprintln!("cell: the custody mark stays: no {name} of this boot stands");
        return false;
    }
    mark_cleared(dir, boot)
}

pub(crate) fn mark_cleared(dir: &Path, boot: Option<String>) -> bool {
    let Some(boot) = boot else {
        eprintln!("cell: the host's boot id");
        return false;
    };
    if !took_cleared(dir) {
        return false;
    }
    match custody_ended(dir, &boot, true, Ok(((), Stopped::Clean))) {
        Ok((_, Stopped::Clean)) => true,
        Ok((_, Stopped::Unfinished(why) | Stopped::Unproven(why))) => {
            eprintln!("cell: {why}");
            false
        }
        Err(refused) => {
            eprintln!("cell: {}", refused.why());
            false
        }
    }
}

fn took_cleared(dir: &Path) -> bool {
    let removed = super::exercise::ordinals(dir, "took").and_then(|taken| {
        (taken.into_iter())
            .try_for_each(|ordinal| state::remove(dir, &record_name("took", ordinal)))
    });
    match removed {
        Ok(()) => true,
        Err(error) => {
            eprintln!("cell: the took records: {:?}", error.kind());
            false
        }
    }
}

fn unentered(dir: &Path, ordinal: u64) -> Result<(), String> {
    match std::fs::symlink_metadata(dir.join(record_name("tenure", ordinal))) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(format!("an owner of start {ordinal} has run")),
    }
}

/// `entered` admits one owner of start `ordinal` under the owner lock, where `ordinal` names the last start, and
/// records its entry ahead of the owner's first device step so that every later owner of `ordinal` is refused.
pub(crate) fn entered(dir: &Path, ordinal: u64, _lock: &OwnerLock) -> Result<(), Refused> {
    let last = last_start(dir).map_err(|_| Refused::new("history"))?;
    if last != ordinal {
        return Err(Refused::new("superseded"));
    }
    unentered(dir, ordinal).map_err(|_| Refused::new("entered"))?;
    let line = format!("{ordinal}\n");
    state::publish(dir, &record_name("tenure", ordinal), line.as_bytes())
        .map_err(|_| Refused::new("entry"))
}

/// `taken` can return a took publication error after `custody_begun` succeeds.
pub(crate) fn taken(dir: &Path, ordinal: u64, boot: &str, early: bool) -> Result<(), Untenured> {
    custody_begun(dir, boot, early)?;
    let took = took_record(ordinal, boot);
    state::publish(dir, &record_name("took", ordinal), took.as_bytes())
        .map_err(|error| Untenured::refused(format!("the took record: {:?}", error.kind())))
}

fn tenure(
    exercise: &Exercise,
    ordinal: u64,
    serial: &str,
    shape: &Shape,
    binder: &dyn Owner,
) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = |record: &OpenRecord| {
        let line = open_record(base, ordinal, record);
        state::publish(dir, &record_name("open", ordinal), line.as_bytes()).is_ok()
    };
    let handed = |lock: OwnerLock, marked: bool, whole: Option<&Recorded>| {
        if marked && no_iommu_allowed() {
            refused_cleared(dir, ordinal, boot_id());
        }
        drop(lock);
        let deadline = || window(&mut clock_us, base.limit_s).unwrap_or(0);
        let released = release(serial, whole, binder, deadline);
        if let Err(error) = released {
            eprintln!("cell: {error}");
        }
    };
    let Ok(lock) = OwnerLock::acquire(dir) else {
        noted(&refusal("lock"));
        return false;
    };
    if let Err(refused) = entered(dir, ordinal, &lock) {
        noted(&refusal(&refused.code));
        return false;
    }
    let binding = (Host::system().instance_and_boot())
        .ok_or_else(|| Refused::new("host"))
        .and_then(|(instance, boot)| {
            let admitted = binder.admitted(&lock, (&instance, &boot), serial, None);
            admitted.map(|binding| (binding, boot))
        });
    let (binding, boot) = match binding {
        Ok(binding) => binding,
        Err(refused) => {
            noted(&refusal(&refused.code));
            handed(lock, false, None);
            return false;
        }
    };
    drop(lock);
    let whole = binder.releases_whole().then_some(&binding);
    let (mut lock, env) = match binder.bound(dir, &binding, &boot) {
        Ok(bound) => bound,
        Err(untenured) if untenured.is_marked() => {
            eprintln!("cell: {}", untenured.why());
            noted(&refusal("custody"));
            return false;
        }
        Err(untenured) => {
            let code = untenured.why();
            noted(&refusal(code));
            if let (false, Ok(lock)) = (code == "lock", OwnerLock::acquire(dir)) {
                handed(lock, false, whole);
            }
            return false;
        }
    };
    if let Err(refused) = taken(dir, ordinal, &boot, no_iommu_allowed()) {
        eprintln!("cell: {}", refused.why());
        noted(&refusal("custody"));
        match (unbound(env), refused.is_marked()) {
            (Ok(()), false) => handed(lock, false, whole),
            (Ok(()), true) => drop(lock),
            (Err(unfinished), _) => eprintln!("cell: {unfinished}"),
        }
        return false;
    }
    let authorities = authorities(&mut lock, 2);
    let arena = match arena(shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => {
            noted(&refusal(&refused.code));
            match unbound(env) {
                Ok(()) => handed(lock, true, whole),
                Err(unfinished) => eprintln!("cell: {unfinished}"),
            }
            return false;
        }
    };
    let guard = AbortOnUnwind;
    let mut rig = Spdk {
        lock: &lock,
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities,
        serial: serial.to_owned(),
        bytes: shape.bytes,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut || Ok(()));
    reported(&mut rig.started);
    let served = match (tenure, noted(&record)) {
        (Some(tenure), true) => serve(
            &mut rig,
            dir,
            (shape, exercise.seed),
            (&base.run, base.cycle),
            tenure,
            Serving::requested,
            (
                clock_us,
                || in_host_time(Path::new("/proc")).unwrap_or(false),
                base.limit_s,
            ),
        )
        .map_err(|cut| eprintln!("cell: {}", cut.what))
        .is_ok(),
        (Some(tenure), false) => {
            let _ = super::owner::stop(&mut rig, tenure);
            false
        }
        (None, _) => false,
    };
    let idle = rig.registration.is_none() && !rig.unstopped;
    drop(rig);
    drop(guard);
    let stopped = match idle {
        false => {
            std::mem::forget((env, arena));
            Stopped::Unproven("a driver's stop is unproven".to_owned())
        }
        true => match finish(env, arena) {
            Ok(()) => Stopped::Clean,
            Err(unfinished) => Stopped::Unfinished(unfinished),
        },
    };
    let freed = || {
        let freed = binder.release(serial, whole);
        freed.map(drop).map_err(|error| format!("release: {error}"))
    };
    let custody = (Some(boot), no_iommu_allowed());
    yielded(dir, custody, stopped, lock, freed) && served
}

fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &ebs)
}

pub(crate) fn owner_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    owner_by(var, caller, kind, served)
}

pub(crate) fn owner_as(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    serve: impl FnOnce(&Exercise, u64, &str, &Shape) -> i32,
) -> i32 {
    owner_by(
        var,
        caller,
        &ebs,
        |exercise, (ordinal, serial, shape), _| serve(exercise, ordinal, serial, shape),
    )
}

pub(crate) fn owner_by(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    serve: impl FnOnce(&Exercise, (u64, &str, &Shape), &dyn Owner) -> i32,
) -> i32 {
    commanded(var, (owner, caller), |exercise| {
        let read = Reader(var).number(ORDINAL).and_then(|ordinal| {
            let (word, shape) = worded(&exercise)?;
            let binder = kind(binder(&exercise.base), Some(&word))?;
            let serial = identity_serial(&exercise.base.state, &exercise.base)?;
            if (binder.recorded_serial()?).is_some_and(|recorded| recorded != serial) {
                return Err("the mappings record names another device".to_owned());
            }
            started(&exercise.base.state, ordinal, &exercise.base)?;
            unentered(&exercise.base.state, ordinal)?;
            Ok((ordinal, shape, serial, binder))
        });
        match read {
            Ok((ordinal, shape, serial, binder)) => {
                serve(&exercise, (ordinal, &serial, &shape), &*binder)
            }
            Err(reason) => usage(&reason),
        }
    })
}

fn served(
    exercise: &Exercise,
    (ordinal, serial, shape): (u64, &str, &Shape),
    binder: &dyn Owner,
) -> i32 {
    let serving = Serving::start(Duration::MAX);
    let ended = match tenure(exercise, ordinal, serial, shape, binder) {
        true => Ended::Clean,
        false => Ended::Failed,
    };
    let exit = end_published(&exercise.base.state, ordinal, ended);
    drop(serving);
    exit
}

/// `end_published` returns exit status 1 if publication fails or `ended` equals `Ended::Failed`; otherwise it returns 0.
pub(crate) fn end_published(dir: &Path, ordinal: u64, ended: Ended) -> i32 {
    let line = end_record(ordinal, ended);
    match state::publish(dir, &record_name("end", ordinal), line.as_bytes()) {
        Ok(()) => i32::from(ended == Ended::Failed),
        Err(error) => {
            eprintln!("cell: the end record: {:?}", error.kind());
            1
        }
    }
}

fn idle(units: &mut dyn Units, base: &Base) -> Result<(), i32> {
    match units.active(&prefix(base)) {
        Ok(live) if live.is_empty() => Ok(()),
        Ok(live) => {
            let live = super::units::named(&live);
            Err(usage(&format!("the unit {live} is still active")))
        }
        Err(error) => Err(failed(&error)),
    }
}

pub(crate) const LIFECYCLE: &str = "cell-lifecycle.lock";

/// `lifecycle` takes the state directory's start lock without waiting and fails with `WouldBlock` while another
/// holder has it. The returned `File` keeps the lock held.
pub(crate) fn lifecycle(dir: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(LIFECYCLE))?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    file.try_lock()?;
    Ok(file)
}

/// When `whole` is true and `bound` holds a [`Standing::Misbound`] refusal, `rebound` passes the record the bind wrote
/// to `release` once and returns `Some(1)`. All other cases return `None`.
pub(crate) fn rebound<T>(
    bound: &Result<T, (String, Standing)>,
    whole: bool,
    release: impl FnOnce(&Recorded) -> bool,
) -> Option<i32> {
    let Err((why, Standing::Misbound(wrote))) = bound else {
        return None;
    };
    if !whole {
        return None;
    }
    eprintln!("cell: {why}");
    release(wrote);
    Some(1)
}

/// `prelaunch` attempts to restore the volume to its kernel driver after a failed custody mark or a bind refusal with
/// `Standing::Unrestored`.
pub(crate) fn prelaunch<T>(
    bound: Result<T, (String, Standing)>,
    custody: impl FnOnce() -> Result<(), String>,
    release: impl FnOnce(Option<&Recorded>) -> bool,
) -> Option<i32> {
    match bound.map(drop) {
        Ok(()) => {
            let Err(why) = custody() else {
                return None;
            };
            eprintln!("cell: {why}");
            release(None);
        }
        Err((why, standing)) => {
            eprintln!("cell: {why}");
            let _ = handed_back(standing, |wrote| Ok(release(wrote)));
        }
    }
    Some(1)
}

/// `opened_by` returns `true` exactly when `tagged` writes and flushes the `OPEN` line to `out` successfully and
/// `opening.open != Opened::Refused`.
pub(crate) fn opened_by(
    opened: Result<Option<(Opening, String)>, String>,
    out: &mut impl Write,
) -> bool {
    match opened {
        Ok(Some((opening, line))) => match tagged(out, "OPEN", line.trim_end()) {
            Ok(()) => return opening.open != Opened::Refused,
            Err(error) => eprintln!("cell: standard output: {:?}", error.kind()),
        },
        Ok(None) => eprintln!("cell: the unit ended with no open record"),
        Err(error) => eprintln!("cell: {error}"),
    }
    false
}

fn start_command(var: Var<'_>) -> i32 {
    start_of(var, &ebs)
}

pub(crate) fn start_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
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
        |exercise, manifest, units, binder| {
            launched(
                var,
                binder,
                (exercise, manifest),
                units,
                (clocks, host_time),
            )
        },
    )
}

pub(crate) fn start_as<U: Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&Base) -> U,
    launch: impl FnOnce(&Exercise, &Manifest, &mut U) -> i32,
) -> i32 {
    start_by(var, caller, &ebs, units, |exercise, manifest, units, _| {
        launch(exercise, manifest, units)
    })
}

fn worded(exercise: &Exercise) -> Result<(String, Shape), String> {
    let bytes = exercise.snapshot()?;
    let (_, shape) = exercise.shaped(&bytes)?;
    let workload = Workload::parse(&bytes)
        .map_err(|error| format!("{}: {error}", Reader::name("WORKLOAD")))?;
    Ok((workload.kind, shape))
}

pub(crate) fn start_by<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    units: impl FnOnce(&Base) -> U,
    launch: impl FnOnce(&Exercise, &Manifest, &mut U, &dyn Owner) -> i32,
) -> i32 {
    let read = Exercise::read(var).and_then(|exercise| {
        ruled(&exercise.base, owner, caller)?;
        let given = [
            ("WORKLOAD", exercise.workload.as_path()),
            ("WC_MANIFEST", exercise.base.wc_manifest.as_path()),
        ];
        outside_state(&exercise.base.state, &given)?;
        let (word, _) = worded(&exercise)?;
        let manifest = Manifest::read(&exercise.base.wc_manifest, owner)
            .map_err(|error| format!("{}: {error}", Reader::name("WC_MANIFEST")))?;
        let binder = kind(binder(&exercise.base), Some(&word))?;
        Ok((exercise, manifest, binder))
    });
    let (exercise, manifest, binder) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    let mut units = units(&exercise.base);
    if let Err(exit) = idle(&mut units, &exercise.base) {
        return exit;
    }
    launch(&exercise, &manifest, &mut units, &*binder)
}

type Clocks = (Option<u64>, Option<u64>, Option<u64>);

fn launched(
    var: Var<'_>,
    binder: &dyn Owner,
    (exercise, manifest): (&Exercise, &Manifest),
    units: &mut Systemd,
    ((first, booted, wall), host_time): (Clocks, bool),
) -> i32 {
    let Some(first) = first else {
        return usage("the clock");
    };
    let (base, dir, host) = (
        &exercise.base,
        exercise.base.state.as_path(),
        Host::system(),
    );
    let Some((_, boot)) = host.instance_and_boot() else {
        return usage("the host's boot id is unreadable");
    };
    let Ok(executable) = std::env::current_exe() else {
        return failed("the test executable's path is unreadable");
    };
    if let Err(reason) = super::measure::settled(&base.state, 0) {
        return usage(&reason);
    }
    let _cycle = match lifecycle(dir) {
        Ok(cycle) => cycle,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            return usage("another start or a stop of this state directory runs");
        }
        Err(error) => return failed(&format!("{LIFECYCLE}: {:?}", error.kind())),
    };
    if let Err(exit) = idle(units, base) {
        return exit;
    }
    let (device, lock, ordinal) =
        match admitted_start(base, 0, |lock| super::measure::device(base, binder, lock)) {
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
    let bound = bind(&device, manifest, binder, lock, clock, base);
    let custody = || marked(dir, &boot);
    let handed = |serial: &str, whole: Option<&Recorded>| {
        window(&mut clock_us, base.limit_s)
            .is_some_and(|limit| released(binder, serial, whole, limit))
    };
    let misbound = |wrote: &Recorded| handed(wrote.serial(), Some(wrote));
    if let Some(exit) = rebound(&bound, binder.releases_whole(), misbound) {
        return exit;
    }
    let wrote = held_to(device.step, device.bound.as_ref(), bound.as_ref().ok())
        .filter(|_| binder.releases_whole())
        .cloned();
    let release = |made: Option<&Recorded>| {
        handed(handed_serial(&device.serial, made), made.or(wrote.as_ref()))
    };
    if let Some(exit) = prelaunch(bound, custody, release) {
        return exit;
    }
    let mut env = unit_env(var, ordinal);
    env.extend(binder.passed());
    if no_iommu_allowed() {
        env.push(("KESTRIKE_ALLOW_NO_IOMMU".to_owned(), "1".to_owned()));
    }
    let unit = unit_name(base, ordinal);
    let words = cased_words(&unit, base.limit_s, &env, &executable, binder.case());
    let opened = units
        .run(&words)
        .map_err(|unlaunched| unlaunched.to_string())
        .and_then(|()| units.deadline())
        .and_then(|limit| awaited((dir, base, ordinal), units, (&mut clock_us, limit)));
    if opened_by(opened, &mut std::io::stdout().lock()) {
        return 0;
    }
    let ceased = ceased(units, base, ordinal, &mut clock_us);
    if let Err(error) = ceased {
        eprintln!("cell: {error}");
    }
    if let Some(limit) = window(&mut clock_us, base.limit_s) {
        released(binder, &device.serial, wrote.as_ref(), limit);
    }
    1
}

fn stop_command(var: Var<'_>) -> i32 {
    stop_of(var, &ebs)
}

pub(crate) fn stop_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    let base = match Reader(var).base() {
        Ok(base) => base,
        Err(reason) => return usage(&reason),
    };
    let mut units = Systemd::new(base.limit_s);
    let caller = (own_euid(), &Host::system());
    stop_by(&base, (0, caller), kind, &mut units, &mut clock_us)
}

pub(crate) fn stop_by(
    base: &Base,
    (owner, caller): (u32, (u32, &Host)),
    kind: Kind<'_>,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> i32 {
    if let Err(reason) = ruled(base, owner, caller) {
        return usage(&reason);
    }
    let binder = match kind(binder(base), None) {
        Ok(binder) => binder,
        Err(reason) => return usage(&reason),
    };
    stop_run(base, units, clock, |serial, limit| {
        released(&*binder, serial, None, limit)
    })
}

/// `stop_as` returns exit 2 where `ruled` refuses the caller, ahead of any call of `units` or `release`.
pub(crate) fn stop_as(
    base: &Base,
    (owner, caller): (u32, (u32, &Host)),
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(&str, u64) -> bool,
) -> i32 {
    if let Err(reason) = ruled(base, owner, caller) {
        return usage(&reason);
    }
    stop_run(base, units, clock, release)
}

pub(crate) fn stop_run(
    base: &Base,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(&str, u64) -> bool,
) -> i32 {
    let (_cycle, before) = match alone(base, units, clock) {
        Ok(alone) => alone,
        Err(error) => return failed(&error),
    };
    let exit = match identity_serial(&base.state, base) {
        Ok(serial) => {
            let stopped = stopped(base, units, (clock, before), |limit| {
                release(&serial, limit)
            });
            stopped.unwrap_or_else(|error| failed(&error))
        }
        Err(reason) => unidentified(base, units, (clock, before), &reason),
    };
    custody_exit(exit, &base.state, boot_id().as_deref(), no_iommu_allowed())
}

fn unidentified(
    base: &Base,
    units: &mut dyn Units,
    (clock, before): (&mut dyn FnMut() -> Option<u64>, bool),
    reason: &str,
) -> i32 {
    let ended = window(clock, base.limit_s)
        .ok_or_else(|| "the clock".to_owned())
        .and_then(|limit| ended(base, units, (&mut *clock, limit)));
    match ended {
        Ok(ended_now) if !(before || ended_now) => usage(reason),
        Ok(_) => failed(&format!("{reason}: stop ended a unit and released nothing")),
        Err(error) => failed(&format!("{reason}; {error}")),
    }
}

/// `alone` returns the lifecycle lock of `base.state` and whether it ended a unit. While another holder has the
/// lock, `alone` ends the cycle's units, so a start that waits for its owner's open record sees its unit inactive
/// and returns.
///
/// # Errors
///
/// `alone` returns an error where the lock stays held or a unit stays active through one window of
/// `base.limit_s`, and where a unit's stop or the lock file is refused.
pub(crate) fn alone(
    base: &Base,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(std::fs::File, bool), String> {
    let limit = window(clock, base.limit_s).ok_or("the clock")?;
    let mut ended_now = false;
    loop {
        match lifecycle(&base.state) {
            Ok(cycle) => return Ok((cycle, ended_now)),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(format!("{LIFECYCLE}: {:?}", error.kind())),
        }
        ended_now |= ended(base, units, (&mut *clock, limit))?;
        if !clock().is_some_and(|now| now < limit) {
            return Err(format!("another command held {LIFECYCLE} past the limit"));
        }
        std::thread::sleep(POLL);
    }
}

/// `stopped` propagates errors from `ended` and `stop_exit`. On success, it returns `stop_exit`'s status if `release`
/// freed the device, or `1` otherwise. `stopped` calls `release(limit)` exactly when the second `window` call returns
/// `Some(limit)`, even if `ended` is `Err`. A unit counts as ended now where `before` is true or `ended` ends one.
pub(crate) fn stopped(
    base: &Base,
    units: &mut dyn Units,
    (clock, before): (&mut dyn FnMut() -> Option<u64>, bool),
    release: impl FnOnce(u64) -> bool,
) -> Result<i32, String> {
    let ended = window(clock, base.limit_s)
        .ok_or_else(|| "the clock".to_owned())
        .and_then(|limit| ended(base, units, (&mut *clock, limit)));
    let freed = window(clock, base.limit_s).is_some_and(release);
    let exit = ended.and_then(|ended_now| stop_exit(&base.state, base, before || ended_now))?;
    Ok(if freed { exit } else { 1 })
}

fn unended(base: &Base, last: u64) -> Result<(), String> {
    match end_status(&base.state, last)? {
        None => Ok(()),
        Some(status) => Err(format!(
            "the owner of start {last} has ended with status {status}"
        )),
    }
}

fn last_open(exercise: &Exercise) -> Result<(u64, Opening), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    serial_held(dir, base)?;
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let (opening, _) = opening(dir, last, base)?.ok_or("the last start left no open record")?;
    Ok((last, opening))
}

/// `answering` dials `dir/owner.sock` once without blocking. A nonblocking Unix socket connect can report
/// `WouldBlock` when the listener's accept queue is full, so that result counts as a listening owner.
///
/// # Errors
///
/// `answering` returns any other connect error by its kind.
pub(crate) fn answering(dir: &Path) -> Result<bool, String> {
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
const PATTERN: &str = "cell-pattern";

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

fn fill_command(var: Var<'_>) -> i32 {
    fill_as(var, (0, (own_euid(), &Host::system())), remote)
}

pub(crate) fn fill_as<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> i32 {
    commanded(var, (owner, caller), |exercise| filled(&exercise, connect))
}

fn historied(
    pattern: &Pattern,
    ledger: &Ledger,
    open: &Opening,
    event: Event,
    peer: Option<(&Opening, &Ledger)>,
) -> Result<(), String> {
    let case = Case {
        pattern,
        ledger,
        open,
        clean: false,
        answers: &[],
        event,
        peer,
        boundary: None,
        refilled: 0,
    };
    case.history()
}

pub(crate) fn filled<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> i32 {
    let read = exercise.snapshot().and_then(|workload| {
        let (pattern, _) = exercise.shaped(&workload)?;
        let (last, opening) = last_open(exercise)?;
        let peer = peer(exercise)?;
        let peered = peer.as_ref().map(|(opening, ledger)| (opening, ledger));
        let pattern = successor_pattern(pattern, &opening, peered)?;
        let header = exercise.header();
        blank(&exercise.base.state, &header)?;
        if peered.is_some() {
            let empty = Ledger {
                header,
                lines: Vec::new(),
            };
            historied(&pattern, &empty, &opening, exercise.event, peered)?;
        }
        let (record, standing) = patterned(exercise, &workload)?;
        Ok((pattern, last, opening, record, standing))
    });
    let (pattern, last, opening, record, standing) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    if opening.open == Opened::Refused {
        return failed("the last start's open was refused");
    }
    if let Err(why) = unended(&exercise.base, last) {
        return failed(&why);
    }
    let dir = exercise.base.state.as_path();
    let filled = connect(exercise, &pattern, &opening).and_then(|mut call| {
        if !standing {
            state::publish(dir, PATTERN, record.as_bytes())
                .map_err(|error| format!("the pattern record: {:?}", error.kind()))?;
        }
        super::exercise::fill(&mut call, dir, &exercise.header(), &pattern)
    });
    match filled {
        Ok(()) => 0,
        Err(error) => failed(&error),
    }
}

pub(crate) fn peer(exercise: &Exercise) -> Result<Option<(Opening, Ledger)>, String> {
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
    let held = bytes(
        ledger,
        "PEER_LEDGER",
        usize::try_from(MAX_LEDGER).unwrap_or(usize::MAX),
    )?;
    let whole = (held.iter().rposition(|&byte| byte == b'\n')).map_or(0, |at| at + 1);
    let text = std::str::from_utf8(&held[..whole]).map_err(|_| unread("PEER_LEDGER"))?;
    let ledger = Ledger::parse(text, Some(&expected)).map_err(|error| {
        let name = Reader::name("PEER_LEDGER");
        format!("{name}: {error}; its header must name the peer open record's run and cycle and this seed and key count")
    })?;
    Ok(Some((opening, ledger)))
}

/// `Seen` holds check's boot id and whether check reads the host's `CLOCK_MONOTONIC`.
pub(crate) struct Seen {
    pub(crate) boot: Option<String>,
    pub(crate) host_time: bool,
}

fn check_command(var: Var<'_>) -> i32 {
    let mut out = std::io::stdout().lock();
    let caller = (own_euid(), &Host::system());
    check_as(
        var,
        (0, caller),
        (answering, remote),
        &mut clock_us,
        &mut out,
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
    commanded(var, (owner, caller), |exercise| {
        let seen = Seen {
            boot: boot_id(),
            host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
        };
        checked(&exercise, &seen, seams, clock, out)
    })
}

pub(crate) fn checked<C: Call>(
    exercise: &Exercise,
    seen: &Seen,
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let read = exercise.snapshot().and_then(|workload| {
        let (pattern, _) = exercise.shaped(&workload)?;
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let (last, opening) = last_open(exercise)?;
        let start = started(dir, last, base)?;
        let clean = clean(dir, last, &opening, base)?;
        patterned(exercise, &workload)?;
        let peer = peer(exercise)?;
        let peered = peer.as_ref().map(|(opening, ledger)| (opening, ledger));
        let pattern = successor_pattern(pattern, &opening, peered)?;
        let header = exercise.header();
        let held = Book::open(dir, &header)?;
        let empty = Ledger {
            header: header.clone(),
            lines: Vec::new(),
        };
        let lines = held.as_ref().map_or(&empty, |(ledger, _)| ledger);
        // The empty-ledger retry distinguishes an input error (`usage`) from a ledger-dependent cycle failure
        // (`failed`).
        let strayed = match historied(&pattern, lines, &opening, exercise.event, peered) {
            Ok(()) => None,
            Err(why) => {
                historied(&pattern, &empty, &opening, exercise.event, peered)?;
                Some(why)
            }
        };
        let (ledger, book) = match held {
            Some(held) => held,
            None => (empty, Book::create(dir, &header)?),
        };
        let ended = unended(base, last);
        Ok((
            pattern, opening, start, clean, ledger, book, strayed, peer, ended,
        ))
    });
    let (pattern, opening, start, clean, ledger, mut book, strayed, peer, ended) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    if let Some(why) = strayed {
        return failed(&why);
    }
    let start_us = start_reading(&start, seen.boot.as_deref(), seen.host_time);
    let scene = Scene {
        pattern: &pattern,
        open: &opening,
        clean,
        event: exercise.event,
        peer: peer.as_ref().map(|(opening, ledger)| (opening, ledger)),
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
        Opened::Warm | Opened::Cold => {
            match ended.and_then(|()| connect(exercise, &pattern, &opening)) {
                Ok(call) => Some(call),
                Err(error) => return failed(&error),
            }
        }
    };
    let call = call.as_mut().map(|call| call as &mut dyn Call);
    match super::exercise::check(&scene, (ledger, &mut book), call, clock) {
        Ok(result) => {
            let clock = serde_json::json!({
                "source": if start_us.is_some() { "monotonic" } else { "none" },
                "boot_id": seen.boot,
                "start_boot_id": start.boot_id,
            });
            let written = tagged(out, "RESULT", &result.to_string())
                .and_then(|()| tagged(out, "CLOCK", &clock.to_string()));
            match written {
                Ok(()) => 0,
                Err(error) => failed(&format!("standard output: {:?}", error.kind())),
            }
        }
        Err(error) => failed(&error),
    }
}

fn run(command: fn(Var<'_>) -> i32) -> ! {
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var(name).ok()),
        Err(reason) => usage(&reason),
    };
    std::process::exit(status)
}

#[test]
#[ignore = "needs a cell: root, a bound EBS volume and the KESTRIKE_CELL_* variables of the usage text; start runs it as a unit"]
pub(super) fn owner() {
    run(owner_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn start() {
    run(start_command);
}

#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn stop() {
    run(stop_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that start bound, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn fill() {
    run(fill_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that start bound, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn check() {
    run(check_command);
}
