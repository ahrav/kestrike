//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::{BTreeMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::super::super::connect::attach_or_hold;
use super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
#[cfg(test)]
use super::super::super::native::Native;
use super::super::{CONFIG, PATIENCE, Unreachable, address};
use super::binding::{
    DeviceDir, Host, OwnerLock, Recorded, admitted_volume, asked, attach, posture_policy,
    posture_started, private_state_dir, quiet,
};
pub(crate) use super::binding::{asked_of, queue_granted as granted, queue_noted as queued};
use super::cap::Capped;
use super::measure::{Untenured, hugepages_pooled};
use super::owner::{
    AdmittedDevice, CellRig, Cpus, Cut, MARKED, RECORDS_REFUSED, Refused, STATE_REFUSED, Shape,
    condemned_at_draw, condemned_at_named_draw, drawn_behind_held_zero, drawn_behind_zero,
    held_device, state_admitted, store_absent, variant,
};
use super::phases::{Bench, Runner, Stretch};
use super::shape::Planner;
use crate::failover::evidence::Pair;
use crate::native::{
    ArenaRegistration, DmaPolicy, EnvConfig, Environment, RegistrationError, Watchdog,
};
#[cfg(test)]
use crate::storage::ControllerEvent;
use crate::storage::test_platform::TestPlatform;
#[cfg(test)]
use crate::storage::warm_cycle::Captured;
use crate::storage::warm_cycle::{Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, Disk, EngineBudget, PoolKind, QuiesceStatus, ReadEvent, ReservationLimits,
    ServingAuthority, Storage, TickConfig, Volume,
};

const HUGEPAGES: &str = "/dev/hugepages";
const TEARDOWN: Duration = Duration::from_secs(30);
pub(crate) const DEVICE_DIR: &str = "/var/lib/kestrike-cell";
const HOST_ROOT: &str = "/proc/1/root";

#[cfg(test)]
thread_local! {
    static HALTED: std::cell::Cell<Option<ControllerEvent>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn held<N: Native>(disk: &SpdkDisk<'_, N>) {
    HALTED.set(disk.controller_event());
}

/// `halted_event` returns the `controller_event()` value that `Spdk::halt` sampled through [`held`] before its latest quiesce on this thread, and `None` after a later driver start.
#[cfg(test)]
pub(crate) fn halted_event() -> Option<ControllerEvent> {
    HALTED.get()
}

/// `Viewed` reads the device number, the inode number and the mount id of the entry a path names.
pub(crate) type Viewed<'v> = &'v dyn Fn(&Path) -> std::io::Result<(u64, u64, u64)>;

/// `viewed` follows symbolic links and reads the device number, inode number, and mount ID through one `O_PATH` descriptor.
pub(crate) fn viewed(path: &Path) -> std::io::Result<(u64, u64, u64)> {
    viewed_by(path, &identified)
}

/// `Identified` reads the device number, the inode number and the mount id of an open descriptor.
pub(crate) type Identified<'i> = &'i dyn Fn(&std::fs::File) -> std::io::Result<(u64, u64, u64)>;

pub(crate) fn viewed_by(path: &Path, read: Identified<'_>) -> std::io::Result<(u64, u64, u64)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_PATH)
        .open(path)?;
    read(&file).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => std::io::ErrorKind::InvalidData.into(),
        _ => error,
    })
}

/// `identified` returns `(device number, inode number, mount ID)` for `file`.
pub(crate) fn identified(file: &std::fs::File) -> std::io::Result<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino(), mount_id(file)?))
}

/// `mount_id` requests `STATX_MNT_ID` for `file`'s descriptor and returns `InvalidData` if `statx` omits `STATX_MNT_ID` from the result mask. Zero-initialization keeps `stx_mask` at zero if `statx` returns zero and leaves the record untouched.
pub(crate) fn mount_id(file: &std::fs::File) -> std::io::Result<u64> {
    use std::os::unix::io::AsRawFd;
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
    let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
    // SAFETY: the path is a NUL-terminated empty string and `found` is writable for one `statx` record.
    let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: all-zero bytes are a valid `statx` record, so the zeroed record is initialized whether or not the call wrote to it.
    let found = unsafe { found.assume_init() };
    if found.stx_mask & mask == 0 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(found.stx_mnt_id)
}

