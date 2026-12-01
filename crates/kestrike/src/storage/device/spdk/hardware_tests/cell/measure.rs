//! The ignored case `measure`: inputs, identity and bind, the tape, five phases, release, the judge and `RECORD`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::device::{
    Spdk, admitted_volume, arena, authorities, bound, drawn, finish, no_iommu_allowed,
    same_namespace, standing, unbound,
};
use super::inputs::{Inputs, USAGE, Workload};
use super::owner::{Refused, remove_store};
use super::phases::{Plan, Ran, five_phases};
use super::record::{Binding, Ended, Provenance, Released, binding, ended, identity};
use super::state;
use super::tape::Tape;
use super::tools::{MEASURES, TAPE, judged, sha256_of, sha256_through, taped};
use crate::bind::{
    BindError, BindRequest, Binder, Controller, DeviceRequest, Host, Mappings, MappingsError,
    NvmeBinding, OwnerLock, SysfsKernel, VfioPosture, WcManifest, mappings_path, prepare_state_dir,
};
use crate::native::Environment;
use crate::storage::owner_fixture::TestPlatform;

const KERNEL_DRIVER: &str = "nvme";
const BLOCK: usize = 4096;
const NODE_POLL: Duration = Duration::from_millis(50);
/// The number of opens in one measure.
const OPENS: usize = 3;
const FILE_BYTES: u64 = 1 << 20;
const ATTRIBUTE_BYTES: u64 = 4096;
const UNSTOPPED: &str = "cell-unstopped";
const BOOT_BYTES: usize = 256;
const LOAD_BYTES: u64 = 256;

pub(crate) fn clock_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).map(|ticks| ticks / 1_000)
}

pub(crate) fn load_figures(text: &str) -> Option<String> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let decimal = |figure: &&str| {
        (figure.split_once('.')).is_some_and(|(whole, part)| digits(whole) && digits(part))
    };
    let figures: Vec<&str> = text.split(' ').take(3).collect();
    (figures.len() == 3 && figures.iter().all(decimal)).then(|| figures.join(" "))
}

fn load() -> Option<String> {
    let mut text = String::new();
    let file = File::open(super::record::LOAD_SOURCE).ok()?;
    let read = file.take(LOAD_BYTES + 1).read_to_string(&mut text).ok()?;
    (read as u64 <= LOAD_BYTES)
        .then(|| load_figures(&text))
        .flatten()
}

fn tagged(out: &mut impl Write, tag: &str, text: &str) {
    let _ = write!(out, "\n{tag} {text}\n").and_then(|()| out.flush());
}

fn usage(why: &str) -> i32 {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "measure: {why}\n{USAGE}").and_then(|()| err.flush());
    2
}

fn regular(path: &Path) -> io::Result<Vec<u8>> {
    Mappings::read_bytes(path, FILE_BYTES, |_| true)
}

fn attribute(path: &Path) -> Option<String> {
    let bytes = Mappings::read_bytes(path, ATTRIBUTE_BYTES, |_| true).ok()?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

fn manifest(path: &Path) -> Result<WcManifest, String> {
    let private = |meta: &fs::Metadata| meta.uid() == 0 && meta.mode() & 0o022 == 0;
    let bytes = Mappings::read_bytes(path, FILE_BYTES, private)
        .map_err(|error| format!("{:?}", error.kind()))?;
    let text = String::from_utf8(bytes).map_err(|_| "not UTF-8")?;
    WcManifest::parse(&text).map_err(|error| format!("{error:?}"))
}

pub(crate) fn placed(dir: &Path) -> bool {
    let standing = (dir.ancestors()).find(|level| fs::symlink_metadata(level).is_ok());
    let resolved = standing.and_then(|level| fs::canonicalize(level).ok());
    outside_run(dir) && resolved.is_some_and(|level| outside_run(&level))
}

pub(crate) fn stale_step(requested_on_kernel: bool, recorded_on_kernel: bool) -> Binding {
    binding(Some(false), requested_on_kernel && recorded_on_kernel)
}

pub(crate) fn outside_run(path: &Path) -> bool {
    !(path.starts_with("/run") || path.starts_with("/var/run"))
}

pub(crate) fn state_rule(dir: &Path, owner: u32) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir).map_err(|error| format!("{:?}", error.kind()))?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o7777 != 0o700 {
        return Err("a directory of mode 0700 that the command's user owns".to_owned());
    }
    let canonical = fs::canonicalize(dir).map_err(|error| format!("{:?}", error.kind()))?;
    if !outside_run(&canonical) {
        return Err("a directory outside /run".to_owned());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) serial: String,
    pub(crate) namespace: String,
    pub(crate) size: u64,
    pub(crate) step: Binding,
    pub(crate) bound: Option<NvmeBinding>,
    pub(crate) resolved: Option<Controller>,
    pub(crate) boot: String,
}

