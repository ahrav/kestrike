use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::binding::{Binder, Host, Manifest, OwnerLock, mappings_path, prepare_state_dir};
use super::channel::{Call, Remote, SOCKET};
use super::device::{Spdk, arena, authorities, bound, finish, no_iommu_allowed, unbound};
use super::exercise::{
    Ended, Exercise, Scene, USAGE, clean, end_record, end_status, last_start, open_record, opening,
    record_name, serial_held, serve, start_reading, start_record, started,
};
use super::inputs::{Base, Reader};
use super::ledger::{Book, Header, Ledger, MAX_LEDGER};
use super::measure::{
    Admitted, NODE_POLL, Stopped, admit, begun, bind, clock_us, custody_begun, custody_ended,
    device, marked, persisted, regular, release, state_rule, tagged, unrecorded_read,
};
use super::owner::{FORM, OpenRecord, Opened, Refused, Shape, Storages, open};
use super::pattern::Pattern;
use super::record::Released;
use super::rules::{Case, Opening};
use super::state;
use super::tools::sha256_of;
use super::units::{POLL, Systemd, Units, awaited, ended, prefix, run_words, stop_exit, unit_name};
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

/// Gives the unit manager's next calls a fresh window and returns its deadline.
fn renewed<C: FnMut() -> Option<u64>>(units: &mut Systemd<C>, limit_s: u64) -> Result<u64, String> {
    units.limit_us = window(&mut units.clock, limit_s).ok_or("the clock")?;
    Ok(units.limit_us)
}

fn ruled(base: &Base) -> Result<(), String> {
    state_rule(&base.state, 0).map_err(|why| format!("{}: {why}", Reader::name("STATE")))
}

/// `stated` requires a root-owned state directory of mode 0700 outside `/run` before any read of a record, the
/// mappings, the socket or the ledger there.
pub(crate) fn stated(var: Var<'_>) -> Result<Exercise, String> {
    let exercise = Exercise::read(var)?;
    ruled(&exercise.base)?;
    Ok(exercise)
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

fn rooted(host: &Host) -> bool {
    // SAFETY: `geteuid` always returns the calling process's effective user ID.
    let root = unsafe { libc::geteuid() } == 0;
    root && host.in_initial_pid_namespace().is_ok_and(|own| own)
}

fn held(base: &Base, host: &Host) -> Result<Admitted, String> {
    if !rooted(host) {
        return Err("the command runs as root in the host's PID namespace".to_owned());
    }
    prepare_state_dir(&base.state, 0)
        .and_then(|()| persisted(&base.state))
        .map_err(|error| format!("KESTRIKE_CELL_STATE: {error}"))?;
    admit(base, 0, |lock| device(base, host, lock))
}

/// A release runs where the mappings file stands; either way the volume's block node must answer a read inside the limit.
fn settled(base: &Base, serial: &str, binder: &Binder, limit_us: u64) -> Released {
    let standing = std::fs::symlink_metadata(mappings_path(&base.state));
    match standing {
        Ok(_) => release(serial, None, binder, limit_us),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut now = clock_us;
            let read = super::measure::awaited(
                || unrecorded_read(binder.host(), serial),
                &mut now,
                limit_us,
                || std::thread::sleep(NODE_POLL),
            );
            read.ok_or_else(|| "the volume's block node did not return inside the limit".to_owned())
        }
        Err(error) => Err(format!("the mappings file: {:?}", error.kind())),
    }
}

fn released(base: &Base, serial: &str, limit_us: u64) -> bool {
    let released = settled(base, serial, &binder(base), limit_us);
    if let Err(error) = &released {
        eprintln!("cell: {error}");
    }
    let read = released.clone().unwrap_or_else(|_| "Unopened".to_owned());
    let line = serde_json::json!({"kernel_read": read}).to_string();
    let written = tagged(&mut std::io::stdout().lock(), "RELEASE", &line);
    if let Err(error) = &written {
        eprintln!("cell: standard output: {:?}", error.kind());
    }
    released.is_ok() && written.is_ok()
}