/// `dir` must exactly match its absolute parent joined with its file name; a trailing separator produces a `parent` refusal. The parent must pass [`private_state_dir`] for `owner`. A symbolic link produces `view <kind>` with the error kind from `viewed(dir)`, or `InvalidData` if `viewed(dir)` succeeds. The caller and process 1 must agree on the device number, inode number, and mount ID of the mount namespace, root, parent, and device directory. An existing directory is held through [`held_device`] after the first three comparisons, which refuses a directory that the process's user does not own or whose mode differs from 0700 with `owner <uid> mode <mode>`; `owner` governs the parent chain alone. For an existing directory, admission checks identity and lists entries through the held descriptor; an immediate subdirectory produces `entry directory`. For an absent directory, process 1's lookup must return `NotFound`. Every refusal carries the code `device-directory`.
pub(crate) fn admitted_device_dir<'d>(
    dir: &'d Path,
    owner: u32,
    viewed: Viewed<'_>,
) -> Result<AdmittedDevice<'d>, Refused> {
    let refused = |reason: String| Refused {
        reason: Some(reason),
        ..Refused::new("device-directory")
    };
    let (parent, name) = (dir.parent())
        .filter(|parent| parent.is_absolute())
        .zip(dir.file_name())
        .filter(|(parent, name)| parent.join(name).as_os_str() == dir.as_os_str())
        .ok_or_else(|| refused("parent".to_owned()))?;
    private_state_dir(parent, owner)
        .map_err(|shared| refused(format!("parent {}", shared.display())))?;
    let view = |kind: std::io::ErrorKind| refused(format!("view {kind:?}"));
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_symlink() => {
            let followed = viewed(dir).err().map(|error| error.kind());
            return Err(view(followed.unwrap_or(std::io::ErrorKind::InvalidData)));
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(view(error.kind()));
        }
        _ => {}
    }
    let host = Path::new(HOST_ROOT).join(parent.strip_prefix("/").unwrap_or(parent));
    let standing = |path: &Path, absent: bool| match viewed(path) {
        Ok(view) => Ok(Some(view)),
        Err(error) if absent && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.kind()),
    };
    let compared = |caller: Option<&Path>, host: &Path, absent: bool| {
        let seen = match caller {
            Some(caller) => standing(caller, false).map_err(view)?,
            None => None,
        };
        let hosted = standing(host, absent);
        let hosted = hosted.map_err(|kind| refused(format!("host view {kind:?}")))?;
        match seen == hosted {
            true => Ok(()),
            false => Err(refused("mount view".to_owned())),
        }
    };
    let (namespace, root) = ("/proc/thread-self/ns/mnt", "/proc/thread-self/root");
    compared(
        Some(Path::new(namespace)),
        Path::new("/proc/1/ns/mnt"),
        false,
    )?;
    compared(Some(Path::new(root)), Path::new(HOST_ROOT), false)?;
    compared(Some(parent), &host, false)?;
    let held = held_device(dir)?;
    let anchored = held.as_ref().map(DeviceDir::path);
    compared(anchored.as_deref(), &host.join(name), true)?;
    if let Some(anchored) = &anchored {
        for entry in std::fs::read_dir(anchored).map_err(|error| view(error.kind()))? {
            let kind = entry.and_then(|entry| entry.file_type());
            if kind.map_err(|error| view(error.kind()))?.is_dir() {
                return Err(refused("entry directory".to_owned()));
            }
        }
    }
    Ok((dir, held))
}

pub(crate) fn limits() -> Result<ReservationLimits, Refused> {
    ReservationLimits::new(2, 2, 10, 10)
        .map_err(|error| Refused::because("limits", format!("{error:?}")))
}

pub(crate) fn queue_depth(depth: u16) -> u32 {
    CONFIG.queue_depth.max(u32::from(depth))
}

pub(crate) const QUEUE_SHORT: &str = "queue-pairs";

pub(crate) fn io_shape(
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    depth: u16,
    reservation_commands: u32,
) -> serde_json::Value {
    serde_json::json!({
        "table_depth": depth,
        "queue_depth_requested": queue_depth(depth),
        "read_ops": storage.read_ops,
        "read_commands": storage.read_commands,
        "read_ahead": storage.read_ahead,
        "metadata_commands": storage.metadata_commands,
        "reservation_commands": reservation_commands,
        "buffer_bytes": arena.config().pool(PoolKind::ReceiveWrite).buffer_len,
    })
}

/// `polled` states in `io` the commands that one storage poll of the attach submits and takes.
pub(crate) fn polled(mut io: serde_json::Value, tick: TickConfig) -> serde_json::Value {
    io["submit_burst"] = serde_json::json!(tick.submit_burst);
    io["terminal_burst"] = serde_json::json!(tick.terminal_burst);
    io
}

pub(crate) fn noted(step: &str, detail: &dyn std::fmt::Debug) {
    super::said::said(format_args!("measure: {step}: {detail:?}"));
}

pub(crate) fn reported(started: &mut Vec<crate::native::DmaReport>) {
    for report in started.drain(..) {
        noted("startup", &report);
    }
}

pub(crate) fn no_iommu_allowed() -> bool {
    allows_no_iommu(std::env::var("KESTRIKE_ALLOW_NO_IOMMU").ok().as_deref())
}

pub(crate) fn drawn(lock: &mut OwnerLock) -> Result<u64, Refused> {
    let drawn = authorities(lock, 1).pop_front();
    let drawn = drawn.unwrap_or_else(|| Err(Refused::new("store")));
    Ok(taken(lock, drawn)?.session().get())
}

/// A `store` refusal covers both a retirement marker naming the soak store and an error checking the marker. `authorities` passes `drawable` ahead of its draws and `taken` ahead of its take, so [`condemned_at_draw`] removes a marker that names no standing directory before either makes a store. The read and the removal go through [`held_state`](super::binding::held_state): in the binding file's head form every name resolves in the directory `lock` holds, whatever the lock's state path names by then, and in its start form the names resolve by that path.
fn drawable(lock: &OwnerLock) -> Result<(), Refused> {
    let held = super::binding::held_state(lock);
    let read = match held == lock.0.state_dir() {
        true => condemned_at_named_draw(&held),
        false => condemned_at_draw(&held),
    };
    match read {
        Ok(false) => Ok(()),
        Ok(true) => {
            noted("store", &MARKED);
            Err(Refused::store(MARKED))
        }
        Err(cut) => {
            noted("store", &cut.what);
            Err(Refused::store(&cut.what))
        }
    }
}

/// The authority of `drawn`, taken under `lock`. A refused draw, and a take that refuses, read `store`.
fn taken(lock: &OwnerLock, drawn: Result<Queued, Refused>) -> Result<ServingAuthority, Refused> {
    let drawn = drawn.map_err(|_| Refused::new("store"))?;
    Ok(tenancy(lock, drawn)?.authority)
}