pub(crate) fn mark(state: &Path, boot: &str) -> io::Result<()> {
    state::publish(state, UNSTOPPED, boot.as_bytes())
}

fn well_formed(boot: &[u8]) -> bool {
    let word = |byte: &u8| byte.is_ascii_hexdigit() || *byte == b'-';
    boot.len() == 36 && boot.iter().all(word)
}

pub(crate) fn marked(state: &Path, boot: &str) -> Result<(), String> {
    let failed = |error: io::Error| format!("{UNSTOPPED}: {error}");
    match state::read_bounded(state, UNSTOPPED, BOOT_BYTES).map_err(failed)? {
        None => Ok(()),
        Some(held) if held == boot.as_bytes() => Err(
            "a driver's stop was unproven in this boot: reboot the host before the next bind"
                .to_owned(),
        ),
        Some(held) if !well_formed(&held) => Err(format!(
            "{UNSTOPPED} holds no boot's id: reboot the host before the next bind and remove the file"
        )),
        Some(_) => state::remove(state, UNSTOPPED).map(drop).map_err(failed),
    }
}

pub(crate) fn device(inputs: &Inputs, host: &Host, lock: &OwnerLock) -> Result<Device, String> {
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
    marked(&inputs.state, &boot)?;
    let recorded = match lock.mappings() {
        Ok(mappings) => Some(mappings),
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("the mappings file: {error:?}")),
    };
    let held = match &recorded {
        None => None,
        Some(mappings) => {
            let check = mappings.check_current(&instance, &boot);
            Some(standing(
                mappings.nvme.as_ref(),
                mappings.eni.is_some(),
                check,
            )?)
        }
    };
    let named = host.sys.join("block").join(&namespace);
    if let Some((nvme, true)) = held {
        match fs::symlink_metadata(&named) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "{namespace} is a live node beside the bound volume"
                ));
            }
            Err(error) => return Err(format!("{namespace}: {:?}", error.kind())),
        }
        return Ok(Device {
            serial: nvme.serial.clone(),
            namespace,
            size: nvme.capacity,
            step: Binding::Reuse,
            bound: Some(nvme.clone()),
            resolved: None,
            boot,
        });
    }
    let on_kernel = |bdf: &str| host.driver(bdf).as_deref() == Some(KERNEL_DRIVER);
    let recorded_on_kernel = held.is_none_or(|(nvme, _)| on_kernel(&nvme.bdf));
    let sysfs = host
        .sys
        .join("block")
        .join(&namespace)
        .join("device/serial");
    let serial = attribute(&sysfs).ok_or("the serial is unreadable")?;
    let controller = host
        .resolve(&DeviceRequest::ebs(&serial))
        .map_err(|error| format!("the controller: {error:?}"))?;
    if controller.namespace != namespace {
        return Err(format!("the serial resolves to {}", controller.namespace));
    }
    let step = match held {
        None => Binding::Bind,
        Some(_) => stale_step(on_kernel(&controller.bdf), recorded_on_kernel),
    };
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity,
        step,
        bound: held.map(|(nvme, _)| nvme.clone()),
        resolved: Some(controller),
        boot,
    })
}

pub(crate) fn fits(bytes: u64, size: u64) -> bool {
    bytes
        .checked_add(BLOCK as u64)
        .is_some_and(|end| end <= size)
}

