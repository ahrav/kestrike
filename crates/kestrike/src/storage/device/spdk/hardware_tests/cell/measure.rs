//! The ignored case `measure`: inputs, identity and bind, the tape, five phases, release, the judge and `RECORD`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::binding::{self, Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound};
pub(crate) use super::binding::{cleared, stale_step};
use super::device::{
    Bound, Sessions, arena, bound, drawn, finish, held_dir, no_iommu_allowed, reported, unbound,
};
use super::inputs::{Base, Inputs, USAGE, Workload};
use super::ops::Pattern;
use super::owner::{Cpus, Shape, cpus, recover_store, startable};
use super::phases::{Plan, Ran, Step, gated};
use super::record::{Binding, Ended, JUDGE_LATE, Provenance, Released, Unjudged, ended, identity};
use super::samples::Samples;
use super::shape::Record;
use super::state;
use super::tape::Tape;
use super::tools::{
    Clock, MEASURES, TAPE, Tools, Unpinned, children_awaited, judged, limits_as_errors, sha256_of,
    sha256_through, taped, until,
};
use crate::native::Environment;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle;

const BLOCK: usize = 4096;
pub(crate) const NODE_POLL: Duration = Duration::from_millis(50);
const FILE_BYTES: u64 = 1 << 20;
const ATTRIBUTE_BYTES: usize = 4096;
const UNSTOPPED: &str = "cell-unstopped";
const BOOT_BYTES: usize = 256;
const LOAD_BYTES: usize = 256;
pub(crate) const SHIPPED_INSTALL_RUN: usize = 1 << 20;

pub(crate) fn clock_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).map(|ticks| ticks / 1_000)
}

/// An unreadable clock reads as past the limit; a reading equal to the limit is also past it.
pub(crate) fn inside(reading: Option<u64>, limit_us: u64) -> bool {
    reading.is_some_and(|now| now < limit_us)
}

pub(crate) fn load_figures(text: &str) -> Option<String> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let pair = |text: &str, by: char| {
        (text.split_once(by)).is_some_and(|(whole, part)| digits(whole) && digits(part))
    };
    let fields: Vec<&str> = text.strip_suffix('\n')?.split(' ').collect();
    let [one, five, fifteen, tasks, last] = fields.as_slice() else {
        return None;
    };
    let figures = [*one, *five, *fifteen];
    (figures.iter().all(|figure| pair(figure, '.')) && pair(tasks, '/') && digits(last))
        .then(|| figures.join(" "))
}

fn opened(path: &Path) -> Option<File> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = (OpenOptions::new().read(true).custom_flags(flags).open(path)).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn within(file: File, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

fn bounded(path: &Path, limit: usize) -> Option<Vec<u8>> {
    within(opened(path)?, limit)
}

/// `mount` returns the mount id of `file` and whether `file` is the root of that mount.
fn mount(file: &File) -> Option<(u64, bool)> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::uninit();
    let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
    let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
    // SAFETY: the path is a NUL-terminated empty string and `found` is writable for one `statx` record.
    let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // SAFETY: a zero result means the kernel filled the whole record.
    let found = unsafe { found.assume_init() };
    let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
    let known = found.stx_mask & mask != 0 && found.stx_attributes_mask & root != 0;
    known.then_some((found.stx_mnt_id, found.stx_attributes & root != 0))
}

fn on(file: &File, own: libc::c_long) -> bool {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `found` is writable for one `statfs` record.
    if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: a zero result means the kernel filled the whole record.
    let found = unsafe { found.assume_init() };
    found.f_type == own
}

fn base(root: &Path, own: libc::c_long) -> Option<u64> {
    let root = File::open(root).ok()?;
    let (base, mounted) = mount(&root)?;
    (!mounted || on(&root, own)).then_some(base)
}

fn shown(root: &Path, own: libc::c_long, path: &Path, limit: usize) -> Option<Vec<u8>> {
    let base = base(root, own)?;
    let file = opened(path)?;
    if mount(&file)?.0 != base {
        return None;
    }
    within(file, limit)
}

pub(crate) fn shown_directory(sys: &Path, dir: &Path) -> io::Result<()> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let opened = (OpenOptions::new().read(true).custom_flags(flags)).open(dir)?;
    let found = base(sys, libc::SYSFS_MAGIC).zip(mount(&opened));
    match found.is_some_and(|(base, (id, _))| base == id) {
        true => Ok(()),
        false => Err(io::Error::other("the directory is on another mount")),
    }
}

/// `shown_attribute` checks and reads `path` through the same descriptor. The descriptor must share `sys`'s mount. If `sys` is a mount root, its filesystem must be sysfs.
pub(crate) fn shown_attribute(sys: &Path, path: &Path) -> Option<String> {
    let bytes = shown(sys, libc::SYSFS_MAGIC, path, ATTRIBUTE_BYTES)?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

pub(crate) fn load_of(proc: &Path, source: &Path) -> Option<String> {
    let bytes = shown(proc, libc::PROC_SUPER_MAGIC, source, LOAD_BYTES)?;
    load_figures(std::str::from_utf8(&bytes).ok()?)
}

fn load() -> Option<String> {
    let source = Path::new(super::record::LOAD_SOURCE);
    load_of(source.parent()?, source)
}

pub(crate) fn tagged(out: &mut impl Write, tag: &str, text: &str) -> io::Result<()> {
    write!(out, "\n{tag} {text}\n").and_then(|()| out.flush())
}

fn usage(why: &str) -> i32 {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "measure: {why}\n{USAGE}").and_then(|()| err.flush());
    2
}

pub(crate) fn regular(path: &Path) -> io::Result<Vec<u8>> {
    binding::read_bytes(path, FILE_BYTES, |_| true)
}

fn recorded(path: &Path) -> Result<Record, String> {
    let bytes = regular(path).map_err(|_| super::shape::VARIABLE)?;
    Record::parse(&bytes)
}

pub(crate) fn attribute_within(path: &Path, limit: usize) -> Option<String> {
    let bytes = bounded(path, limit)?;
    Some(String::from_utf8(bytes).ok()?.trim().to_owned())
}

pub(crate) fn placed(dir: &Path) -> bool {
    let standing = (dir.ancestors()).find(|level| fs::symlink_metadata(level).is_ok());
    let resolved = standing.and_then(|level| fs::canonicalize(level).ok());
    outside_run(dir) && resolved.is_some_and(|level| outside_run(&level))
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
    pub(crate) bound: Option<Recorded>,
    pub(crate) resolved: Option<Resolved>,
    pub(crate) boot: String,
}

pub(crate) fn mark(state: &Path, boot: &str) -> io::Result<()> {
    state::publish(state, UNSTOPPED, boot.as_bytes())
}

fn well_formed(boot: &[u8]) -> bool {
    let hex = |byte: &u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte);
    let placed = |(at, byte): (usize, &u8)| match at {
        8 | 13 | 18 | 23 => *byte == b'-',
        _ => hex(byte),
    };
    boot.len() == 36 && boot.iter().enumerate().all(placed)
}

fn stale_mark(state: &Path, boot: &str) -> Result<bool, String> {
    let failed = |error: io::Error| format!("{UNSTOPPED}: {error}");
    match state::read_bounded(state, UNSTOPPED, BOOT_BYTES).map_err(failed)? {
        None => Ok(false),
        Some(held) if held == boot.as_bytes() => Err(
            "a driver's stop was unproven in this boot: reboot the host before the next bind"
                .to_owned(),
        ),
        Some(held) if !well_formed(&held) => Err(format!(
            "{UNSTOPPED} holds no boot's id: reboot the host before the next bind and remove the file"
        )),
        Some(_) if !well_formed(boot.as_bytes()) => Err(format!(
            "{UNSTOPPED} stands and the host's boot id is malformed: reboot the host before the next bind"
        )),
        Some(_) => Ok(true),
    }
}

/// `marked` preserves the stop mark. When a mark exists, `marked` returns an error if the stored ID matches `boot` or either ID is malformed.
pub(crate) fn marked(state: &Path, boot: &str) -> Result<(), String> {
    stale_mark(state, boot).map(drop)
}