pub(crate) fn untaken(said: &str) -> Refused {
    noted("store", &said);
    Refused::store(said)
}

/// `tenancy` checks [`drawable`] before a deferred take can create or open the store. For both deferred and eager draws, `tenancy` returns the session only if [`store_absent`] confirms an entry at the live store name after the take. [`drawn_behind_zero`] finishes retrying before `tenancy` runs, so each refusal ends the open.
///
/// `tenancy` returns `Refused::new("store")` before taking the session if `queued.of` differs from the latest draw ordinal for `lock`'s state directory or the lookup fails.
fn tenancy(lock: &OwnerLock, queued: Queued) -> Result<super::binding::Tenancy, Refused> {
    if latest(lock) != Some(queued.of) {
        noted("store", &"a later draw ended the session's queue");
        return Err(Refused::new("store"));
    }
    drawable(lock).map_err(|_| Refused::new("store"))?;
    let taken = queued.take(lock).map_err(|error| untaken(&error))?;
    match store_absent(&super::binding::held_state(lock)) {
        Ok(false) => Ok(taken),
        Ok(true) => {
            noted("store", &"the session's store left the live name");
            Err(Refused::new("store"))
        }
        Err(cut) => {
            noted("store", &cut.what);
            Err(Refused::new("store"))
        }
    }
}

/// The authorities of `count` sessions drawn under `lock`, each taken as it is drawn: the queue a simulated rig takes its opens' authorities from.
#[cfg(test)]
pub(crate) fn taken_authorities(
    lock: &mut OwnerLock,
    count: usize,
) -> VecDeque<Result<ServingAuthority, Refused>> {
    let drawn = authorities(lock, count);
    drawn.into_iter().map(|drawn| taken(lock, drawn)).collect()
}

pub(crate) fn bound(
    state: &Path,
    binding: &Recorded,
    boot: &str,
    cpus: Option<Cpus>,
) -> Result<(OwnerLock, Environment), Untenured> {
    unmarked(
        &Host::system(),
        (state, boot),
        binding,
        |held, boot| quiet(&Host::system(), binding, held, boot),
        pooled(&Host::system(), no_iommu_allowed(), started(cpus)),
    )
}

/// `unmarked` takes the owner lock of `state`, admits the volume, and makes `read`, the read of the stop mark, under that lock and ahead of `start`, the environment's start: `read` is given the directory the lock holds and the boot. The admitted record equals `binding`, so a `read` that needs the volume takes it from there. A refused `read` ends the tenure as marked, with no environment started.
pub(crate) fn unmarked<E>(
    host: &Host,
    (state, boot): (&Path, &str),
    binding: &Recorded,
    read: impl FnOnce(&Path, &str) -> Result<(), String>,
    start: impl FnOnce(&Recorded) -> Result<E, Refused>,
) -> Result<(OwnerLock, E), Untenured> {
    let (lock, nvme) = attachable(host, state, binding).map_err(untenured)?;
    read(&super::binding::held_state(&lock), boot).map_err(Untenured::marked)?;
    let env = start(&nvme).map_err(untenured)?;
    Ok((lock, env))
}

/// An [`Untenured`] holds a refusal's code alone, so `untenured` notes the refusal's reason, the text of its cause, on the error stream.
pub(crate) fn untenured(refused: Refused) -> Untenured {
    if let Some(reason) = &refused.reason {
        noted(&refused.code, reason);
    }
    Untenured::refused(refused.code)
}

/// The start of the cell's environment, and around it the gate of [`super::gate`]. The gate's thread is made
/// ahead of the library's start, which seats its caller on the owner's processor, so the thread takes the
/// processors that the process had, less the owner's; a start with no processors makes none and is refused by
/// the start itself. The gate is registered behind the library's own start, so its exit function runs ahead
/// of each one that the start registered, and ahead of the first attach. Where the thread cannot be made no
/// environment is started, and where the gate cannot be armed the environment is finished again; either start
/// is refused under the code `gate`, so nothing is attached.
pub(crate) fn started(
    cpus: Option<Cpus>,
) -> impl FnOnce(&Recorded) -> Result<Environment, Refused> {
    let owner = cpus.as_ref().map(Cpus::owner);
    let initialize = initialized(cpus, Environment::initialize);
    move |nvme| {
        if owner.is_some() {
            super::gate::threaded(owner).map_err(|unmade| Refused::because("gate", unmade))?;
        }
        let env = initialize(nvme)?;
        match super::gate::armed() {
            Ok(()) => Ok(env),
            Err(unarmed) => {
                if let Err(unfinished) = unbound(env) {
                    noted("gate", &unfinished);
                }
                Err(Refused::because("gate", unarmed))
            }
        }
    }
}

/// The closure holds through `start` what `claimed` of the binding file answers: the head form's claim of the recorded function, and nothing in the start form, whose `claimed` takes no lock. With `early` set, which is the caller's allowance of a start with no IOMMU, it also requires [`hugepages_pooled`] to succeed. It then starts the environment through [`posture_started`], which calls `start` only where `posture_refused` of the binding file gives no words for the host under that allowance. The head form's words are the crate's DMA admission: `registration: Frames:` with the open roads where `early` is set and the reading holds such roads, and `registration: Mode:` with the posture in every other refusal. The start form's words are its own read of the two roads, which it makes where `early` is set alone; each start of that form makes its thread's answer anew, that it read both roads and found both closed only once its environment stands, and [`posture_policy`] gives each registration of that thread its policy from that answer. Refusals before `start` preserve their diagnostics and leave the environment and stop mark unchanged.
pub(crate) fn pooled<E>(
    host: &Host,
    early: bool,
    start: impl FnOnce(&Recorded) -> Result<E, Refused>,
) -> impl FnOnce(&Recorded) -> Result<E, Refused> {
    move |nvme| {
        let _claim = super::binding::claimed(host, nvme)?;
        if early {
            hugepages_pooled(host).map_err(Refused::new)?;
        }
        posture_started(host, early, || start(nvme))
    }
}