pub(crate) fn claimed(state: &Path, line: &str) -> io::Result<bool> {
    let name = super::record::IDENTITY;
    let (process, ticks) = (std::process::id(), clock_us().unwrap_or(0));
    let staged = state.join(format!(".{name}.{process}.{ticks}.claim"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    let linked = file
        .write_all(line.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::hard_link(&staged, state.join(name)));
    let _ = fs::remove_file(&staged);
    match linked {
        Ok(()) => state::sync_directory(state).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn admitted(state: &Path, line: &str, step: Binding) -> Result<(), String> {
    admitted_by(state, line, step, || claimed(state, line))
}

pub(crate) fn admitted_by(
    state: &Path,
    line: &str,
    step: Binding,
    claim: impl FnOnce() -> io::Result<bool>,
) -> Result<(), String> {
    let failed = |error: io::Error| format!("KESTRIKE_CELL_STATE: {error}");
    let synced = || state::sync_directory(state).map_err(failed);
    let held = || state::read_bounded(state, super::record::IDENTITY, line.len()).map_err(failed);
    let other = || Err("the state directory is of another run, cycle, size or device".to_owned());
    match held()? {
        Some(held) if held == line.as_bytes() => synced(),
        Some(_) => other(),
        None if step == Binding::Reuse => {
            Err("the state directory holds a bound volume and no identity record".to_owned())
        }
        None => match claim().map_err(failed)? {
            true => Ok(()),
            false => match held()? {
                Some(held) if held == line.as_bytes() => synced(),
                _ => other(),
            },
        },
    }
}

pub(crate) fn retired(state: &Path) -> Result<(), String> {
    let names = [
        super::record::RECORD,
        super::record::SAMPLES,
        MEASURES,
        TAPE,
    ];
    names.iter().try_for_each(|stale| {
        let removed = state::remove(state, stale).map(drop);
        removed.map_err(|error| format!("{stale}: {:?}", error.kind()))
    })
}

pub(crate) fn cleared(step: Binding, state: &Path) -> Result<(), String> {
    match step {
        Binding::RemoveThenBind => Mappings::discard(&mappings_path(state))
            .map_err(|error| format!("mappings: {:?}", error.kind())),
        _ => Ok(()),
    }
}

pub(crate) fn settled(state: &Path, owner: u32) -> Result<(), String> {
    if !placed(state) {
        return Err("KESTRIKE_CELL_STATE: a directory outside /run".to_owned());
    }
    prepare_state_dir(state, owner)
        .and_then(|()| persisted(state))
        .map_err(|error| format!("KESTRIKE_CELL_STATE: {error}"))
}

pub(crate) fn admit(
    inputs: &Inputs,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(Device, OwnerLock), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    state_rule(&inputs.state, owner).map_err(stated)?;
    let lock = OwnerLock::acquire(&inputs.state)
        .map_err(|error| stated(format!("the owner lock: {:?}", error.kind())))?;
    let device = probe(&lock).map_err(|error| format!("KESTRIKE_CELL_DEVICE: {error}"))?;
    if !fits(inputs.bytes, device.size) {
        return Err("KESTRIKE_CELL_BYTES".to_owned());
    }
    let line = identity(inputs, &device.serial, &device.namespace);
    admitted(&inputs.state, &line, device.step)?;
    Ok((device, lock))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    None,
    Stale,
    Unrestored,
}

fn bind(
    device: &Device,
    manifest: &WcManifest,
    binder: &Binder<SysfsKernel>,
    lock: OwnerLock,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    inputs: &Inputs,
) -> Result<NvmeBinding, (String, Standing)> {
    let standing = standing_of(device.step);
    let again = self::device(inputs, &binder.host, &lock).map_err(|why| (why, standing))?;
    if again != *device {
        let why = "the device changed behind its admission".to_owned();
        return Err((why, standing));
    }
    match device.step {
        Binding::Reuse => {
            let held = device.bound.clone();
            return held.ok_or_else(|| ("the reused binding".to_owned(), Standing::Stale));
        }
        Binding::Refuse => {
            let why =
                "the mappings file is of another boot and the controller is off its kernel driver";
            return Err((why.to_owned(), Standing::Stale));
        }
        Binding::RemoveThenBind | Binding::Bind => {}
    }
    cleared(device.step, &binder.state_dir).map_err(|why| (why, Standing::Stale))?;
    drop(lock);
    if !clock().is_some_and(|now| now < limit_us) {
        return Err((
            "the limit passed ahead of the bind".to_owned(),
            Standing::None,
        ));
    }
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(&device.serial)),
        eni: None,
        posture: VfioPosture {
            allow_no_iommu: no_iommu_allowed(),
        },
        wc: manifest,
        others: &[],
    };
    let bound = binder.bind(&request).map_err(|error| {
        let standing = match &error {
            BindError::Unrestored(_) => Standing::Unrestored,
            _ => Standing::None,
        };
        (format!("bind: {error}"), standing)
    })?;
    let unrecorded = || ("bind: no volume recorded".to_owned(), Standing::Unrestored);
    bound.nvme.ok_or_else(unrecorded)
}

fn timely(
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    device: &Device,
    lock: OwnerLock,
) -> Result<OwnerLock, (String, Standing)> {
    if clock().is_some_and(|now| now < limit_us) {
        return Ok(lock);
    }
    drop(lock);
    let why = "the limit passed ahead of the bind".to_owned();
    Err((why, standing_of(device.step)))
}

fn standing_of(step: Binding) -> Standing {
    match step {
        Binding::Reuse => Standing::Unrestored,
        Binding::Bind => Standing::None,
        Binding::RemoveThenBind | Binding::Refuse => Standing::Stale,
    }
}

pub(crate) fn custody_begun(state: &Path, boot: &str, early: bool) -> Result<(), String> {
    match early {
        true => mark(state, boot).map_err(|error| format!("{UNSTOPPED}: {:?}", error.kind())),
        false => Ok(()),
    }
}

pub(crate) fn custody_ended<T>(
    state: &Path,
    boot: &str,
    early: bool,
    ended: Result<(T, Stopped), String>,
) -> Result<(T, Stopped), String> {
    let unwritten = |error: io::Error| format!("{UNSTOPPED}: {:?}", error.kind());
    let unproven = matches!(&ended, Ok((_, Stopped::Unproven(_))));
    let kept = match (unproven, early) {
        (true, _) => mark(state, boot),
        (false, true) => state::remove(state, UNSTOPPED).map(drop),
        (false, false) => Ok(()),
    };
    match (ended, kept.map_err(unwritten)) {
        (ended, Ok(())) => ended,
        (Ok((ran, Stopped::Unproven(what))), Err(error)) => {
            Ok((ran, Stopped::Unproven(format!("{what}; {error}"))))
        }
        (Ok((ran, _)), Err(error)) => Ok((ran, Stopped::Unfinished(error))),
        (Err(refused), Err(error)) => Err(format!("{refused}; {error}")),
    }
}

pub(crate) fn redrawn<T>(
    mut draw: impl FnMut() -> std::collections::VecDeque<Result<T, Refused>>,
    reset: impl FnOnce() -> Result<(), String>,
) -> Result<std::collections::VecDeque<Result<T, Refused>>, String> {
    let first = draw();
    if first.iter().all(Result::is_ok) {
        return Ok(first);
    }
    reset()?;
    let second = draw();
    match second.iter().all(Result::is_ok) {
        true => Ok(second),
        false => Err("the soak store refuses a session".to_owned()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    Clean,
    Unfinished(String),
    Unproven(String),
}

pub(crate) fn advanced(mut draw: impl FnMut() -> Option<u64>, last: u64, tries: usize) -> bool {
    for _ in 0..tries {
        match draw() {
            Some(session) if session > last => return true,
            Some(_) => {}
            None => return false,
        }
    }
    false
}

fn tenures(
    inputs: &Inputs,
    binding: &NvmeBinding,
    plan: &Plan,
    tape: &Tape,
    io: &mut Option<serde_json::Value>,
    boot: &str,
    custody: &mut Option<OwnerLock>,
) -> Result<(Ran, Stopped), String> {
    if !clock_us().is_some_and(|now| now < plan.limit_us) {
        return Err("the limit passed ahead of the first tenure".to_owned());
    }
    let (lock, env) = bound(&inputs.state, binding).map_err(|refused| refused.code)?;
    let early = no_iommu_allowed();
    if let Err(why) = custody_begun(&inputs.state, boot, early) {
        return Err(match unbound(env) {
            Ok(()) => why,
            Err(unfinished) => format!("{why}; {unfinished}"),
        });
    }
    let ended = driven(inputs, binding, (plan, tape), io, (lock, env), custody);
    custody_ended(&inputs.state, boot, early, ended)
}

fn driven(
    inputs: &Inputs,
    binding: &NvmeBinding,
    (plan, tape): (&Plan, &Tape),
    io: &mut Option<serde_json::Value>,
    (mut lock, env): (OwnerLock, Environment),
    custody: &mut Option<OwnerLock>,
) -> Result<(Ran, Stopped), String> {
    // A session draw borrows the owner lock exclusively and every driver borrows it shared, so the two sessions an open can take are drawn for all opens ahead of the rig.
    let sessions = redrawn(
        || authorities(&mut lock, 2 * OPENS),
        || remove_store(&inputs.state).map_err(|cut| cut.what),
    );
    let authorities = match sessions {
        Ok(authorities) => authorities,
        Err(what) => {
            return Err(match unbound(env) {
                Ok(()) => what,
                Err(unfinished) => format!("{what}; {unfinished}"),
            });
        }
    };
    let arena = match arena(&plan.shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => {
            return Err(match unbound(env) {
                Ok(()) => refused.code,
                Err(unfinished) => format!("{}; {unfinished}", refused.code),
            });
        }
    };
    let guard = AbortOnUnwind;
    let mut rig = Spdk {
        lock: &lock,
        env: &env,
        arena: &arena,
        registration: None,
        authorities,
        serial: binding.serial.clone(),
        bytes: plan.shape.bytes,
        unstopped: false,
        io: None,
    };
    let ran = five_phases(&mut rig, &inputs.state, plan, tape, clock_us);
    *io = rig.io.take();
    let idle = rig.registration.is_none() && !rig.unstopped;
    drop(rig);
    drop(guard);
    if !idle {
        // A driver whose stop is unproven may still reach the arena, so the environment stays unfinished and the arena mapped until the process ends.
        std::mem::forget((env, arena));
        *custody = Some(lock);
        return Ok((
            ran,
            Stopped::Unproven("a driver's stop is unproven".to_owned()),
        ));
    }
    let last = ran.opens.iter().filter_map(|open| open.session).max();
    let behind = last.is_some_and(|last| {
        let tries = usize::try_from(last).map_or(usize::MAX, |last| last.saturating_add(2));
        let timely = || clock_us().filter(|now| *now < plan.limit_us);
        !advanced(|| timely().and_then(|_| drawn(&mut lock)), last, tries)
    });
    let stopped = match finish(env, arena) {
        Ok(()) if behind => {
            Stopped::Unfinished("the soak store stayed behind the run's sessions".to_owned())
        }
        Ok(()) => Stopped::Clean,
        Err(unfinished) => Stopped::Unfinished(unfinished),
    };
    Ok((ran, stopped))
}

pub(crate) fn staged<T>(
    tape: Result<Tape, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    tenures: impl FnOnce(&Tape) -> Result<T, String>,
) -> Result<T, String> {
    let tape = tape?;
    if !clock().is_some_and(|now| now < limit_us) {
        return Err("the limit passed ahead of the first tenure".to_owned());
    }
    tenures(&tape)
}

pub(crate) struct Concluded {
    pub(crate) ran: Result<Ran, String>,
    pub(crate) released: Released,
    pub(crate) teardown: Option<String>,
    pub(crate) unstopped: bool,
}

pub(crate) fn concluded(
    ran: Result<(Ran, Stopped), String>,
    release: impl FnOnce() -> Released,
) -> Concluded {
    let (ran, stopped) = match ran {
        Ok((ran, stopped)) => (Ok(ran), stopped),
        Err(refused) => (Err(refused), Stopped::Clean),
    };
    let (teardown, unstopped) = match stopped {
        Stopped::Clean => (None, false),
        Stopped::Unfinished(what) => (Some(what), false),
        Stopped::Unproven(what) => (Some(what), true),
    };
    let released = if unstopped {
        Err("no release behind an unproven driver stop".to_owned())
    } else {
        release()
    };
    Concluded {
        ran,
        released,
        teardown,
        unstopped,
    }
}

pub(crate) fn awaited<T>(
    mut probe: impl FnMut() -> Option<T>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    pause: impl Fn(),
) -> Option<T> {
    loop {
        if !clock().is_some_and(|now| now < limit_us) {
            return None;
        }
        if let Some(found) = probe() {
            return Some(found);
        }
        pause();
    }
}

pub(crate) fn node_entry(sys: &Path, rdev: u64) -> PathBuf {
    let (major, minor) = (libc::major(rdev), libc::minor(rdev));
    sys.join(format!("dev/block/{major}:{minor}"))
}

pub(crate) fn node_serial(sys: &Path, rdev: u64) -> PathBuf {
    node_entry(sys, rdev).join("device/serial")
}

pub(crate) fn read_label(read: io::Result<usize>) -> String {
    match read {
        Ok(BLOCK) => "ok".to_owned(),
        Ok(short) => format!("Short {short}"),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("{:?} errno {code}", error.kind()),
            None => format!("{:?}", error.kind()),
        },
    }
}

fn kernel_read(host: &Host, serial: &str, whole: Option<&NvmeBinding>) -> Option<String> {
    let controller = host.resolve(&DeviceRequest::ebs(serial)).ok()?;
    if whole.is_some_and(|expected| !same_namespace(&controller, expected)) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(host.dev.join(&controller.namespace))
        .ok()?;
    let meta = file.metadata().ok()?;
    let number = format!("{}:{}", libc::major(meta.rdev()), libc::minor(meta.rdev()));
    let named = (host.sys.join("block")).join(&controller.namespace);
    if !meta.file_type().is_block_device()
        || attribute(&named.join("dev")) != Some(number)
        || attribute(&node_serial(&host.sys, meta.rdev())).as_deref() != Some(serial)
    {
        return None;
    }
    let number = attribute(&node_entry(&host.sys, meta.rdev()).join("nsid"));
    if whole.is_some_and(|expected| number != Some(expected.nsid.to_string())) {
        return None;
    }
    let mut buffer = vec![0u8; 2 * BLOCK];
    let at = buffer.as_ptr().align_offset(BLOCK);
    let block = buffer.get_mut(at..at.saturating_add(BLOCK))?;
    Some(read_label(file.read_at(block, 0)))
}

fn release(
    serial: &str,
    whole: Option<&NvmeBinding>,
    binder: &Binder<SysfsKernel>,
    limit_us: u64,
) -> Released {
    let lock = OwnerLock::acquire(&binder.state_dir)
        .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))?;
    let (instance, boot) =
        (binder.host.instance_and_boot()).ok_or("release: the host's identity")?;
    admitted_volume(&lock, (&instance, &boot), serial, whole)
        .map_err(|refused| format!("release: the mappings file: {}", refused.code))?;
    drop(lock);
    binder
        .release(&[])
        .map_err(|error| format!("release: {error}"))?;
    let mut now = clock_us;
    let read = awaited(
        || kernel_read(&binder.host, serial, whole),
        &mut now,
        limit_us,
        || std::thread::sleep(NODE_POLL),
    );
    read.ok_or_else(|| "the volume's block node did not return inside the limit".to_owned())
}

pub(crate) fn sealed_by(
    mut ended: Ended,
    mut publish: impl FnMut(&[u8]) -> io::Result<()>,
    retire: impl FnOnce(),
) -> Ended {
    let line = format!("{}\n", ended.record);
    let Err(error) = publish(line.as_bytes()) else {
        return ended;
    };
    ended.exit = 1;
    ended.measures.clear();
    ended.record["exit"] = 1.into();
    ended.record["measures"] = 0.into();
    ended.record["verdict"] = serde_json::Value::Null;
    ended.record["unsynced"] = format!("{:?}", error.kind()).into();
    let amended = format!("{}\n", ended.record);
    if publish(amended.as_bytes()).is_err() {
        retire();
    }
    ended
}

pub(crate) fn sealed(inputs: &Inputs, ended: Ended, locked: bool) -> Ended {
    let name = super::record::RECORD;
    let retire = || {
        if locked {
            let _ = state::remove(&inputs.state, name);
        }
    };
    let publish = |line: &[u8]| match locked {
        true => state::publish(&inputs.state, name, line),
        false => Err(io::Error::new(io::ErrorKind::WouldBlock, "the owner lock")),
    };
    sealed_by(ended, publish, retire)
}

pub(crate) fn finished(inputs: &Inputs, ended: Ended, locked: bool, out: &mut impl Write) -> i32 {
    let ended = sealed(inputs, ended, locked);
    for measure in &ended.measures {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text);
    }
    tagged(out, "RECORD", &ended.record.to_string());
    ended.exit
}