fn refusal(code: &str) -> OpenRecord {
    OpenRecord {
        open: Opened::Refused,
        reason_code: code.to_owned(),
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

/// `custody_held` reads the measure command's custody mark: true where a mark of `boot` stands, where it cannot be read, or where the boot id is unknown.
pub(crate) fn custody_held(dir: &Path, boot: Option<&str>) -> bool {
    boot.is_none_or(|boot| marked(dir, boot).is_err())
}

/// `stop` exits 1 when the host lacks an IOMMU and the current boot's custody mark holds; otherwise `stop` exits `exit`.
pub(crate) fn custody_exit(exit: i32, dir: &Path, boot: Option<&str>, no_iommu: bool) -> i32 {
    if no_iommu && custody_held(dir, boot) {
        1
    } else {
        exit
    }
}

fn custody_cleared(dir: &Path) {
    if !no_iommu_allowed() {
        return;
    }
    let cleared = boot_id()
        .ok_or_else(|| "the host's boot id".to_owned())
        .and_then(|boot| custody_ended(dir, &boot, true, Ok(((), Stopped::Clean))).map(drop));
    if let Err(error) = cleared {
        eprintln!("cell: {error}");
    }
}

/// The binding the owner attaches: the mappings file's volume of this boot whose serial is the held one, read under the owner lock.
fn binding_of(dir: &Path, serial: &str) -> Result<super::binding::Recorded, Refused> {
    let lock = OwnerLock::acquire(dir).map_err(|_| Refused::new("lock"))?;
    let (instance, boot) = Host::system()
        .instance_and_boot()
        .ok_or_else(|| Refused::new("host"))?;
    super::binding::admitted_volume(&lock, (&instance, &boot), serial, None)
}

fn tenure(exercise: &Exercise, ordinal: u64, serial: &str, shape: &Shape) -> bool {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = |record: &OpenRecord| {
        let line = open_record(base, ordinal, record);
        state::publish(dir, &record_name("open", ordinal), line.as_bytes()).is_ok()
    };
    let (mut lock, env) = match binding_of(dir, serial).and_then(|binding| bound(dir, &binding)) {
        Ok(bound) => bound,
        Err(refused) => {
            noted(&refusal(&refused.code));
            let released = window(&mut clock_us, base.limit_s)
                .ok_or_else(|| "the clock".to_owned())
                .and_then(|limit| release(serial, None, &binder(base), limit));
            if let Err(error) = released {
                eprintln!("cell: {error}");
            }
            custody_cleared(dir);
            return false;
        }
    };
    let authorities = authorities(&mut lock, 2);
    let arena = match arena(shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => {
            noted(&refusal(&refused.code));
            match unbound(env) {
                Ok(()) => custody_cleared(dir),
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
    let served = match (tenure, noted(&record)) {
        (Some(tenure), true) => serve(
            &mut rig,
            dir,
            (shape, exercise.seed),
            (&base.run, base.cycle),
            tenure,
            Serving::requested,
            (clock_us, base.limit_s),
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
    if !idle {
        std::mem::forget((env, arena, lock));
        return false;
    }
    if let Err(error) = finish(env, arena) {
        eprintln!("cell: {error}");
        std::mem::forget(lock);
        return false;
    }
    custody_cleared(dir);
    drop(lock);
    let freed = binder(base)
        .release(serial, None)
        .map_err(|error| eprintln!("cell: release: {error}"));
    served && freed.is_ok()
}

fn owner_command(var: Var<'_>) -> i32 {
    let exercise = match stated(var) {
        Ok(exercise) => exercise,
        Err(reason) => return usage(&reason),
    };
    let read = Reader(var).number(ORDINAL).and_then(|ordinal| {
        let (_, shape) = exercise.loaded()?;
        let serial = serial_held(&exercise.base.state, &exercise.base)?;
        started(&exercise.base.state, ordinal, &exercise.base)?;
        Ok((ordinal, shape, serial))
    });
    let (ordinal, shape, serial) = match read {
        Ok(read) => read,
        Err(reason) => {
            custody_cleared(&exercise.base.state);
            return usage(&reason);
        }
    };
    let serving = Serving::start(Duration::MAX);
    let ended = match tenure(&exercise, ordinal, &serial, &shape) {
        true => Ended::Clean,
        false => Ended::Failed,
    };
    let status = i32::from(ended == Ended::Failed);
    let line = end_record(ordinal, ended);
    let dir = &exercise.base.state;
    let published = state::publish(dir, &record_name("end", ordinal), line.as_bytes());
    drop(serving);
    match published {
        Ok(()) => status,
        Err(_) => 1,
    }
}

fn start_command(var: Var<'_>) -> i32 {
    let micros = |clock| clock_ticks(clock).map(|ticks| ticks / 1_000);
    let (first, booted, wall) = (
        clock_us(),
        micros(libc::CLOCK_BOOTTIME),
        micros(libc::CLOCK_REALTIME),
    );
    let read = Exercise::read(var).and_then(|exercise| {
        exercise.loaded()?;
        let manifest = Manifest::read(&exercise.base.wc_manifest, 0)
            .map_err(|error| format!("{}: {error}", Reader::name("WC_MANIFEST")))?;
        Ok((exercise, manifest, first.ok_or("the clock")?))
    });
    let (exercise, manifest, first) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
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
    let mut units = Systemd {
        clock: clock_us,
        limit_us: 0,
    };
    let listed = renewed(&mut units, base.limit_s).and_then(|_| units.active(&prefix(base)));
    match listed {
        Ok(live) if live.is_empty() => {}
        Ok(live) => {
            let live = super::units::named(&live);
            return usage(&format!("the unit {live} is still active"));
        }
        Err(error) => return failed(&error),
    }
    let Admitted { device, lock, left } = match held(base, &host) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    let Ok(last) = last_start(dir) else {
        return usage("the state directory is unreadable");
    };
    let Some(ordinal) = last.checked_add(1) else {
        return usage("the cycle's starts are past u64");
    };
    let record = start_record(base, ordinal, &boot, (first, booted, wall));
    if let Err(error) = state::publish(dir, &record_name("start", ordinal), record.as_bytes()) {
        return failed(&format!("the start record: {:?}", error.kind()));
    }
    let Some(limit) = window(&mut clock_us, base.limit_s) else {
        return failed("the clock");
    };
    if let Err((error, _)) = begun(dir, &device, left) {
        return failed(&error);
    }
    let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut clock_us, limit);
    if let Err((error, _)) = bind(&device, &manifest, &binder(base), lock, clock, base) {
        return failed(&error);
    }
    if let Err(error) = custody_begun(dir, &boot, no_iommu_allowed()) {
        return failed(&error);
    }
    let mut env = unit_env(var, ordinal);
    if no_iommu_allowed() {
        env.push(("KESTRIKE_ALLOW_NO_IOMMU".to_owned(), "1".to_owned()));
    }
    let words = run_words(&unit_name(base, ordinal), base.limit_s, &env, &executable);
    let opened = renewed(&mut units, base.limit_s)
        .and_then(|_| units.run(&words))
        .and_then(|()| renewed(&mut units, base.limit_s))
        .and_then(|limit| awaited((dir, base, ordinal), &mut units, (&mut clock_us, limit)));
    match opened {
        Ok(Some((opening, line))) => {
            match tagged(&mut std::io::stdout().lock(), "OPEN", line.trim_end()) {
                Ok(()) if opening.open != Opened::Refused => return 0,
                Ok(()) => {}
                Err(error) => eprintln!("cell: standard output: {:?}", error.kind()),
            }
        }
        Ok(None) => eprintln!("cell: the unit ended with no open record"),
        Err(error) => eprintln!("cell: {error}"),
    }
    let ceased = renewed(&mut units, base.limit_s)
        .and_then(|_| ceased(&mut units, base, ordinal, &mut clock_us));
    if let Err(error) = ceased {
        eprintln!("cell: {error}");
    }
    if let Some(limit) = window(&mut clock_us, base.limit_s) {
        released(base, &device.serial, limit);
    }
    1
}

fn stop_command(var: Var<'_>) -> i32 {
    let read = Reader(var).base().and_then(|base| {
        ruled(&base)?;
        let serial = serial_held(&base.state, &base)?;
        Ok((base, serial))
    });
    let (base, serial) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    if !rooted(&Host::system()) {
        return usage("the command runs as root in the host's PID namespace");
    }
    let base = &base;
    let mut units = Systemd {
        clock: clock_us,
        limit_us: 0,
    };
    let stopped = renewed(&mut units, base.limit_s).and_then(|_| {
        stopped(base, &mut units, &mut clock_us, |limit| {
            released(base, &serial, limit)
        })
    });
    match stopped {
        Ok(exit) => custody_exit(exit, &base.state, boot_id().as_deref(), no_iommu_allowed()),
        Err(error) => failed(&error),
    }
}

/// `stopped` propagates errors from `ended` and `stop_exit`. On success, it returns `stop_exit`'s status if `release`
/// freed the device, or `1` otherwise. `stopped` calls `release(limit)` exactly when the second `window` call returns
/// `Some(limit)`, even if `ended` is `Err`.
pub(crate) fn stopped(
    base: &Base,
    units: &mut dyn Units,
    clock: &mut dyn FnMut() -> Option<u64>,
    release: impl FnOnce(u64) -> bool,
) -> Result<i32, String> {
    let ended = window(clock, base.limit_s)
        .ok_or_else(|| "the clock".to_owned())
        .and_then(|limit| ended(base, units, (clock, limit)));
    let freed = window(clock, base.limit_s).is_some_and(release);
    let exit = ended.and_then(|ended_now| stop_exit(&base.state, base, ended_now))?;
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

/// `answering` tries once to connect to `dir/owner.sock`. It returns `Ok(true)` on connection success and `Ok(false)` on `NotFound` or `ConnectionRefused`.
///
/// # Errors
///
/// `answering` returns any other connect error by its kind.
pub(crate) fn answering(dir: &Path) -> Result<bool, String> {
    match std::os::unix::net::UnixStream::connect(dir.join(SOCKET)) {
        Ok(_) => Ok(true),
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

fn remote(
    exercise: &Exercise,
    pattern: &Pattern,
    opening: &Opening,
) -> Result<impl Call + use<>, String> {
    let base = &exercise.base;
    let largest = (pattern.classes().iter())
        .map(|class| class.metadata.saturating_add(class.body))
        .max()
        .unwrap_or(0);
    let session = opening.session.ok_or("the open record names no session")?;
    let limit = window(&mut clock_us, base.limit_s).ok_or("the clock")?;
    Remote::connect(
        &base.state,
        (&base.run, base.cycle, session),
        largest,
        (clock_us, limit),
    )
}

/// The pattern record binds the run and cycle to a seed, key count, and SHA-256 digest of the workload bytes.
const PATTERN: &str = "cell-pattern";

/// `patterned` returns the pattern record of `exercise` and whether that record stands in the state directory.
///
/// # Errors
///
/// `patterned` refuses an unreadable workload, an unreadable pattern record, and a standing record of other content.
pub(crate) fn patterned(exercise: &Exercise) -> Result<(String, bool), String> {
    let bytes = regular(&exercise.workload).map_err(|_| Reader::name("WORKLOAD"))?;
    let value = serde_json::json!({
        "form": FORM,
        "run": exercise.base.run,
        "cycle": exercise.base.cycle,
        "seed": exercise.seed,
        "keys": exercise.keys,
        "workload_sha256": sha256_of(&bytes),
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
    match stated(var) {
        Ok(exercise) => filled(&exercise, remote),
        Err(reason) => usage(&reason),
    }
}

pub(crate) fn filled<C: Call>(
    exercise: &Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> i32 {
    let read = exercise.loaded().and_then(|(pattern, _)| {
        let (last, opening) = last_open(exercise)?;
        blank(&exercise.base.state, &exercise.header())?;
        let (record, standing) = patterned(exercise)?;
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

/// `host_time` treats `NotFound` for a process's time namespace link as host time to accommodate kernels without time namespaces. When the link resolves, its inode must identify the initial time namespace.
pub(crate) fn host_time(ns: &Path) -> bool {
    const PROC_TIME_INIT_INO: u64 = 0xEFFF_FFFA;
    match std::fs::metadata(ns) {
        Ok(meta) => meta.ino() == PROC_TIME_INIT_INO,
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// `Seen` holds check's boot id and whether check reads the host's `CLOCK_MONOTONIC`.
pub(crate) struct Seen {
    pub(crate) boot: Option<String>,
    pub(crate) host_time: bool,
}

fn check_command(var: Var<'_>) -> i32 {
    let exercise = match stated(var) {
        Ok(exercise) => exercise,
        Err(reason) => return usage(&reason),
    };
    let seen = Seen {
        boot: boot_id(),
        host_time: host_time(Path::new("/proc/self/ns/time")),
    };
    let mut out = std::io::stdout().lock();
    checked(
        &exercise,
        &seen,
        (answering, remote),
        &mut clock_us,
        &mut out,
    )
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
    let read = exercise.loaded().and_then(|(pattern, _)| {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let (last, opening) = last_open(exercise)?;
        let start = started(dir, last, base)?;
        let clean = clean(dir, last, &opening, base)?;
        patterned(exercise)?;
        let peer = peer(exercise)?;
        let header = exercise.header();
        let held = Book::open(dir, &header)?;
        let empty = Ledger {
            header: header.clone(),
            lines: Vec::new(),
        };
        let history = Case {
            pattern: &pattern,
            ledger: held.as_ref().map_or(&empty, |(ledger, _)| ledger),
            open: &opening,
            clean,
            answers: &[],
            event: exercise.event,
            peer: peer.as_ref().map(|(opening, ledger)| (opening, ledger)),
            boundary: None,
        };
        history.history()?;
        let (ledger, book) = match held {
            Some(held) => held,
            None => (empty, Book::create(dir, &header)?),
        };
        let ended = unended(base, last);
        Ok((pattern, opening, start, clean, ledger, book, peer, ended))
    });
    let (pattern, opening, start, clean, ledger, mut book, peer, ended) = match read {
        Ok(read) => read,
        Err(reason) => return usage(&reason),
    };
    let start_us = start_reading(&start, seen.boot.as_deref()).filter(|_| seen.host_time);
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
    std::process::exit(command(&|name| std::env::var(name).ok()))
}

#[test]
#[ignore = "needs a cell: root, a bound EBS volume and the KESTRIKE_CELL_* variables of the usage text; start runs it as a unit"]
fn owner() {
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