/// The closure refuses a failed `initialize` under the code `environment`, with the error's `Debug` text, which names the cause, as the reason.
pub(crate) fn initialized<E, F: std::fmt::Debug>(
    cpus: Option<Cpus>,
    initialize: impl FnOnce(&EnvConfig<'_>) -> Result<E, F>,
) -> impl FnOnce(&Recorded) -> Result<E, Refused> {
    move |nvme| {
        let core = cpus.ok_or_else(|| Refused::new("recovery-cpus"))?.owner();
        let allowed = [address(nvme.bdf())];
        initialize(&EnvConfig {
            core,
            hugepage_dir: Path::new(HUGEPAGES),
            allowed: &allowed,
        })
        .map_err(|error| Refused::because("environment", format!("{error:?}")))
    }
}

#[cfg(test)]
pub(crate) fn arena(
    shape: &Shape,
    platform: TestPlatform,
) -> Result<BufferArena<TestPlatform>, Refused> {
    (shape.try_arena(platform)).map_err(|why| Refused::new(format!("arena {why}")))
}

pub(crate) fn cell_arena(
    shape: &Shape,
    platform: TestPlatform,
) -> Result<BufferArena<TestPlatform>, Refused> {
    (shape.try_cell_arena(platform)).map_err(|why| Refused::new(format!("arena {why}")))
}

pub(crate) fn allows_no_iommu(value: Option<&str>) -> bool {
    value == Some("1")
}

/// `attachable` holds the owner lock through host identification and volume admission, then transfers the lock to the caller on success.
pub(crate) fn attachable(
    host: &Host,
    state: &Path,
    binding: &Recorded,
) -> Result<(OwnerLock, Recorded), Refused> {
    let lock = OwnerLock::acquire(state).map_err(|_| Refused::new("lock"))?;
    super::binding::state_held(Some(&lock), state).map_err(|why| Refused::because("lock", why))?;
    let (instance, boot) = host
        .instance_and_boot()
        .ok_or_else(|| Refused::new("host"))?;
    let nvme = admitted_volume(&lock, (&instance, &boot), binding.serial(), Some(binding))?;
    Ok((lock, nvme))
}

/// The words of a teardown that is left undone while the process's gate counts a controller that is not shown
/// stopped.
const LIVE: &str = "a controller of this process is not shown stopped";

/// Finishes the environment. While the process's gate counts a controller that is not shown stopped the
/// environment is forgotten in its place, and the answer is an error.
pub(crate) fn unbound(env: Environment) -> Result<(), String> {
    if super::gate::live() {
        std::mem::forget(env);
        return Err(format!("{LIVE}: the environment stays"));
    }
    let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable))
        .map_err(|error| format!("watchdog {:?}", error.kind()))?;
    env.finish(&watchdog)
        .map(drop)
        .inspect_err(|error| noted("environment", error))
        .map_err(|_| "the environment stayed unfinished".to_owned())
}

/// Sessions from the same `authorities` call share the ordinal `of`.
pub(crate) struct Queued {
    drawn: super::binding::Draw,
    of: u64,
    limits: Option<ReservationLimits>,
}

impl Queued {
    pub(crate) fn take(self, lock: &OwnerLock) -> Result<super::binding::Tenancy, String> {
        self.drawn.take(&lock.0)
    }

    /// The reservation limits the driver of this session's attach starts under: the bounded tenancy's for a session of the measure command's draw, `None` for the rig's own.
    pub(crate) fn limits(&self) -> Option<ReservationLimits> {
        self.limits
    }
}

/// The count of this process's draws, and the ordinal of the latest draw under each state directory, keyed by the directory's device and inode.
static DRAWS: Mutex<Draws> = Mutex::new(Draws {
    count: 0,
    latest: BTreeMap::new(),
});

struct Draws {
    count: u64,
    latest: BTreeMap<(u64, u64), u64>,
}

/// `state_of` reads the device and inode of the directory at `binding::held_state(lock)`: the directory the lock
/// holds in the head form of the binding file, and the directory at the lock's state path in the start form.
pub(crate) fn state_of(lock: &OwnerLock) -> std::io::Result<(u64, u64)> {
    super::owner::dir_identity(&super::binding::held_state(lock))
}

/// Once `begun` succeeds, `tenancy` refuses sessions queued by earlier draws for the same state directory, even if every subsequent `binding::draw` in the batch panics.
fn begun(lock: &OwnerLock) -> Result<u64, Refused> {
    let state = state_of(lock).map_err(|error| {
        let read = format!("soak-store {:?}", error.kind());
        noted("store", &read);
        Refused::store(&read)
    })?;
    let mut draws = DRAWS.lock().unwrap_or_else(PoisonError::into_inner);
    let of = draws
        .count
        .checked_add(1)
        .ok_or_else(|| Refused::new("store"))?;
    draws.count = of;
    draws.latest.insert(state, of);
    Ok(of)
}

fn latest(lock: &OwnerLock) -> Option<u64> {
    let state = state_of(lock).ok()?;
    let draws = DRAWS.lock().unwrap_or_else(PoisonError::into_inner);
    draws.latest.get(&state).copied()
}

pub(crate) fn authorities(lock: &mut OwnerLock, count: usize) -> VecDeque<Result<Queued, Refused>> {
    authorities_of(lock, count, false)
}