pub(crate) fn published(
    state: &Path,
    text: &str,
    held: Option<OwnerLock>,
) -> (Option<OwnerLock>, Option<String>) {
    let lock = held.or_else(|| OwnerLock::acquire(state).ok());
    let name = super::record::SAMPLES;
    let written = (lock.as_ref()).map(|_| state::publish(state, name, text.as_bytes()));
    if matches!(written, Some(Err(_))) {
        let _ = state::remove(state, name);
    }
    let digest = matches!(written, Some(Ok(()))).then(|| sha256_of(text.as_bytes()));
    (lock, digest)
}

pub(crate) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, String> {
    if !kept {
        return Err("the samples file was not published".to_owned());
    }
    let lines = judge()?;
    match clock() {
        Some(now) if now < limit_us => Ok(lines),
        _ => Err("the judge ended past the limit".to_owned()),
    }
}

pub(crate) fn persisted(dir: &Path) -> io::Result<()> {
    (dir.ancestors().skip(1)).try_for_each(|above| match above.as_os_str().is_empty() {
        true => File::open(".")?.sync_all(),
        false => File::open(above)?.sync_all(),
    })
}

pub(crate) fn pinned(inputs: &mut Inputs) -> Result<(File, String), String> {
    let named = || "KESTRIKE_CELL_TOOLS".to_owned();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&inputs.tools)
        .map_err(|_| named())?;
    let meta = file.metadata().map_err(|_| named())?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(named());
    }
    let digest = sha256_through(&file).map_err(|_| named())?;
    let mut magic = [0u8; 4];
    if file.read_exact_at(&mut magic, 0).is_err() || &magic != b"\x7fELF" {
        return Err(named());
    }
    inputs.tools = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    Ok((file, digest))
}