pub(crate) trait Reads {
    fn host(&self) -> &Host;

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String>;

    fn resolved(&self, serial: &str) -> Result<Resolved, String>;
}

pub(crate) trait Steps: Reads {
    fn attached(&self, kind: &str) -> Result<(), String>;

    fn state_dir(&self) -> &Path;

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound>;

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured>;

    fn release(&self, serial: &str, whole: Option<&Recorded>) -> Result<Recorded, String>;
}

pub(crate) type Kind<'k> = &'k dyn Fn(Binder) -> Result<Box<dyn Steps>, String>;

pub(crate) fn ebs(binder: Binder) -> Result<Box<dyn Steps>, String> {
    Ok(Box::new(binder))
}

impl Reads for Host {
    fn host(&self) -> &Host {
        self
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Host::resolved(self, serial)
    }
}

impl Reads for Binder {
    fn host(&self) -> &Host {
        Binder::host(self)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        binding::held(lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Binder::host(self).resolved(serial)
    }
}

impl Steps for Binder {
    fn attached(&self, kind: &str) -> Result<(), String> {
        binding::attached(kind)
    }

    fn state_dir(&self) -> &Path {
        Binder::state_dir(self)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Binder::bind(self, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        bound(state, binding, boot, cpus)
    }

    fn release(&self, serial: &str, whole: Option<&Recorded>) -> Result<Recorded, String> {
        Binder::release(self, serial, whole)
    }
}

pub(crate) fn device(inputs: &Base, kind: &dyn Reads, lock: &OwnerLock) -> Result<Device, String> {
    let host = kind.host();
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
    marked(lock.0.state_dir(), &boot)?;
    let held = kind.held(lock, (&instance, &boot))?;
    let named = host.sys().join("block").join(&namespace);
    if let Some((nvme, true)) = &held {
        if let Err(error) = shown_directory(host.sys(), &host.sys().join("block")) {
            return Err(format!("the block listing: {:?}", error.kind()));
        }
        match fs::symlink_metadata(&named) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "{namespace} is a live node beside the bound volume"
                ));
            }
            Err(error) => return Err(format!("{namespace}: {:?}", error.kind())),
        }
        if !host.on_vfio(nvme.bdf()) {
            return Err(format!(
                "the recorded controller {} is off vfio-pci beside the bound volume",
                nvme.bdf()
            ));
        }
        return Ok(Device {
            serial: nvme.serial().to_owned(),
            namespace,
            size: nvme.capacity(),
            step: Binding::Reuse,
            bound: Some(nvme.clone()),
            resolved: None,
            boot,
        });
    }
    let serial = shown_attribute(host.sys(), &named.join("device/serial"));
    let serial = serial.ok_or("the serial is unreadable")?;
    let controller =
        (kind.resolved(&serial)).map_err(|error| format!("the controller: {error}"))?;
    if controller.namespace() != namespace {
        return Err(format!("the serial resolves to {}", controller.namespace()));
    }
    let step = match &held {
        None => Binding::Bind,
        Some((nvme, _)) => stale_step(host.on_kernel(controller.bdf()), nvme.serial() == serial),
    };
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity(),
        step,
        bound: held.map(|(nvme, _)| nvme),
        resolved: Some(controller),
        boot,
    })
}