/// The sessions of `count` draws under `lock`. `bounded` selects the measure command's draw, the binding file's `draw_bounded`, and gives each session that tenancy's limits.
fn authorities_of(
    lock: &mut OwnerLock,
    count: usize,
    bounded: bool,
) -> VecDeque<Result<Queued, Refused>> {
    if count == 0 {
        return VecDeque::new();
    }
    let admitted = drawable(lock).and_then(|()| begun(lock));
    let draw = match bounded {
        true => super::binding::draw_bounded,
        false => super::binding::draw,
    };
    let limits = bounded.then(super::binding::bounded_limits);
    (0..count)
        .map(|_| {
            let of = admitted.clone()?;
            let pair = crate::storage::gate_fixture::own();
            catch_unwind(AssertUnwindSafe(|| draw(&mut lock.0, pair)))
                .map(|drawn| Queued { drawn, of, limits })
                .map_err(|panic| refused_draw(panic.as_ref()))
        })
        .collect()
}

/// The store's opener panics with the text of its state-directory rule where the directory at the lock's state path fails that rule.
const STATE_RULE: &str = "soak store: the state directory must be";

/// The head form's `binding::records_refused` recognizes the soak's `RecordsRefused` payload by type. The start binding classifies every payload through the text and fallback branches.
pub(super) fn refused_draw(panic: &(dyn std::any::Any + Send)) -> Refused {
    if super::binding::records_refused(panic) {
        return Refused::store(RECORDS_REFUSED);
    }
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    match text {
        Some(text) if text.contains(STATE_RULE) => Refused::store(STATE_REFUSED),
        _ => Refused::new("store"),
    }
}

pub(crate) fn held_dir(lock: &OwnerLock, dir: &Path) -> Result<PathBuf, Cut> {
    held_dir_with(lock, dir, || ())
}

/// `held_dir_with` returns `lock`'s state directory once `dir` resolves to it and [`state_admitted`] passes for `dir` and that directory. `resolved` runs between the resolution and `state_admitted`. Callers that use the returned path stay in the locked directory when an ancestor symlink in `dir` changes target.
pub(crate) fn held_dir_with(
    lock: &OwnerLock,
    dir: &Path,
    resolved: impl FnOnce(),
) -> Result<PathBuf, Cut> {
    let held = lock.0.state_dir();
    match std::fs::canonicalize(dir) {
        Ok(real) if real == held => {}
        Ok(_) => return Err(Cut::new("state-directory: the owner lock holds another")),
        Err(error) => return Err(Cut::new(format!("state-directory {:?}", error.kind()))),
    }
    resolved();
    state_admitted(dir, held)?;
    Ok(held.to_owned())
}

/// The tenure retains ownership of the lock while its drive borrows the lock through `Lent`.
pub(crate) struct Lent<'b>(&'b mut OwnerLock);

impl<'b> Lent<'b> {
    pub(crate) fn of(lock: &'b mut OwnerLock) -> Self {
        Self(lock)
    }

    pub(crate) fn lock(&self) -> &OwnerLock {
        self.0
    }

    pub(crate) fn sessions(&mut self) -> Sessions<'_> {
        Sessions::new(self.0)
    }

    pub(crate) fn drawn(&mut self) -> Result<u64, Refused> {
        drawn(self.0)
    }
}

/// `Sessions` draws sessions for a run's opens from the soak store in the owner lock's state directory. Each draw requires exclusive access to the lock.
pub(crate) struct Sessions<'b> {
    lock: &'b mut OwnerLock,
    pub(crate) drawn: VecDeque<Result<Queued, Refused>>,
    /// Set by [`Bound::bounded`]: each draw then makes sessions of the bounded tenancy.
    bounded: bool,
}

impl<'b> Sessions<'b> {
    pub(crate) fn new(lock: &'b mut OwnerLock) -> Self {
        Self {
            lock,
            drawn: VecDeque::new(),
            bounded: false,
        }
    }

    pub(crate) fn lent(&mut self) -> (&OwnerLock, VecDeque<Result<Queued, Refused>>) {
        (&*self.lock, std::mem::take(&mut self.drawn))
    }

    /// The returned directory contains the soak store that supplies sessions for the run's opens.
    pub(crate) fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        held_dir(self.lock, dir)
    }

    pub(crate) fn held(&self) -> Option<PathBuf> {
        let held = super::binding::held_state(self.lock);
        (held != self.lock.0.state_dir()).then_some(held)
    }

    /// Each draw replaces the previous sessions and reserves two per open: one for attach and one for cold fallback if the warm load is refused. Call `draw` immediately after zeroing completes so [`drawn_behind_zero`] can remove the store in the lock's state directory and retry once if every refusal of the first draw has reason [`MARKED`] or [`RECORDS_REFUSED`].
    ///
    /// `draw` first reads through [`state_held`](super::binding::state_held) that the lock's state path names the directory the lock holds and returns a `Cut` with nothing drawn or removed where it names another. The removal then goes through [`held_state`](super::binding::held_state). In the binding file's head form that is the path of the lock's descriptor, and [`drawn_behind_held_zero`] resolves the removal in the directory the lock holds, whatever the state path names by then. In the start form, which makes no such read, it is the lock's state path, and [`drawn_behind_zero`] holds that path to the owner's rule on the entry itself. A first draw whose store opener refuses the state directory returns `Cut::new(STATE_REFUSED)` ahead of the removal, and a second draw so refused returns the same `Cut`.
    pub(crate) fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.drawn.clear();
        let count = opens.checked_mul(2).ok_or_else(|| Cut::new("sessions"))?;
        let lock = &mut *self.lock;
        super::binding::state_held(Some(lock), lock.0.state_dir()).map_err(Cut::new)?;
        let held = super::binding::held_state(lock);
        let named = held == lock.0.state_dir();
        let bounded = self.bounded;
        let draw = || authorities_of(lock, count, bounded);
        self.drawn = match named {
            true => drawn_behind_zero(&held, draw)?,
            false => drawn_behind_held_zero(&held, draw)?,
        };
        Ok(())
    }

    /// Takes every session of the last draw under the lock, in draw order, and returns their authorities.
    #[cfg(test)]
    pub(crate) fn take(&mut self) -> VecDeque<Result<ServingAuthority, Refused>> {
        let drawn = std::mem::take(&mut self.drawn);
        drawn
            .into_iter()
            .map(|drawn| taken(self.lock, drawn))
            .collect()
    }
}