pub(crate) fn unchanged(mut tools: &File, digest: &str) -> Result<(), String> {
    let read = tools
        .seek(SeekFrom::Start(0))
        .and_then(|_| sha256_through(tools));
    match read {
        Ok(now) if now == digest => Ok(()),
        _ => Err("the tools binary changed behind its digest".to_owned()),
    }
}

pub(crate) struct Checked {
    pub(crate) inputs: Inputs,
    pub(crate) workload: Workload,
    pub(crate) plan: Plan,
    pub(crate) executable_sha256: String,
    pub(crate) tools_sha256: String,
    tools: File,
    bytes: Vec<u8>,
    limit_us: u64,
}

pub(crate) fn checked(var: &dyn Fn(&str) -> Option<String>) -> Result<Checked, String> {
    let mut inputs = Inputs::read(var)?;
    let own = [
        super::record::RECORD,
        super::record::SAMPLES,
        super::record::IDENTITY,
        MEASURES,
        TAPE,
        UNSTOPPED,
        state::OWNER,
        "mappings",
        "bind.lock",
    ];
    let given = [
        ("WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("WORKLOAD", Some(&inputs.workload)),
        ("TOOLS", Some(&inputs.tools)),
        ("TOP", Some(&inputs.top)),
        ("TARGETS", inputs.targets.as_ref()),
    ];
    for (name, path) in given {
        let owned = path.is_some_and(|path| {
            path.parent() == Some(inputs.state.as_path())
                && (path.file_name().and_then(|name| name.to_str()))
                    .is_some_and(|name| own.contains(&name))
        });
        if owned {
            return Err(format!("KESTRIKE_CELL_{name}"));
        }
    }
    let limit_us = clock_us()
        .and_then(|first| first.checked_add(inputs.limit_s.checked_mul(1_000_000)?))
        .ok_or("the clock")?;
    let bytes = regular(&inputs.workload).map_err(|_| "KESTRIKE_CELL_WORKLOAD")?;
    let workload =
        Workload::parse(&bytes).map_err(|error| format!("KESTRIKE_CELL_WORKLOAD: {error}"))?;
    if !workload.seeds.contains(&inputs.seed) {
        return Err("KESTRIKE_CELL_SEED".to_owned());
    }
    let plan = workload
        .plan(&inputs.run, inputs.bytes, limit_us)
        .ok_or("KESTRIKE_CELL_WORKLOAD: a figure past the address space")?;
    if inputs.bytes != workload.volume_bytes() {
        return Err("KESTRIKE_CELL_BYTES".to_owned());
    }
    (plan.shape.layout()).map_err(|error| format!("KESTRIKE_CELL_WORKLOAD: {error}"))?;
    (plan.shape.prefix()).map_err(|error| format!("KESTRIKE_CELL_BYTES: {error}"))?;
    workload.held(&plan.shape)?;
    let (tools, tools_sha256) = pinned(&mut inputs)?;
    if (inputs.targets.as_deref()).is_some_and(|targets| regular(targets).is_err()) {
        return Err("KESTRIKE_CELL_TARGETS".to_owned());
    }
    let executable_sha256 = File::open("/proc/self/exe")
        .and_then(|file| sha256_through(&file))
        .map_err(|error| format!("the test executable: {:?}", error.kind()))?;
    Ok(Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools_sha256,
        tools,
        bytes,
        limit_us,
    })
}

