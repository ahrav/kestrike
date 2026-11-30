//! The ignored case `measure`: inputs, identity and bind, the tape, five phases, release, the judge and `RECORD`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::device::{
    Spdk, admitted_volume, arena, authorities, bound, finish, no_iommu_allowed, standing, unbound,
};
use super::inputs::{Inputs, USAGE, Workload};
use super::phases::{Plan, Ran, five_phases};
use super::record::{Binding, Ended, Provenance, Released, binding, ended, identity};
use super::state;
use super::tape::Tape;
use super::tools::{judged, sha256_of, sha256_through, taped};
use crate::bind::{
    BindError, BindRequest, Binder, DeviceRequest, Host, Mappings, MappingsError, OwnerLock,
    SysfsKernel, VfioPosture, WcManifest, mappings_path, prepare_state_dir,
};
use crate::storage::owner_fixture::TestPlatform;

const KERNEL_DRIVER: &str = "nvme";
const BLOCK: usize = 4096;
const NODE_POLL: Duration = Duration::from_millis(50);
const OPENS: usize = 3;
const FILE_BYTES: u64 = 1 << 20;
const ATTRIBUTE_BYTES: u64 = 4096;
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
}

fn device(inputs: &Inputs, host: &Host, lock: &OwnerLock) -> Result<Device, String> {
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let recorded = match lock.mappings() {
        Ok(mappings) => Some(mappings),
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("the mappings file: {error:?}")),
    };
    let held = match &recorded {
        None => None,
        Some(mappings) => {
            let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
            let check = mappings.check_current(&instance, &boot);
            Some(standing(
                mappings.nvme.as_ref(),
                mappings.eni.is_some(),
                check,
            )?)
        }
    };
    if let Some((nvme, true)) = held {
        return Ok(Device {
            serial: nvme.serial.clone(),
            namespace,
            size: nvme.capacity,
            step: Binding::Reuse,
        });
    }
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
    let kernel = host.driver(&controller.bdf).as_deref() == Some(KERNEL_DRIVER);
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity,
        step: binding(held.map(|_| false), kernel),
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
    let failed = |error: io::Error| format!("KESTRIKE_CELL_STATE: {error}");
    let held = || state::read_bounded(state, super::record::IDENTITY, line.len()).map_err(failed);
    let other = || Err("the state directory is of another run, cycle, size or device".to_owned());
    match held()? {
        Some(held) if held == line.as_bytes() => Ok(()),
        Some(_) => other(),
        None if step == Binding::Reuse => {
            Err("the state directory holds a bound volume and no identity record".to_owned())
        }
        None if claimed(state, line).map_err(failed)? => Ok(()),
        None => match held()? {
            Some(held) if held == line.as_bytes() => Ok(()),
            _ => other(),
        },
    }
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
    state::remove(&inputs.state, super::record::RECORD)
        .map_err(|error| stated(format!("{}: {error}", super::record::RECORD)))?;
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
) -> Result<(), (String, Standing)> {
    match device.step {
        Binding::Reuse => return Ok(()),
        Binding::Refuse => {
            let why =
                "the mappings file is of another boot and the controller is off its kernel driver";
            return Err((why.to_owned(), Standing::Stale));
        }
        Binding::RemoveThenBind => {
            Mappings::discard(&mappings_path(&binder.state_dir))
                .map_err(|error| (format!("mappings: {error}"), Standing::Stale))?;
        }
        Binding::Bind => {}
    }
    drop(lock);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(&device.serial)),
        eni: None,
        posture: VfioPosture {
            allow_no_iommu: no_iommu_allowed(),
        },
        wc: manifest,
        others: &[],
    };
    binder.bind(&request).map(drop).map_err(|error| {
        let standing = match &error {
            BindError::Unrestored(_) => Standing::Unrestored,
            _ => Standing::None,
        };
        (format!("bind: {error}"), standing)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    Clean,
    Unfinished(String),
    Unproven(String),
}

fn tenures(
    inputs: &Inputs,
    serial: &str,
    plan: &Plan,
    tape: &Tape,
) -> Result<(Ran, Stopped), String> {
    let (mut lock, env) = bound(&inputs.state, serial).map_err(|refused| refused.code)?;
    let authorities = authorities(&mut lock, 2 * OPENS);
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
        serial: serial.to_owned(),
        bytes: plan.shape.bytes,
        unstopped: false,
    };
    let ran = five_phases(&mut rig, &inputs.state, plan, tape, clock_us);
    let idle = rig.registration.is_none() && !rig.unstopped;
    drop(rig);
    drop(guard);
    if !idle {
        std::mem::forget((env, arena));
        return Ok((
            ran,
            Stopped::Unproven("a driver's stop is unproven".to_owned()),
        ));
    }
    let stopped = match finish(env, arena) {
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
        Released {
            release: Err("no release behind an unproven driver stop".to_owned()),
            kernel_read: None,
        }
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
        if let Some(found) = probe() {
            return Some(found);
        }
        if !clock().is_some_and(|now| now < limit_us) {
            return None;
        }
        pause();
    }
}