/// The bench of a measured run over the bound volume. Each stretch runs over a fresh [`Spdk`] whose drivers borrow the owner lock shared, and a draw borrows the lock exclusively between two stretches. `unstopped` is set once a stretch left a registration or an unproven driver stop behind; the bench then refuses every further stretch and draw.
pub(crate) struct Bound<'a, 'b> {
    pub(crate) sessions: Sessions<'b>,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) tick: TickConfig,
    pub(crate) bounded: bool,
    pub(crate) budget: usize,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
    pub(crate) started: Vec<crate::native::DmaReport>,
}

impl Bound<'_, '_> {
    pub(crate) fn stopped(&self) -> Result<(), Cut> {
        match self.unstopped {
            true => Err(Cut::unproven("a driver's stop is unproven")),
            false => Ok(()),
        }
    }

    pub(crate) fn under(&mut self, budget: usize) -> &mut Self {
        self.budget = budget;
        self
    }

    /// The word of a measured owner: each later draw makes sessions of the bounded tenancy, whose authority reads the boot clock and sends a Report each period on shared reach.
    pub(crate) fn bounded(&mut self) -> &mut Self {
        self.sessions.bounded = true;
        self
    }
}

impl<'a> Bench<'a> for Bound<'a, '_> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let (lock, authorities) = self.sessions.lent();
        let mut rig = Spdk {
            lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities,
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
            closed: 0,
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            tick: self.tick,
            bounded: self.bounded,
            budget: self.budget,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
            limits: None,
        };
        let ended = run.stretch(&mut rig, stretch);
        self.unstopped = !rig.idle();
        let Spdk {
            authorities,
            io,
            started,
            ..
        } = rig;
        self.io = io.or(self.io.take());
        (self.sessions.drawn, self.started) = (authorities, started);
        ended
    }

    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
    }

    fn held(&self) -> Option<PathBuf> {
        self.sessions.held()
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.stopped()?;
        self.sessions.draw(opens)
    }

    super::binding::head_form! {
        fn product(
            &mut self,
            plan: &super::phases::Plan,
            tape: &super::tape::Tape,
            step: Option<&mut super::phases::Step>,
        ) -> Option<super::phases::Ran> {
            super::counted::ran(self, (plan, tape, step), &|name| std::env::var_os(name))
        }
    }
}

/// Ends the environment, then releases the arena. While the process's gate counts a controller that is not
/// shown stopped both are forgotten in the place of that, and the answer is an error.
pub(crate) fn finish(env: Environment, arena: BufferArena<TestPlatform>) -> Result<(), String> {
    finish_by((env, arena), unbound)
}

pub(crate) fn finish_by(
    (env, arena): Teardown,
    ended: impl FnOnce(Environment) -> Result<(), String>,
) -> Result<(), String> {
    if super::gate::live() {
        std::mem::forget((env, arena));
        return Err(format!("{LIVE}: the environment and the arena stay"));
    }
    ended(env)?;
    match arena.release() {
        Ok(crate::storage::Released::Complete) => Ok(()),
        Ok(partial) => {
            noted("arena", &partial);
            Err("the arena stayed held".to_owned())
        }
        Err(blocked) => {
            noted("arena", &blocked);
            Err("the arena stayed held".to_owned())
        }
    }
}

pub(crate) type Teardown = (Environment, BufferArena<TestPlatform>);

/// The rig over the bound volume: `registration` holds the arena's registration between a driver's start and its stop, and `unstopped` is set once a driver's stop or a registration's undo failed.
/// `start_by` also sets `unstopped` where `register` fails with an error whose `retained` flag is set.
pub(crate) struct Spdk<'a, 'l> {
    pub(crate) lock: &'l OwnerLock,
    pub(crate) host: Host,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) registration: Option<ArenaRegistration<'a>>,
    pub(crate) authorities: VecDeque<Result<Queued, Refused>>,
    /// The reservation pair the rig passes to `binding::attach`. Rigs whose `authorities` field holds sessions from `device::authorities` set `pair` to `gate_fixture::own()`. `try_attach` admits an authority whose `binding::authority_pair` equals `pair` and attaches under that value; a mismatch returns `Refused::new("pair")`.
    pub(crate) pair: Pair,
    pub(crate) records: Option<super::binding::Records>,
    pub(crate) failed: Option<String>,
    /// The consecutive due reads that found the record window closed, which `binding::read_step` counts.
    pub(crate) closed: u32,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) tick: TickConfig,
    pub(crate) bounded: bool,
    pub(crate) budget: usize,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
    pub(crate) started: Vec<crate::native::DmaReport>,
    pub(crate) limits: Option<ReservationLimits>,
}