pub(crate) fn fits(bytes: u64, size: u64) -> bool {
    bytes
        .checked_add(BLOCK as u64)
        .is_some_and(|end| end <= size)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unclaimed {
    Refused(String),
    Left(String),
}

impl Unclaimed {
    pub(crate) fn why(&self) -> &str {
        match self {
            Unclaimed::Refused(why) | Unclaimed::Left(why) => why,
        }
    }
}

pub(crate) fn claim_kind(
    linked: io::Result<()>,
    mut sync: impl FnMut() -> io::Result<()>,
    unlink: impl FnOnce() -> io::Result<()>,
) -> Result<bool, Unclaimed> {
    let name = super::record::IDENTITY;
    match linked {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(Unclaimed::Refused(error.to_string())),
    }
    let Err(unsynced) = sync() else {
        return Ok(true);
    };
    let removed = match unlink() {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => sync(),
    };
    Err(match removed {
        Ok(()) => Unclaimed::Refused(format!(
            "{name} was linked, unsynced and removed again: {unsynced}"
        )),
        Err(left) if state::replaced(&left) => Unclaimed::Refused(format!(
            "{name} was linked and unsynced, and another entry stands at its name: {unsynced}; {left}"
        )),
        Err(left) => Unclaimed::Left(format!(
            "{name} was linked and unsynced, and its removal is unproven: {unsynced}; {left}"
        )),
    })
}

pub(crate) fn claimed(state: &Path, line: &str) -> Result<bool, Unclaimed> {
    claimed_by(state, line, super::ledger::linked, state::sync_directory)
}

/// A claim stands where the directory sync succeeded and the identity's name then holds the written file.
pub(crate) fn claimed_by(
    state: &Path,
    line: &str,
    link: impl FnOnce(&File, &Path) -> io::Result<()>,
    mut sync: impl FnMut(&Path) -> io::Result<()>,
) -> Result<bool, Unclaimed> {
    let mut file = OpenOptions::new()
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(state)
        .map_err(|error| Unclaimed::Refused(error.to_string()))?;
    let named = state.join(super::record::IDENTITY);
    let linked = file
        .write_all(line.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| link(&file, &named));
    let installed = || state::installed(&named, &file);
    let unread = |error: io::Error| {
        let absent = error.kind() == io::ErrorKind::NotFound;
        match state::replaced(&error) || absent {
            true => Unclaimed::Refused(error.to_string()),
            false => Unclaimed::Left(format!(
                "{} was linked, and the entry at its name is unread: {error}",
                super::record::IDENTITY
            )),
        }
    };
    if linked.is_ok() {
        installed().map_err(unread)?;
    }
    let claimed = claim_kind(
        linked,
        || sync(state),
        || installed().and_then(|()| fs::remove_file(&named)),
    )?;
    match claimed {
        true => installed().map(|()| true).map_err(unread),
        false => Ok(false),
    }
}

pub(crate) fn admitted(state: &Path, line: &str, step: Binding) -> Result<(), Unclaimed> {
    admitted_by(state, line, step, || claimed(state, line))
}

pub(crate) fn admitted_by(
    state: &Path,
    line: &str,
    step: Binding,
    claim: impl FnOnce() -> Result<bool, Unclaimed>,
) -> Result<(), Unclaimed> {
    let stated = |why: String| Unclaimed::Refused(format!("KESTRIKE_CELL_STATE: {why}"));
    let failed = |error: io::Error| stated(error.to_string());
    let synced = || state::sync_directory(state).map_err(failed);
    let held = || state::read_bounded(state, super::record::IDENTITY, line.len()).map_err(failed);
    let other = || {
        let why = "the state directory is of another run, cycle, size or device";
        Err(Unclaimed::Refused(why.to_owned()))
    };
    match held()? {
        Some(held) if held == line.as_bytes() => synced(),
        Some(_) => other(),
        None if step == Binding::Reuse => {
            let why = "the state directory holds a bound volume and no identity record";
            Err(Unclaimed::Refused(why.to_owned()))
        }
        None => match claim() {
            Ok(true) => Ok(()),
            Ok(false) => match held()? {
                Some(held) if held == line.as_bytes() => synced(),
                _ => other(),
            },
            Err(Unclaimed::Refused(why)) => Err(stated(why)),
            Err(left) => Err(left),
        },
    }
}

pub(crate) fn retired(state: &Path, boot: &str) -> Result<(), String> {
    let names = [super::record::RECORD, super::record::SAMPLES];
    let stale = stale_mark(state, boot)?.then_some(UNSTOPPED);
    for name in stale.iter().chain(&names) {
        match fs::symlink_metadata(state.join(name)) {
            Ok(meta) if meta.is_file() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(format!("{name}: no regular file")),
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
        }
    }
    stale.iter().chain(&names).try_for_each(|stale| {
        let removed = state::remove(state, stale).map(drop);
        removed.map_err(|error| format!("{stale}: {:?}", error.kind()))
    })
}

pub(crate) fn settled(state: &Path, owner: u32) -> Result<(), String> {
    if !placed(state) {
        return Err("KESTRIKE_CELL_STATE: a directory outside /run".to_owned());
    }
    binding::prepare_state_dir(state, owner)
        .and_then(|()| persisted(state))
        .map_err(|error| format!("KESTRIKE_CELL_STATE: {error}"))
}

pub(crate) struct Admitted {
    pub(crate) device: Device,
    pub(crate) lock: OwnerLock,
    pub(crate) left: Option<String>,
}

pub(crate) fn admit(
    inputs: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<Admitted, String> {
    admit_by(inputs, owner, probe, claimed)
}

pub(crate) fn admit_by(
    inputs: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
    claim: impl FnOnce(&Path, &str) -> Result<bool, Unclaimed>,
) -> Result<Admitted, String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    state_rule(&inputs.state, owner).map_err(stated)?;
    let lock = OwnerLock::acquire(&inputs.state)
        .map_err(|error| stated(format!("the owner lock: {:?}", error.kind())))?;
    let state = held_dir(&lock, &inputs.state).map_err(|cut| stated(cut.what))?;
    let device = probe(&lock).map_err(|error| format!("KESTRIKE_CELL_DEVICE: {error}"))?;
    if !fits(inputs.bytes, device.size) {
        return Err("KESTRIKE_CELL_BYTES".to_owned());
    }
    let line = identity(inputs, &device.serial, &device.namespace);
    let claim = || claim(&state, &line);
    let left = match admitted_by(&state, &line, device.step, claim) {
        Ok(()) => None,
        Err(Unclaimed::Left(why)) => Some(why),
        Err(Unclaimed::Refused(why)) => return Err(why),
    };
    Ok(Admitted { device, lock, left })
}

pub(crate) const IDENTITY_UNSYNCED: &str = "identity-unsynced";

pub(crate) fn begun(
    state: &Path,
    device: &Device,
    left: Option<String>,
) -> Result<(), (String, Standing)> {
    let standing = standing_of(device.step);
    let retired = retired(state, &device.boot);
    match (left, retired) {
        (None, retired) => retired.map_err(|why| (why, standing)),
        (Some(left), Ok(())) => Err((format!("{IDENTITY_UNSYNCED}: {left}"), standing)),
        (Some(left), Err(why)) => Err((format!("{IDENTITY_UNSYNCED}: {left}; {why}"), standing)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    None,
    Stale,
    Published,
    Unread,
    Unrestored,
    /// `Misbound` preserves the bind record for release when `as_admitted` cannot verify it against the admitted device.
    Misbound(Box<Recorded>),
}

fn stood_under(lock: &OwnerLock, kind: &dyn Reads) -> Standing {
    let pair = kind.host().instance_and_boot();
    let held = pair.map(|(instance, boot)| kind.held(lock, (&instance, &boot)));
    match held {
        Some(Ok(None)) => Standing::None,
        Some(Ok(Some((_, true)))) => Standing::Published,
        Some(Ok(Some((_, false)))) => Standing::Stale,
        Some(Err(_)) | None => Standing::Unread,
    }
}

pub(crate) fn stood(binder: &dyn Steps) -> Standing {
    match OwnerLock::acquire(binder.state_dir()) {
        Ok(lock) => stood_under(&lock, binder),
        Err(_) => Standing::Unread,
    }
}

pub(crate) fn handed_back<T>(
    standing: Standing,
    release: impl FnOnce(Option<&Recorded>) -> Result<T, String>,
) -> Result<T, String> {
    match standing {
        Standing::None => Err("no bind stood".to_owned()),
        Standing::Stale => Err("a mappings file of another boot stands".to_owned()),
        Standing::Published => Err("a mappings file of this boot stands".to_owned()),
        Standing::Unread => Err("the mappings file is unread behind the refused bind".to_owned()),
        Standing::Unrestored => release(None),
        Standing::Misbound(wrote) => release(Some(&*wrote)),
    }
}

pub(crate) fn approved(
    manifest: &Result<Manifest, String>,
    step: Binding,
) -> Result<&Manifest, (String, Standing)> {
    let unread = |error: &String| (format!("wc-manifest: {error}"), standing_of(step));
    manifest.as_ref().map_err(unread)
}

pub(crate) fn bind(
    device: &Device,
    manifest: &Manifest,
    binder: &dyn Steps,
    lock: OwnerLock,
    (clock, limit_us): (&mut dyn FnMut() -> Option<u64>, u64),
    inputs: &Base,
) -> Result<Recorded, (String, Standing)> {
    let standing = standing_of(device.step);
    let again = self::device(inputs, binder, &lock);
    let again = again.map_err(|why| (why, standing.clone()))?;
    if again != *device {
        let why = "the device changed behind its admission".to_owned();
        return Err((why, standing));
    }
    match device.step {
        Binding::Reuse => {
            binding::reusable(&lock, binder.host(), manifest)
                .map_err(|why| (format!("wc-manifest: {why}"), standing))?;
            let held = device.bound.clone();
            return held.ok_or_else(|| ("the reused binding".to_owned(), Standing::Stale));
        }
        Binding::Refuse => {
            let why = "the mappings file is of another boot, and it names another volume or the controller is off its kernel driver";
            return Err((why.to_owned(), Standing::Stale));
        }
        Binding::RemoveThenBind | Binding::Bind => {}
    }
    cleared(device.step, &lock).map_err(|why| (why, stood_under(&lock, binder)))?;
    drop(lock);
    if !inside(clock(), limit_us) {
        return Err((
            "the limit passed ahead of the bind".to_owned(),
            Standing::None,
        ));
    }
    let bound = binder.bind(&device.serial, manifest, no_iommu_allowed());
    let bound = bound.map_err(|unbound| refused_bind(unbound, || stood(binder)))?;
    let unrecorded = || ("bind: no volume recorded".to_owned(), Standing::Unrestored);
    as_admitted(device, bound.ok_or_else(unrecorded)?)
}

pub(crate) fn refused_bind(
    unbound: Unbound,
    stood: impl FnOnce() -> Standing,
) -> (String, Standing) {
    let standing = match unbound.unrestored {
        true => Standing::Unrestored,
        false => stood(),
    };
    let step = match unbound.manifest {
        true => "wc-manifest",
        false => "bind",
    };
    (format!("{step}: {}", unbound.why), standing)
}

pub(crate) fn as_admitted(
    device: &Device,
    bound: Recorded,
) -> Result<Recorded, (String, Standing)> {
    let same = |admitted: &Resolved| bound.serial() == device.serial && admitted.sits_at(&bound);
    match device.resolved.as_ref().is_some_and(same) {
        true => Ok(bound),
        false => {
            let why = "bind: the bound volume is not the admitted controller and namespace";
            Err((why.to_owned(), Standing::Misbound(Box::new(bound))))
        }
    }
}

pub(crate) fn timely(
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    device: &Device,
    lock: OwnerLock,
) -> Result<OwnerLock, (String, Standing)> {
    if inside(clock(), limit_us) {
        return Ok(lock);
    }
    drop(lock);
    let why = "the limit passed ahead of the bind".to_owned();
    Err((why, standing_of(device.step)))
}

pub(crate) fn held_to<'r>(
    step: Binding,
    bound: Option<&'r Recorded>,
    wrote: Option<&'r Recorded>,
) -> Option<&'r Recorded> {
    match (wrote, step) {
        (Some(wrote), _) => Some(wrote),
        (None, Binding::Reuse) => bound,
        (None, Binding::Bind | Binding::RemoveThenBind | Binding::Refuse) => None,
    }
}

pub(crate) fn handed_serial<'s>(probed: &'s str, wrote: Option<&'s Recorded>) -> &'s str {
    wrote.map_or(probed, Recorded::serial)
}

pub(crate) const UNHELD: &str =
    "measure holds no record of its bind: it handed nothing back, and the binding stands for stop";

/// `unwound` hands the volume back behind a refused bind, by the record the bind wrote or, for a reuse, the record the admission read. With neither it calls no release and returns [`UNHELD`], since a release by the serial alone admits whichever mappings record stands for that serial.
pub(crate) fn unwound(
    standing: Standing,
    device: &Device,
    binder: &dyn Steps,
    deadline: impl FnOnce() -> u64,
) -> Released {
    handed_back(standing, |wrote| {
        let whole = held_to(device.step, device.bound.as_ref(), wrote).ok_or(UNHELD)?;
        let serial = handed_serial(&device.serial, wrote);
        release(serial, Some(whole), binder, deadline)
    })
}

fn standing_of(step: Binding) -> Standing {
    match step {
        Binding::Reuse => Standing::Unrestored,
        Binding::Bind => Standing::None,
        Binding::RemoveThenBind | Binding::Refuse => Standing::Stale,
    }
}

pub(crate) fn custody_begun(state: &Path, boot: &str, early: bool) -> Result<(), Untenured> {
    marked(state, boot).map_err(Untenured::marked)?;
    match early {
        true => mark(state, boot).map_err(|error| {
            let unwritten = format!("{UNSTOPPED}: {:?}", error.kind());
            let cleaned = match state::replaced(&error) {
                true => Ok(()),
                false => state::remove_written(state, UNSTOPPED, boot.as_bytes()),
            };
            Untenured::refused(match cleaned {
                Ok(()) => unwritten,
                Err(kept) => format!("{unwritten}; {UNSTOPPED} stays: {:?}", kept.kind()),
            })
        }),
        false => Ok(()),
    }
}

pub(crate) fn custody_ended<T>(
    state: &Path,
    boot: &str,
    early: bool,
    ended: Result<(T, Stopped), Untenured>,
) -> Result<(T, Stopped), Untenured> {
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
        (Ok((ran, Stopped::Unfinished(what))), Err(error)) => {
            Ok((ran, Stopped::Unfinished(format!("{what}; {error}"))))
        }
        (Ok((ran, Stopped::Clean)), Err(error)) => Ok((ran, Stopped::Unfinished(error))),
        (Err(refused), Err(error)) => Err(refused.left(error)),
    }
}