pub(crate) fn node_serial(sys: &Path, rdev: u64) -> PathBuf {
    let (major, minor) = (libc::major(rdev), libc::minor(rdev));
    sys.join(format!("dev/block/{major}:{minor}/device/serial"))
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

fn kernel_read(host: &Host, serial: &str) -> Option<String> {
    let controller = host.resolve(&DeviceRequest::ebs(serial)).ok()?;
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
    let mut buffer = vec![0u8; 2 * BLOCK];
    let at = buffer.as_ptr().align_offset(BLOCK);
    let block = buffer.get_mut(at..at.saturating_add(BLOCK))?;
    Some(read_label(file.read_at(block, 0)))
}

fn release(serial: &str, binder: &Binder<SysfsKernel>, limit_us: u64) -> Released {
    let refused = |why: String| Released {
        release: Err(format!("release: {why}")),
        kernel_read: None,
    };
    let recorded = OwnerLock::acquire(&binder.state_dir)
        .map_err(|error| format!("the owner lock: {:?}", error.kind()))
        .and_then(|lock| {
            let (instance, boot) =
                (binder.host.instance_and_boot()).ok_or("the host's identity")?;
            admitted_volume(&lock, (&instance, &boot), serial)
                .map_err(|refused| format!("the mappings file: {}", refused.code))
        });
    if let Err(why) = recorded {
        return refused(why);
    }
    if let Err(error) = binder.release(&[]) {
        return refused(error.to_string());
    }
    let mut now = clock_us;
    let read = awaited(
        || kernel_read(&binder.host, serial),
        &mut now,
        limit_us,
        || std::thread::sleep(NODE_POLL),
    );
    match read {
        Some(read) => Released {
            release: Ok(()),
            kernel_read: Some(read),
        },
        None => Released {
            release: Err("the volume's block node did not return inside the limit".to_owned()),
            kernel_read: None,
        },
    }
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

pub(crate) fn sealed(inputs: &Inputs, ended: Ended) -> Ended {
    let name = super::record::RECORD;
    sealed_by(
        ended,
        |line| state::publish(&inputs.state, name, line),
        || drop(state::remove(&inputs.state, name)),
    )
}

pub(crate) fn finished(inputs: &Inputs, ended: Ended, out: &mut impl Write) -> i32 {
    let ended = sealed(inputs, ended);
    for measure in &ended.measures {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text);
    }
    tagged(out, "RECORD", &ended.record.to_string());
    ended.exit
}

pub(crate) fn published(state: &Path, text: &str) -> Option<(OwnerLock, String)> {
    let lock = OwnerLock::acquire(state).ok()?;
    state::publish(state, super::record::SAMPLES, text.as_bytes()).ok()?;
    Some((lock, sha256_of(text.as_bytes())))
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
    (dir.ancestors().skip(1)).try_for_each(|above| File::open(above)?.sync_all())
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
    inputs.tools = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    Ok((file, digest))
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
    (plan.shape.large_objects()).map_err(|error| format!("KESTRIKE_CELL_BYTES: {error}"))?;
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
    if let Err(error) = prepare_state_dir(&inputs.state, 0).and_then(|()| persisted(&inputs.state))
    {
        return usage(&format!("KESTRIKE_CELL_STATE: {error}"));
    }
    let (device, lock) = match admit(&inputs, 0, |lock| device(&inputs, &host, lock)) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: Some(tools_sha256),
        workload_sha256: workload_sha256.clone(),
        samples_sha256: None,
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
    };
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: inputs.state.clone(),
    };
    let mut now = clock_us;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: match standing {
            Standing::None => Released {
                release: Err("no bind stood".to_owned()),
                kernel_read: None,
            },
            Standing::Stale => Released {
                release: Err("a mappings file of another boot stands".to_owned()),
                kernel_read: None,
            },
            Standing::Unrestored => release(&device.serial, &binder, limit_us),
        },
        teardown: None,
        unstopped: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
    } = match bind(&device, &manifest, &binder, lock) {
        Ok(()) => {
            let tape = taped(
                &inputs,
                (&workload.kind, &workload_sha256),
                (&mut now, limit_us),
            );
            let ran = staged(tape, &mut now, limit_us, |tape| {
                tenures(&inputs, &device.serial, &plan, tape)
            });
            concluded(ran, || release(&device.serial, &binder, limit_us))
        }
        Err((why, standing)) => unbound(why, standing),
    };
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let samples = inputs.state.join(super::record::SAMPLES);
    let held = (ran.as_ref().ok()).and_then(|ran| published(&inputs.state, ran.samples.text()));
    provenance.samples_sha256 = held.as_ref().map(|(_, digest)| digest.clone());
    provenance.load_end = load();
    provenance.limit_reached = clock_us().is_none_or(|now| now >= limit_us);
    let kept = held.is_some();
    let mut after = clock_us;
    let judge = || {
        let judge = || judged(&inputs, &workload.kind, &samples, (&mut now, limit_us));
        guarded(kept, judge, &mut after, limit_us)
    };
    let ended = ended(
        (&inputs, &workload.kind),
        ran.as_ref().map_err(Clone::clone),
        released,
        judge,
        provenance,
    );
    let exit = finished(&inputs, ended, &mut std::io::stdout().lock());
    drop((held, tools));
    exit
}

/// The measured run on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    std::process::exit(command(&|name| std::env::var(name).ok()));
}