/// What admits a started driver's reads and writes. Under `Canary` the start reads the canary from the device.
/// Under `Gate` the start sends no medium command, and the driver refuses each read and write until
/// `Disk::admit_medium` receives a gate value for the driver's own pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Medium {
    Canary,
    Gate,
}

impl<'a, 'l> Spdk<'a, 'l> {
    pub(crate) fn idle(&self) -> bool {
        self.registration.is_none() && !self.unstopped
    }

    fn halt(&mut self, disk: SpdkDisk<'l>) -> Result<(), Cut> {
        #[cfg(test)]
        held(&disk);
        let halted = self.halted(disk);
        self.unstopped |= halted.is_err();
        halted
    }

    /// `start_under` passes the pair returned by `admitted` to `start_by`. `admitted` requires `binding::authority_pair(authority)` to equal `Some(self.pair)`; otherwise `admitted` returns `Err(Refused::new("pair"))`.
    pub(super) fn admitted(&self, authority: &ServingAuthority) -> Result<Pair, Refused> {
        let pair = self.pair;
        if super::binding::authority_pair(authority) != Some(pair) {
            return Err(Refused::new("pair"));
        }
        Ok(pair)
    }

    fn halted(&mut self, mut disk: SpdkDisk<'l>) -> Result<(), Cut> {
        let start = Instant::now();
        while disk.quiesce() != QuiesceStatus::Stopped {
            if start.elapsed() >= PATIENCE {
                return Err(Cut::new("driver-stop"));
            }
        }
        let mut registration =
            (self.registration.take()).ok_or_else(|| Cut::new("registration"))?;
        let stopped = disk.stop_proof().ok_or_else(|| Cut::new("stop-proof"))?;
        super::gate::shown();
        registration
            .device_stopped(stopped)
            .inspect_err(|error| noted("device-stopped", error))
            .map_err(|_| Cut::new("device-stopped"))?;
        let watchdog =
            Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).map_err(|_| Cut::new("watchdog"))?;
        let undone = registration
            .unregister(&watchdog)
            .inspect_err(|retained| noted("unregister", &retained.error))
            .map_err(|_| Cut::new("unregister"))?;
        super::binding::detached(disk, &undone)
            .then_some(())
            .ok_or_else(|| Cut::new("detach"))
    }

    fn start(&mut self, pair: Pair) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        self.start_by((pair, Medium::Canary), ArenaRegistration::register, attach)
    }

    /// `start_gated` starts a driver under the rig's `pair` and `Medium::Gate`.
    /// An owner that fences the device itself issues its first medium read or write after its fence passes the gate.
    #[cfg(test)]
    pub(crate) fn start_gated(&mut self) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        self.start_by(
            (self.pair, Medium::Gate),
            ArenaRegistration::register,
            attach,
        )
    }

    /// `start_gated_by` starts a driver as [`Spdk::start_gated`] does, under the rig's `pair` and `Medium::Gate`, through the caller's `register` and `bind` steps.
    #[cfg(test)]
    pub(crate) fn start_gated_by(
        &mut self,
        register: impl FnOnce(
            &'a Environment,
            &'a BufferArena<TestPlatform>,
            DmaPolicy,
        ) -> Result<ArenaRegistration<'a>, RegistrationError>,
        bind: impl FnOnce(
            &Host,
            &'l OwnerLock,
            &mut ArenaRegistration<'_>,
            SpdkConfig,
            Pair,
            ReservationLimits,
        ) -> Result<SpdkDisk<'l>, SpdkAttachError>,
    ) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        self.start_by((self.pair, Medium::Gate), register, bind)
    }

    pub(super) fn start_under(
        &mut self,
        authority: &ServingAuthority,
        register: impl FnOnce(
            &'a Environment,
            &'a BufferArena<TestPlatform>,
            DmaPolicy,
        ) -> Result<ArenaRegistration<'a>, RegistrationError>,
        bind: impl FnOnce(
            &Host,
            &'l OwnerLock,
            &mut ArenaRegistration<'_>,
            SpdkConfig,
            Pair,
            ReservationLimits,
        ) -> Result<SpdkDisk<'l>, SpdkAttachError>,
    ) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let pair = self.admitted(authority)?;
        self.start_by((pair, Medium::Gate), register, bind)
    }

    /// The registration gets the policy that [`posture_policy`] gives under the caller's allowance of a start with no IOMMU: the allowance as given in the head form of the binding file, and in its start form the allowance only where the last start of this thread read both roads, found both closed and got its environment. If `medium` differs from `Medium::Gate`, `start_by` reads the canary with a five-second timeout. If `ready` or `Capped::new` returns an error, `start_by` calls `halt(disk)`.
    pub(super) fn start_by(
        &mut self,
        (pair, medium): (Pair, Medium),
        register: impl FnOnce(
            &'a Environment,
            &'a BufferArena<TestPlatform>,
            DmaPolicy,
        ) -> Result<ArenaRegistration<'a>, RegistrationError>,
        bind: impl FnOnce(
            &Host,
            &'l OwnerLock,
            &mut ArenaRegistration<'_>,
            SpdkConfig,
            Pair,
            ReservationLimits,
        ) -> Result<SpdkDisk<'l>, SpdkAttachError>,
    ) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        #[cfg(test)]
        HALTED.set(None);
        let policy = posture_policy(no_iommu_allowed());
        let limits = self.limits.map_or_else(limits, Ok)?;
        let config = asked(self.depth, self.lock);
        let mut registration = register(self.env, self.arena, policy)
            .inspect_err(|error| noted("register", error))
            .inspect_err(|error| self.unstopped |= error.retained)
            .map_err(|error| Refused::because("registration", format!("{error:?}")))?;
        let leased = registration.devices();
        super::gate::attaching();
        let attached = attach_or_hold(&mut registration, |registration| {
            bind(&self.host, self.lock, registration, config, pair, limits)
        });
        let mut disk = match attached {
            Ok(disk) => disk,
            Err(error) => {
                if registration.devices() == leased {
                    super::gate::unattached();
                }
                noted("attach", &error);
                let undone = (Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).ok())
                    .and_then(|watchdog| registration.unregister(&watchdog).ok());
                self.unstopped |= undone.is_none();
                return Err(Refused::new(variant(&error)));
            }
        };
        let mapped = (registration.map())
            .inspect_err(|error| noted("map", error))
            .map_err(|_| "registration");
        let ready = mapped
            .and_then(|()| {
                (registration.verify())
                    .inspect_err(|error| noted("verify", error))
                    .map_err(|_| "registration")
            })
            .and_then(|report| {
                self.started.push(report);
                disk.enable_reservations(&registration)
                    .inspect_err(|error| noted("reservations", error))
                    .map_err(|_| "reservations")
            })
            .and_then(|()| {
                if medium == Medium::Gate {
                    return Ok(());
                }
                let canary = (self.arena.acquire(PoolKind::ReadResponse))
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")?;
                disk.canary(&registration, canary, Duration::from_secs(5))
                    .map(drop)
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")
            });
        self.registration = Some(registration);
        let refusal = match ready {
            Ok(()) => match Capped::new(disk, self.bytes) {
                Ok(capped) => return Ok(capped),
                Err((error, inner)) => {
                    disk = inner;
                    variant(&error)
                }
            },
            Err(word) => word.to_owned(),
        };
        let _ = self.halt(disk);
        Err(Refused::new(refusal))
    }
}