pub(crate) const MARK_PAUSE: Duration = Duration::from_secs(1);

pub(crate) fn mark_written(
    state: &Path,
    mut boot: impl FnMut() -> Option<String>,
    mut pause: impl FnMut(),
) {
    let mut printed = false;
    loop {
        let written = match boot() {
            Some(boot) => mark(state, &boot).map_err(|error| format!("{:?}", error.kind())),
            None => Err("the host's boot id is unreadable".to_owned()),
        };
        let Err(failed) = written else {
            return;
        };
        if !std::mem::replace(&mut printed, true) {
            let mut err = std::io::stderr().lock();
            let held = "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
            let _ = writeln!(err, "{UNSTOPPED}: {failed}: {held}").and_then(|()| err.flush());
        }
        pause();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stopped {
    Clean,
    /// A teardown step failed behind a proven driver stop, which permits release.
    Unfinished(String),
    /// An unproven driver stop blocks release.
    Unproven(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Untenured {
    why: String,
    marked: bool,
    teardown: Option<String>,
}

impl Untenured {
    pub(crate) fn marked(why: String) -> Self {
        Self {
            why,
            marked: true,
            teardown: None,
        }
    }

    pub(crate) fn refused(why: String) -> Self {
        Self {
            why,
            marked: false,
            teardown: None,
        }
    }

    pub(crate) fn why(&self) -> &str {
        &self.why
    }

    pub(crate) fn is_marked(&self) -> bool {
        self.marked
    }

    pub(crate) fn behind(self, ended: Result<(), String>) -> Self {
        Self {
            teardown: ended.err(),
            ..self
        }
    }

    fn left(self, what: String) -> Self {
        let teardown = match &self.teardown {
            Some(earlier) => format!("{earlier}; {what}"),
            None => what,
        };
        Self {
            teardown: Some(teardown),
            ..self
        }
    }
}

/// `Late` means the time limit expired before the next draw, and `Refused` means a draw returned `Err`. Under either variant, earlier draws may have observed sessions at or below `last`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Advance {
    Passed,
    Behind,
    Late,
    Refused,
}

impl Advance {
    pub(crate) fn unfinished(self) -> Option<&'static str> {
        match self {
            Self::Passed => None,
            Self::Behind => Some("the soak store stayed behind the run's sessions"),
            Self::Late => Some("the limit passed ahead of the store's advance"),
            Self::Refused => Some(
                "a draw of the soak store was refused, and the store's place behind it is unread",
            ),
        }
    }
}

/// `advanced` returns `Late` if `timely()` is false before a draw. A session above `last` ends the loop with `Passed`; `Err` ends it with `Refused`. If all `tries` draws yield sessions at or below `last`, `advanced` returns `Behind`.
pub(crate) fn advanced<R>(
    mut draw: impl FnMut() -> Result<u64, R>,
    mut timely: impl FnMut() -> bool,
    last: u64,
    tries: usize,
) -> Advance {
    for _ in 0..tries {
        if !timely() {
            return Advance::Late;
        }
        match draw() {
            Ok(session) if session > last => return Advance::Passed,
            Ok(_) => {}
            Err(_) => return Advance::Refused,
        }
    }
    Advance::Behind
}

pub(crate) struct Tenures<'t> {
    pub(crate) state: &'t Path,
    pub(crate) binding: &'t Recorded,
    pub(crate) shape: &'t Shape,
    pub(crate) scope: (&'t str, u64),
    pub(crate) limit_us: u64,
    pub(crate) boot: &'t str,
    pub(crate) binder: &'t dyn Steps,
}

pub(crate) fn tenures<T>(
    of: &Tenures<'_>,
    io: &mut Option<serde_json::Value>,
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Bound<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> Result<(T, Stopped), Untenured> {
    if !inside(clock_us(), of.limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    let (lock, env) = of
        .binder
        .bound(of.state, of.binding, of.boot, of.shape.cpus)?;
    let held = match held_dir(&lock, of.state) {
        Ok(held) => held,
        Err(cut) => return Err(Untenured::refused(cut.what).behind(unbound(env))),
    };
    // The stop mark, the store's recovery and the tenure's close act on the directory the tenure's lock holds.
    let of = &Tenures {
        state: &held,
        ..*of
    };
    let early = no_iommu_allowed();
    if let Err(why) = custody_begun(of.state, of.boot, early) {
        return Err(why.behind(unbound(env)));
    }
    let driven = driven(of, io, (lock, env), custody, run, last);
    closed(of.state, of.boot, early, driven)
}

pub(crate) fn closed<T>(
    state: &Path,
    boot: &str,
    early: bool,
    (held, ended): (Option<OwnerLock>, Result<(T, Stopped), Untenured>),
) -> Result<(T, Stopped), Untenured> {
    let ended = custody_ended(state, boot, early, ended);
    drop(held);
    ended
}

/// `driven` runs `run` over the bench of the bound volume. It draws no session ahead of the bench: a store that an earlier process left aside is put back first, the bench draws behind each zeroing, and behind the run the store is advanced past the last session an open took. It returns the tenure's owner lock, or moves it into `custody` where a driver's stop is unproven.
fn driven<T>(
    of: &Tenures<'_>,
    io: &mut Option<serde_json::Value>,
    (mut lock, env): (OwnerLock, Environment),
    custody: &mut Option<OwnerLock>,
    run: impl FnOnce(&mut Bound<'_, '_>) -> T,
    last: impl FnOnce(&T) -> Option<u64>,
) -> (Option<OwnerLock>, Result<(T, Stopped), Untenured>) {
    let unset = |why: String, env| Err(Untenured::refused(why).behind(unbound(env)));
    if let Err(cut) = recover_store(lock.0.state_dir()) {
        return (Some(lock), unset(cut.what, env));
    }
    let arena = match arena(of.shape, TestPlatform::linux()) {
        Ok(arena) => arena,
        Err(refused) => return (Some(lock), unset(refused.code, env)),
    };
    let guard = AbortOnUnwind;
    let mut bench = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: of.binding.serial().to_owned(),
        run: of.scope.0.to_owned(),
        cycle: of.scope.1,
        bytes: of.shape.bytes,
        depth: of.shape.values().table_depth,
        unstopped: false,
        io: None,
        started: Vec::new(),
    };
    let ran = run(&mut bench);
    reported(&mut bench.started);
    *io = bench.io.take();
    let idle = !bench.unstopped;
    drop(bench);
    drop(guard);
    if !idle {
        // A driver whose stop is unproven may still reach the arena, so the environment stays unfinished and the arena mapped until the process ends.
        std::mem::forget((env, arena));
        *custody = Some(lock);
        let unproven = "a driver's stop is unproven".to_owned();
        return (None, Ok((ran, Stopped::Unproven(unproven))));
    }
    let last = last(&ran);
    let advance = last.map_or(Advance::Passed, |last| {
        let tries = usize::try_from(last).map_or(usize::MAX, |last| last.saturating_add(2));
        let timely = || inside(clock_us(), of.limit_us);
        advanced(|| drawn(&mut lock), timely, last, tries)
    });
    let stopped = stopped(finish(env, arena), advance);
    (Some(lock), Ok((ran, stopped)))
}

pub(crate) fn stopped(finished: Result<(), String>, advance: Advance) -> Stopped {
    match (finished, advance.unfinished()) {
        (Ok(()), None) => Stopped::Clean,
        (Ok(()), Some(behind)) => Stopped::Unfinished(behind.to_owned()),
        (Err(unfinished), None) => Stopped::Unfinished(unfinished),
        (Err(unfinished), Some(behind)) => Stopped::Unfinished(format!("{unfinished}; {behind}")),
    }
}

pub(crate) fn staged<T>(
    tape: Result<Tape, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    tenures: impl FnOnce(&Tape) -> Result<T, Untenured>,
) -> Result<T, Untenured> {
    let tape = tape.map_err(Untenured::refused)?;
    if !inside(clock(), limit_us) {
        let late = "the limit passed ahead of the first tenure".to_owned();
        return Err(Untenured::refused(late));
    }
    tenures(&tape)
}

pub(crate) struct Concluded {
    pub(crate) ran: Result<Ran, String>,
    pub(crate) released: Released,
    pub(crate) teardown: Option<String>,
    pub(crate) unstopped: bool,
    pub(crate) unproven: bool,
}

pub(crate) fn concluded(
    ran: Result<(Ran, Stopped), Untenured>,
    release: impl FnOnce() -> Released,
) -> Concluded {
    let unproven = matches!(&ran, Ok((_, Stopped::Unproven(_))));
    let (ran, teardown, unstopped) = match ran {
        Ok((ran, Stopped::Clean)) => (Ok(ran), None, false),
        Ok((ran, Stopped::Unfinished(what))) => (Ok(ran), Some(what), false),
        Ok((ran, Stopped::Unproven(what))) => (Ok(ran), Some(what), true),
        Err(refused) => (Err(refused.why), refused.teardown, refused.marked),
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
        unproven,
    }
}

pub(crate) fn awaited<T>(
    mut probe: impl FnMut() -> Option<T>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
    pause: impl Fn(),
) -> Option<T> {
    loop {
        if !inside(clock(), limit_us) {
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

pub(crate) fn same_node(sys: &Path, rdev: u64, serial: &str, expected: &Recorded) -> bool {
    let entry = node_entry(sys, rdev);
    let read = |name: &str| shown_attribute(sys, &entry.join(name));
    let sectors = read("size").and_then(|sectors| sectors.parse::<u64>().ok());
    shown_attribute(sys, &node_serial(sys, rdev)).as_deref() == Some(serial)
        && read("nsid") == Some(expected.nsid().to_string())
        && sectors.and_then(|sectors| sectors.checked_mul(512)) == Some(expected.capacity())
        && node_function(sys, rdev).as_deref() == Some(expected.bdf())
}

/// `node_function` returns the controller's PCI address when the PCI function's `uevent` for `rdev` contains exactly
/// one `PCI_SLOT_NAME=` line.
pub(crate) fn node_function(sys: &Path, rdev: u64) -> Option<String> {
    let uevent = shown_attribute(sys, &node_entry(sys, rdev).join("device/device/uevent"))?;
    let mut stated = (uevent.lines()).filter_map(|line| line.strip_prefix("PCI_SLOT_NAME="));
    let function = stated.next()?;
    stated.next().is_none().then(|| function.to_owned())
}

pub(crate) fn returned(host: &dyn Reads, serial: &str, whole: &Recorded) -> Option<Resolved> {
    if serial != whole.serial() {
        return None;
    }
    let controller = host.resolved(serial).ok()?;
    controller.sits_at(whole).then_some(controller)
}

/// `kernel_read` reads only after verifying that the opened block node matches `whole`.
pub(crate) fn kernel_read(host: &dyn Reads, serial: &str, whole: &Recorded) -> Option<String> {
    let controller = returned(host, serial, whole)?;
    node_read(host, controller.namespace(), |rdev| {
        same_node(host.host().sys(), rdev, serial, whole)
    })
}

/// `unrecorded_read` reads only after verifying that the opened block node shows `serial`.
pub(crate) fn unrecorded_read(host: &dyn Reads, serial: &str) -> Option<String> {
    let controller = host.resolved(serial).ok()?;
    node_read(host, controller.namespace(), |rdev| {
        let sys = host.host().sys();
        shown_attribute(sys, &node_serial(sys, rdev)).as_deref() == Some(serial)
    })
}

fn node_read(kind: &dyn Reads, namespace: &str, same: impl FnOnce(u64) -> bool) -> Option<String> {
    let host = kind.host();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(host.dev().join(namespace))
        .ok()?;
    let meta = file.metadata().ok()?;
    let number = format!("{}:{}", libc::major(meta.rdev()), libc::minor(meta.rdev()));
    let named = (host.sys().join("block")).join(namespace);
    if !meta.file_type().is_block_device()
        || shown_attribute(host.sys(), &named.join("dev")) != Some(number)
        || !same(meta.rdev())
    {
        return None;
    }
    let mut buffer = vec![0u8; 2 * BLOCK];
    let at = buffer.as_ptr().align_offset(BLOCK);
    let block = buffer.get_mut(at..at.saturating_add(BLOCK))?;
    Some(read_label(file.read_at(block, 0)))
}

pub(crate) fn released_then<T>(
    release: impl FnOnce() -> Result<T, String>,
    deadline: impl FnOnce() -> u64,
    mut read: impl FnMut(&T) -> Option<String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    pause: impl Fn(),
) -> Released {
    let admitted = release()?;
    let limit_us = deadline();
    let read = awaited(|| read(&admitted), clock, limit_us, pause);
    read.ok_or_else(|| "the volume's block node did not return inside the limit".to_owned())
}

pub(crate) fn release(
    serial: &str,
    whole: Option<&Recorded>,
    binder: &dyn Steps,
    deadline: impl FnOnce() -> u64,
) -> Released {
    let mut now = clock_us;
    released_then(
        || binder.release(serial, whole),
        deadline,
        |admitted| kernel_read(binder, serial, admitted),
        &mut now,
        || std::thread::sleep(NODE_POLL),
    )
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

/// `sealed` requires the caller to hold the state directory's owner lock for publication. When `locked` is false, the record reads exit 1 with `unsynced`.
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
    let printed = (ended.measures.iter())
        .try_for_each(|measure| {
            let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
            tagged(out, tag, text)
        })
        .and_then(|()| tagged(out, "RECORD", &ended.record.to_string()));
    match printed {
        Ok(()) => ended.exit,
        Err(error) => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "measure: standard output: {:?}", error.kind());
            1
        }
    }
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

/// `shed` frees the sample text when `ran.samples.whole()` returns true, preserving `cut` and `opens`.
pub(crate) fn shed(mut ran: Ran) -> Ran {
    if ran.samples.whole() {
        ran.samples = Samples::bounded(0);
    }
    ran
}

pub(crate) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    if !kept {
        let why = "the samples file was not published".to_owned();
        return Err(Unjudged { why, late: false });
    }
    let judged = judge();
    let late = !inside(clock(), limit_us);
    match judged {
        Ok(lines) if !late => Ok(lines),
        Ok(_) => Err(Unjudged {
            why: JUDGE_LATE.to_owned(),
            late,
        }),
        Err(why) => Err(Unjudged { why, late }),
    }
}

/// For each level of `path` with a parent, `walked` passes the canonical parent and the level to `visit`, in that order. `walked` tests the path that `probe` returns for that pair for a symlink and reads the link through it. At a symlink, `walked` also visits the target path, resolving relative targets against the canonical parent.
fn walked(
    path: &Path,
    links: usize,
    probe: &dyn Fn(&Path, &Path) -> PathBuf,
    visit: &mut dyn FnMut(&Path, &Path),
) -> io::Result<()> {
    let levels: Vec<&Path> = path.ancestors().collect();
    for level in levels.into_iter().rev() {
        let Some(parent) = level.parent() else {
            continue;
        };
        let parent = match parent.as_os_str().is_empty() {
            true => Path::new("."),
            false => parent,
        };
        let holder = fs::canonicalize(parent)?;
        visit(&holder, level);
        let probed = probe(&holder, level);
        let linked = match fs::symlink_metadata(&probed) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(error) if error.kind() == io::ErrorKind::NotFound && level == path => false,
            Err(error) => return Err(error),
        };
        if linked {
            let fewer = links.checked_sub(1);
            let fewer = fewer.ok_or_else(|| io::Error::from_raw_os_error(libc::ELOOP))?;
            let target = holder.join(fs::read_link(&probed)?);
            walked(&target, fewer, probe, visit)?;
        }
    }
    Ok(())
}

pub(crate) fn persisted(dir: &Path) -> io::Result<()> {
    persisted_by(dir, &mut |holder| File::open(holder)?.sync_all())
}

pub(crate) fn persisted_by(
    dir: &Path,
    sync: &mut dyn FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut found: Vec<PathBuf> = Vec::new();
    let spelled = |_: &Path, level: &Path| level.to_owned();
    walked(dir, 40, &spelled, &mut |holder, _| {
        if !found.iter().any(|known| known == holder) {
            found.push(holder.to_owned());
        }
    })?;
    found.iter().try_for_each(|holder| sync(holder))
}

/// `tools_of` opens the tools binary once and pins its sealed image; `inputs.tools` keeps the operator's path. The outer `Err` reads `KESTRIKE_CELL_TOOLS`, where the path holds no executable ELF file. The inner `Err` names the refused step of the image.
fn tools_of(inputs: &Inputs) -> Result<Result<Tools, String>, String> {
    match Tools::pinned(&inputs.tools) {
        Ok(tools) => Ok(Ok(tools)),
        Err(Unpinned::File) => Err("KESTRIKE_CELL_TOOLS".to_owned()),
        Err(Unpinned::Image(refused)) => Ok(Err(refused)),
    }
}

/// `pinned` returns the pinned tools of `inputs`, or either refusal of [`tools_of`] as its text.
pub(crate) fn pinned(inputs: &Inputs) -> Result<Tools, String> {
    tools_of(inputs).and_then(|image| image)
}

/// `runnable` returns the pinned tools of a run, or the image's refusal with the standing that `step` leaves where no bind was tried.
pub(crate) fn runnable(
    tools: &Result<Tools, String>,
    step: Binding,
) -> Result<&Tools, (String, Standing)> {
    (tools.as_ref()).map_err(|refused| (refused.clone(), standing_of(step)))
}

pub(crate) struct Checked {
    pub(crate) inputs: Inputs,
    pub(crate) workload: Workload,
    pub(crate) plan: Plan,
    pub(crate) executable_sha256: String,
    /// `Err` names the step of the sealed image that was refused.
    pub(crate) tools: Result<Tools, String>,
    pub(crate) shape: Option<serde_json::Value>,
    pub(crate) cpus: Cpus,
    pub(crate) step: Option<Step>,
    pub(crate) hugepages: Option<serde_json::Value>,
    bytes: Vec<u8>,
    limit_us: u64,
}

fn deepest(path: &Path) -> &Path {
    let named = |level: &&Path| match (level.parent(), level.file_name()) {
        (Some(parent), Some(name)) => fs::symlink_metadata(parent.join(name)).is_ok(),
        _ => fs::symlink_metadata(level).is_ok(),
    };
    path.ancestors().find(named).unwrap_or(Path::new("/"))
}

/// `located` accepts a missing suffix when the ancestor returned by `deepest` resolves. A dangling symlink at that ancestor causes `located` to return a canonicalization error.
fn located(path: &Path) -> io::Result<PathBuf> {
    let standing = deepest(path);
    let below = path.strip_prefix(standing).unwrap_or(Path::new(""));
    Ok(fs::canonicalize(standing)?.join(below))
}

/// An owned top-level name reserves its entire subtree under `state`, including when the name carries a `.tmp` suffix.
fn owned(state: &Path, entry: &Path) -> bool {
    let own = [
        super::record::RECORD,
        super::record::SAMPLES,
        super::record::IDENTITY,
        MEASURES,
        TAPE,
        UNSTOPPED,
        state::OWNER,
        state::SCOPE,
        "mappings",
        "bind.lock",
        binding::HANDOFF,
    ];
    let below = entry.strip_prefix(state).ok();
    let first = below.and_then(|below| below.components().next());
    (first.and_then(|first| first.as_os_str().to_str())).is_some_and(|name| {
        let name = name.strip_suffix(".tmp").unwrap_or(name);
        own.contains(&name) || name.split('.').next() == Some(crate::soak::STORE_DIR)
    })
}

/// `collides` reports a collision when `owned` accepts an entry visited by `walked`, including entries of symlink targets, or the path `located` returns.
pub(crate) fn collides(state: &Path, path: &Path) -> io::Result<bool> {
    let mut crossed = false;
    let entry = |holder: &Path, level: &Path| match level.file_name() {
        Some(name) => holder.join(name),
        None => level.to_owned(),
    };
    walked(deepest(path), 40, &entry, &mut |holder, level| {
        crossed |= level.file_name().is_some() && owned(state, &entry(holder, level));
    })?;
    Ok(crossed || owned(state, &located(path)?))
}

pub(crate) fn checked(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Checked, String> {
    let inputs = Inputs::read(var)?;
    let upward = |part| part == std::path::Component::ParentDir;
    if inputs.state.components().any(upward) {
        return Err("KESTRIKE_CELL_STATE".to_owned());
    }
    let state = located(&inputs.state).map_err(|_| "KESTRIKE_CELL_STATE")?;
    let given = [
        ("WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("WORKLOAD", Some(&inputs.workload)),
        ("TOOLS", Some(&inputs.tools)),
        ("TOP", Some(&inputs.top)),
        ("TARGETS", inputs.targets.as_ref()),
        ("SHAPE", inputs.shape.as_ref()),
    ];
    for (name, path) in given {
        if path.is_some_and(|path| collides(&state, path).unwrap_or(true)) {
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
    let mut plan = workload.plan(&inputs.run, inputs.bytes, limit_us);
    if inputs.bytes != workload.volume_bytes() {
        return Err("KESTRIKE_CELL_BYTES".to_owned());
    }
    (plan.shape.prefix()).map_err(|error| format!("KESTRIKE_CELL_WORKLOAD: {error}"))?;
    workload.held(&plan.shape)?;
    plan.shape.record = (inputs.shape.as_deref()).map(recorded).transpose()?;
    super::shape::dry_checked(&plan.shape)?;
    let tools = tools_of(&inputs)?;
    if (inputs.targets.as_deref()).is_some_and(|targets| regular(targets).is_err()) {
        return Err("KESTRIKE_CELL_TARGETS".to_owned());
    }
    let executable_sha256 = File::open("/proc/self/exe")
        .and_then(|file| sha256_through(&file))
        .map_err(|error| format!("the test executable: {:?}", error.kind()))?;
    let shape = (plan.shape.record.as_ref()).map(Record::json);
    let step = inputs.step.map(taken).transpose()?;
    let hugepages = hugepaged(inputs.hugepages, &plan.shape, free_pages)?;
    let cpus = cpus()?;
    startable(&cpus)?;
    plan.shape.cpus = Some(cpus);
    Ok(Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        cpus,
        step,
        hugepages,
        bytes,
        limit_us,
    })
}

/// The `ioctl` request that sets a notification pipe's filter, `_IO('W', 0x61)`.
const SET_FILTER: libc::c_ulong = 0x5761;

/// The header of a notification filter that names no type.
#[repr(C)]
struct NoFilter {
    nr_filters: u32,
    reserved: u32,
}

/// `filtered` asks the kernel to set a filter of no type on the pipe of `fd`, which the kernel refuses on every pipe: with `ENODEV` on an ordinary pipe, with `EINVAL` on a notification pipe, and with `ENOTTY` where it is built without notification pipes. The request takes no pipe lock, writes no byte and changes no filter.
pub(crate) fn filtered(fd: i32) -> io::Result<()> {
    let none = NoFilter {
        nr_filters: 0,
        reserved: 0,
    };
    // SAFETY: the request reads one filter header through its pointer, and `none` is such a header that lives across the call.
    match unsafe { libc::ioctl(fd, SET_FILTER, &raw const none) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `ordinary` admits a pipe end by the kernel's `answer` to [`filtered`]: an ordinary pipe's `ENODEV`, or the `ENOTTY` of a kernel without notification pipes. It refuses a notification pipe, which takes no write from a process and so no word of the gate, and every other answer as a pipe whose kind is unread.
pub(crate) fn ordinary(answer: io::Result<()>) -> Result<(), String> {
    let unread = "KESTRIKE_CELL_STEP: a pipe whose kind is unread";
    match answer.map_err(|error| error.raw_os_error()) {
        Err(Some(libc::ENODEV | libc::ENOTTY)) => Ok(()),
        Err(Some(libc::EINVAL)) => Err("KESTRIKE_CELL_STEP: a notification pipe".to_owned()),
        Err(Some(code)) => Err(format!("{unread}: errno {code}")),
        Ok(()) | Err(None) => Err(unread.to_owned()),
    }
}

/// `stepping` is [`stepping_by`] with the kernel's answers.
fn stepping(ends: (i32, i32)) -> Result<(), String> {
    stepping_by(ends, &filtered)
}

/// `stepping_by` checks that `go` is an open read-only pipe end, that `ready` is an open write-only pipe end, that neither is an `O_PATH` descriptor, that the two are ends of different pipes, and that [`ordinary`] admits each by its answer from `kind`.
pub(crate) fn stepping_by(
    (go, ready): (i32, i32),
    kind: &dyn Fn(i32) -> io::Result<()>,
) -> Result<(), String> {
    let piped = |fd: i32, mode: libc::c_int| {
        let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `found` is writable for one `stat` record.
        if unsafe { libc::fstat(fd, found.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: a zero result means the kernel filled the whole record.
        let found = unsafe { found.assume_init() };
        // SAFETY: `F_GETFL` takes only the descriptor and command arguments.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        let end = found.st_mode & libc::S_IFMT == libc::S_IFIFO
            && flags >= 0
            && flags & (libc::O_ACCMODE | libc::O_PATH) == mode;
        end.then_some((found.st_dev, found.st_ino))
    };
    match (piped(go, libc::O_RDONLY), piped(ready, libc::O_WRONLY)) {
        (Some(go), Some(ready)) if go != ready => {}
        (Some(_), Some(_)) => {
            return Err("KESTRIKE_CELL_STEP: go and ready are ends of one pipe".to_owned());
        }
        _ => return Err(SIDE.to_owned()),
    }
    [go, ready]
        .into_iter()
        .try_for_each(|end| ordinary(kind(end)))
}

const SIDE: &str = "KESTRIKE_CELL_STEP: a descriptor that is no open pipe end of its side";

/// `taken` duplicates `go` and `ready` with close-on-exec set, checks the copies with [`stepping`] and moves them into a [`Step`]. It sets close-on-exec on the numbers `go` and `ready` and leaves both open.
fn taken((go, ready): (i32, i32)) -> Result<Step, String> {
    let copied = |fd: i32| {
        // SAFETY: `F_DUPFD_CLOEXEC` takes only the descriptor, command and lowest-number arguments.
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        // SAFETY: a result of 0 or above is a descriptor that the kernel opened for this call, and this value alone owns it.
        (copy >= 0).then(|| unsafe { OwnedFd::from_raw_fd(copy) })
    };
    let (Some(held_go), Some(held_ready)) = (copied(go), copied(ready)) else {
        return Err(SIDE.to_owned());
    };
    stepping((held_go.as_raw_fd(), held_ready.as_raw_fd()))?;
    for fd in [go, ready] {
        // SAFETY: `F_SETFD` takes only the descriptor, command and flag arguments.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err("KESTRIKE_CELL_STEP: close-on-exec".to_owned());
        }
    }
    Step::new(PipeReader::from(held_go), PipeWriter::from(held_ready))
        .map_err(|error| format!("KESTRIKE_CELL_STEP: the gate's start: {:?}", error.kind()))
}

pub(crate) const FREE_PAGES: &str = "/sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages";
const NODE_PAGES: &str = "hugepages/hugepages-2048kB/free_hugepages";
const HUGEPAGE_BYTES: usize = 2 << 20;

/// `entered` opens `name` in `dir` and follows no link at `name`.
fn entered(dir: &File, name: &std::ffi::OsStr, flags: libc::c_int) -> Option<File> {
    let name = std::ffi::CString::new(name.as_encoded_bytes()).ok()?;
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `dir` holds its descriptor open across it.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    // SAFETY: a result of 0 or above is a descriptor that the kernel opened for this call, and this value alone owns it.
    (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
}

/// `counted` reads the count that the file `count` holds beneath `sys`, through descriptors alone. It opens `sys` and then each name of the path in the directory opened before it, following no link, and requires of every descriptor the filesystem type `own` and the mount of `sys`: a link in any parent, a mount over a part of the path, a filesystem of another type and a `count` outside `sys` each read as `None`. The count is a regular file that holds one canonical decimal number and a line feed.
pub(crate) fn counted(sys: &Path, own: libc::c_long, count: &Path) -> Option<u64> {
    let mut names = count.strip_prefix(sys).ok()?.components();
    let std::path::Component::Normal(last) = names.next_back()? else {
        return None;
    };
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let mut dir = (OpenOptions::new().read(true).custom_flags(flags))
        .open(sys)
        .ok()?;
    let (base, _) = mount(&dir)?;
    let held = |file: &File| on(file, own) && mount(file).is_some_and(|(id, _)| id == base);
    if !held(&dir) {
        return None;
    }
    for name in names {
        let std::path::Component::Normal(name) = name else {
            return None;
        };
        dir = entered(&dir, name, libc::O_RDONLY | libc::O_DIRECTORY).filter(held)?;
    }
    let file = entered(&dir, last, libc::O_RDONLY | libc::O_NONBLOCK).filter(held)?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let text = String::from_utf8(within(file, ATTRIBUTE_BYTES)?).ok()?;
    let count = text.strip_suffix('\n')?;
    let canonical = count == "0" || !count.starts_with('0');
    let digits = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    (canonical && digits).then(|| count.parse().ok()).flatten()
}

fn free_pages(count: &Path) -> Option<u64> {
    counted(Path::new("/sys"), libc::SYSFS_MAGIC, count)
}

/// The pages of 2 MiB that the backing of `pools` takes, rounded up.
pub(crate) fn arena_pages(pools: &crate::storage::ValidatedBufferConfig) -> u64 {
    pools.backing_len().div_ceil(HUGEPAGE_BYTES) as u64
}

/// All counts use 2 MiB pages. The arena's rounded-up page count must fit both `share` and the total free pages on the configured pool nodes. The host must have at least `share` free pages. The returned `free` field reports the host-wide count.
pub(crate) fn hugepaged(
    share: Option<u64>,
    shape: &Shape,
    free: impl Fn(&Path) -> Option<u64>,
) -> Result<Option<serde_json::Value>, String> {
    let Some(share) = share else {
        return Ok(None);
    };
    let pools = shape.pools().map_err(|why| format!("hugepages: {why}"))?;
    let arena = arena_pages(&pools);
    if arena > share {
        return Err(format!(
            "hugepages: the arena takes {arena} pages of 2 MiB, above the share of {share}"
        ));
    }
    let unread = "hugepages: the count of free pages of 2 MiB is unread";
    let free_host = free(Path::new(FREE_PAGES)).ok_or(unread)?;
    if free_host < share {
        return Err(format!(
            "hugepages: {free_host} free pages of 2 MiB, fewer than the share of {share}"
        ));
    }
    let (mut bound, mut named) = (0u64, Vec::new());
    for node in pools.nodes().nodes() {
        let count = format!("/sys/devices/system/node/node{node}/{NODE_PAGES}");
        let free = free(Path::new(&count)).ok_or_else(|| {
            format!("hugepages: the count of free pages of 2 MiB on node {node} is unread")
        })?;
        bound = bound.saturating_add(free);
        named.push(node.to_string());
    }
    if bound < arena {
        return Err(format!(
            "hugepages: {bound} free pages of 2 MiB on the arena's nodes ({}), fewer than the {arena} the arena takes",
            named.join(",")
        ));
    }
    let figures = serde_json::json!({"share": share, "arena": arena, "free": free_host});
    Ok(Some(figures))
}

pub(crate) const PATTERN_BYTES: usize = 1 << 26;

pub(crate) const GENERATOR_RESERVE: Duration = Duration::from_secs(2);

/// `share_ppm` returns the floor of `compared_bytes * pattern_us * 1000000 / (PATTERN_BYTES * span_us)`. It returns `None` when `span_us` is 0 or the quotient exceeds `u64::MAX`.
pub(crate) fn share_ppm(compared_bytes: u64, pattern_us: u64, span_us: u64) -> Option<u64> {
    let wide = |value: u64| u128::from(value);
    let cost = wide(compared_bytes) * wide(pattern_us);
    let whole = wide(PATTERN_BYTES as u64) * wide(span_us);
    let share = cost.checked_div(whole)? * 1_000_000 + (cost % whole) * 1_000_000 / whole;
    u64::try_from(share).ok()
}

pub(crate) fn generator(
    samples: &Samples,
    buffer_bytes: u32,
    seed: u64,
    clock: Clock<'_>,
) -> serde_json::Value {
    generated(samples, buffer_bytes, seed, clock, Pattern::matches)
}

pub(crate) fn generated(
    samples: &Samples,
    buffer_bytes: u32,
    seed: u64,
    (clock, limit_us): Clock<'_>,
    mut matches: impl FnMut(&mut Pattern, &[u8]) -> bool,
) -> serde_json::Value {
    let null = serde_json::Value::Null;
    let Some(saturation) = samples.spanned("saturation") else {
        return null;
    };
    let span_us = saturation.end_us.saturating_sub(saturation.begin_us);
    let hit_bytes = saturation.hit_bytes;
    let Some(compared_bytes) = saturation.compared_bytes else {
        return null;
    };
    if span_us == 0 || hit_bytes == u64::MAX {
        return null;
    }
    if until(clock(), limit_us) < GENERATOR_RESERVE {
        return null;
    }
    let piece = usize::try_from(buffer_bytes).unwrap_or(usize::MAX).max(1);
    let Some(bytes) = super::ops::try_content(seed, 0, 1, PATTERN_BYTES) else {
        return null;
    };
    let Some(first) = clock().filter(|&at| at < limit_us) else {
        return null;
    };
    let mut pattern = Pattern::new(seed, 0, 1);
    let mut matched = true;
    let mut covered = 0usize;
    for piece in bytes.chunks(piece) {
        matched &= matches(&mut pattern, piece);
        covered += piece.len();
    }
    let last = clock().filter(|&at| at < limit_us);
    let (Some(last), true, PATTERN_BYTES) = (last, std::hint::black_box(matched), covered) else {
        return null;
    };
    let Some(pattern_us) = last.checked_sub(first).filter(|&elapsed| elapsed > 0) else {
        return null;
    };
    match share_ppm(compared_bytes, pattern_us, span_us) {
        Some(share_ppm) => serde_json::json!({
            "pattern_bytes": PATTERN_BYTES,
            "pattern_us": pattern_us,
            "hit_bytes": hit_bytes,
            "compared_bytes": compared_bytes,
            "span_us": span_us,
            "share_ppm": share_ppm,
        }),
        None => null,
    }
}

pub(crate) fn parted(sealing: Option<OwnerLock>, unstopped: bool) {
    match unstopped {
        true => std::mem::forget(sealing),
        false => drop(sealing),
    }
}

pub(crate) fn command(var: &dyn Fn(&str) -> Option<std::ffi::OsString>, kind: Kind<'_>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        cpus,
        mut step,
        hugepages,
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
    let binder = binding::without_eni(var)
        .and_then(|()| kind(Binder::new(host, inputs.state.clone())))
        .and_then(|binder| binder.attached(&workload.kind).map(|()| binder));
    let binder = match binder {
        Ok(binder) => binder,
        Err(reason) => return usage(&reason),
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let Admitted { device, lock, left } = match admit(&inputs.base(), 0, |lock| {
        device(&inputs.base(), &*binder, lock)
    }) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    // Subsequent state-directory operations use the directory held by the admission lock.
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: (tools.as_ref().ok()).map(|tools| tools.sha256().to_owned()),
        workload_sha256: workload_sha256.clone(),
        wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),
        samples_sha256: None,
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        install_run: warm_cycle::install_run(),
        io: None,
        shape,
        cpus,
        generator: serde_json::Value::Null,
        hugepages,
    };
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(standing, &device, &*binder, || limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match begun(&inputs.state, &device, left)
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &*binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            let tape = taped(
                (&inputs, tools),
                (&workload.kind, &workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                let of = Tenures {
                    state: &inputs.state,
                    binding: &binding,
                    shape: &plan.shape,
                    scope: (&inputs.run, inputs.cycle),
                    limit_us: plan.limit_us,
                    boot: &device.boot,
                    binder: &*binder,
                };
                let generated = &mut provenance.generator;
                let run = |bench: &mut Bound<'_, '_>| {
                    let ran = gated(bench, &inputs.state, &plan, tape, clock_us, step.as_mut());
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = generator(&ran.samples, buffer, seed, clock);
                    ran
                };
                let last = |ran: &Ran| ran.opens.iter().filter_map(|open| open.session).max();
                tenures(&of, &mut provenance.io, &mut custody, run, last)
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &*binder, || limit_us)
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
    let ran = ran.map(shed);
    provenance.load_end = load();
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let kept = provenance.samples_sha256.is_some();
    let mut after = clock_us;
    let judge = || {
        let judge = || {
            let tools = tools.as_ref().map_err(Clone::clone)?;
            let judging = (&inputs, tools);
            let lines = judged(judging, &workload.kind, &samples, (&mut now, limit_us))?;
            tools.unchanged((&mut now, limit_us)).map(|()| lines)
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
    if unproven {
        let boot = || Some(device.boot.clone());
        mark_written(&inputs.state, boot, || std::thread::sleep(MARK_PAUSE));
    }
    parted(sealing, unstopped);
    drop(tools);
    exit
}

/// The measured run on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    std::process::exit(command(&|name| std::env::var_os(name), &ebs));
}

#[test]
#[ignore = "started by the cell's recipe by exact name: passes only when built with KESTRIKE_MEASURE_INSTALL_RUN=shipped"]
pub(crate) fn built_at_the_shipped_tick() {
    let found = warm_cycle::install_run();
    assert!(found == SHIPPED_INSTALL_RUN, "install_run found {found}");
    let (lane, installed, pending, publishing) = warm_cycle::install_tick();
    let whole = lane > 16 && installed == lane && pending == 0 && publishing;
    assert!(
        whole,
        "one install tick of a lane of {lane} entries: {installed} installed and {pending} pending"
    );
}

mod recovery_tests;