fn command(var: &dyn Fn(&str) -> Option<String>) -> i32 {
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools_sha256,
        tools,
        bytes,
        limit_us,
    } = match checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let manifest = match manifest(&inputs.wc_manifest) {
        Ok(manifest) => manifest,
        Err(error) => return usage(&format!("KESTRIKE_CELL_WC_MANIFEST: {error}")),
    };
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let (device, lock) = match admit(&inputs, 0, |lock| device(&inputs, &host, lock)) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: Some(tools_sha256.clone()),
        workload_sha256: workload_sha256.clone(),
        samples_sha256: None,
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        io: None,
    };
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: inputs.state.clone(),
    };
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: match standing {
            Standing::None => Err("no bind stood".to_owned()),
            Standing::Stale => Err("a mappings file of another boot stands".to_owned()),
            Standing::Unrestored => {
                release(&device.serial, device.bound.as_ref(), &binder, limit_us)
            }
        },
        teardown: None,
        unstopped: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
    } = match retired(&inputs.state)
        .map_err(|why| (why, standing_of(device.step)))
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            bind(&device, &manifest, &binder, lock, clock, &inputs)
        }) {
        Ok(binding) => {
            let tape = taped(
                &inputs,
                (&workload.kind, &workload_sha256),
                workload.tape_bytes(),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| unchanged(&tools, &tools_sha256).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape)?;
                let io = &mut provenance.io;
                tenures(
                    &inputs,
                    &binding,
                    &plan,
                    tape,
                    io,
                    &device.boot,
                    &mut custody,
                )
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &binder, limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let samples = inputs.state.join(super::record::SAMPLES);
    let (sealing, digest) = match &ran {
        Ok(ran) => published(&inputs.state, ran.samples.text(), custody),
        Err(_) => (
            custody.or_else(|| OwnerLock::acquire(&inputs.state).ok()),
            None,
        ),
    };
    provenance.samples_sha256 = digest;
    provenance.load_end = load();
    provenance.limit_reached = clock_us().is_none_or(|now| now >= limit_us);
    let kept = provenance.samples_sha256.is_some();
    let mut after = clock_us;
    let judge = || {
        let judge = || {
            let lines = judged(&inputs, &workload.kind, &samples, (&mut now, limit_us))?;
            let same = unchanged(&tools, &tools_sha256);
            if same.is_err() {
                let _ = state::remove(&inputs.state, MEASURES);
            }
            same.map(|()| lines)
        };
        guarded(kept, judge, &mut after, limit_us)
    };
    let ended = ended(
        (&inputs, &workload.kind),
        ran.as_ref().map_err(Clone::clone),
        released,
        judge,
        provenance,
    );
    let locked = sealing.is_some();
    let exit = finished(&inputs, ended, locked, &mut std::io::stdout().lock());
    drop((sealing, tools));
    exit
}

/// The measured run on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    std::process::exit(command(&|name| std::env::var(name).ok()));
}