impl<'a, 'l> Rig<'a> for Spdk<'a, 'l> {
    type Disk = Capped<SpdkDisk<'l>>;

    const PATIENCE: Patience = Patience::Wall(PATIENCE);

    #[cfg(test)]
    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.step_at(volume, out, 0);
    }

    fn read_failure(&self) -> Option<String> {
        self.failed.clone()
    }

    #[cfg(test)]
    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        self.close(volume);
    }

    #[cfg(test)]
    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        super::owner::shut(self, volume).expect("the driver stops");
    }
}

impl<'a, 'l> CellRig<'a> for Spdk<'a, 'l> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn cap(&self) -> u64 {
        self.bytes
    }

    fn scope(&self) -> (&str, u64) {
        (&self.run, self.cycle)
    }

    fn planner(&self) -> Planner {
        Planner {
            table_depth: self.depth,
            tick: self.tick,
            budget: self.budget,
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        let drawn = (self.authorities.pop_front()).unwrap_or_else(|| Err(Refused::new("store")))?;
        self.limits = drawn.limits().or(self.limits);
        let lock = self.lock;
        let drawn = catch_unwind(AssertUnwindSafe(|| tenancy(lock, drawn)))
            .map_err(|_| Refused::new("store"))??;
        self.records = drawn.records;
        self.closed = 0;
        Ok(drawn.authority)
    }

    fn records(&mut self) -> Option<&mut super::binding::Records> {
        self.records.as_mut()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
        self.try_attach_under(storage, authority, clock)
    }

    fn try_attach_under<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
        clock: Box<dyn crate::storage::PhysicalClock>,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start_under(&authority, ArenaRegistration::register, attach)?;
        let Planner {
            table_depth,
            tick,
            budget,
        } = self.planner();
        let reserved = disk
            .reservation_limits()
            .map_or(0, |limits| limits.commands());
        let io = polled(io_shape(storage, self.arena, table_depth, reserved), tick);
        let granted = granted(disk.attach_facts());
        let part = granted.map(|(_, queue)| queue.part);
        let (mut io, short) = queued(io, granted);
        io["part_bytes"] = serde_json::json!(part);
        self.io = Some(io);
        if short {
            let _ = self.stop_driver(disk);
            return Err(Refused::new(QUEUE_SHORT));
        }
        let mut budget = EngineBudget::new(budget);
        match Volume::attach(
            storage,
            self.arena,
            disk,
            clock,
            authority,
            table_depth,
            tick,
            &mut budget,
        ) {
            Ok(mut volume) => {
                if self.bounded {
                    super::binding::bounded(&mut volume, None);
                }
                Ok(volume)
            }
            Err((error, disk)) => {
                let _ = self.stop_driver(disk);
                Err(Refused::new(variant(&error)))
            }
        }
    }

    fn device_dir(&self) -> Result<AdmittedDevice<'_>, Refused> {
        admitted_device_dir(Path::new(DEVICE_DIR), 0, &viewed)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.start(self.pair)
    }

    fn service(&mut self) {}

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }

    fn step_at(
        &mut self,
        volume: &mut RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<ReadEvent<'a>>,
        now_us: u64,
    ) {
        if self.failed.is_none()
            && let Some(records) = &mut self.records
            && let Err(failure) = super::binding::read_step(volume, records, &mut self.closed)
        {
            noted("read-step", &failure);
            self.failed = Some(format!("{failure:?}"));
            let _ = volume.close();
        }
        let _ = volume.poll_storage(now_us, out);
        // The measure command's rig holds limits once it took a bounded session, and looks at that session's window. A rig of a fixture bench holds none.
        if self.failed.is_none()
            && self.limits.is_some()
            && let Some(ended) = super::binding::window_ended(volume)
        {
            noted("serving", &ended);
            self.failed = Some(ended.to_owned());
        }
    }
}
