//! The form of `cell_form.rs` for the cell of the start commit that the baseline's executor is built from. No `mod` line names this file and no build of this tree compiles it: the recipe of that executor copies it over `cell_form.rs` when it lays the module over the start commit's tree. It holds the same functions with the same signatures as `cell_form.rs`. Three take the start commit's form of the cell's item: `guarded`, the judge's guard, `tenures`, the cell's values of a tenure, and `agreed`, which holds for every numbers over this cell, whose values hold none. A fourth, `serial_shown`, the serial the kernel shows at a sysfs attribute, states the read itself, since the start commit's cell has no item for it; both forms keep it alike, to one signature and one answer for one attribute. A fifth, `removed_as_read`, the removal of an entry as the file whose bytes were read, makes the removal from that cell's steps with a second read between the move aside and the unlink, since that cell's `remove_read` reads once. A sixth, `failed_gets`, the outcomes of a get that the module counts with a span's failed gets, lists the error alone, since that cell ends a get whose read handed off other bytes as an error. A seventh, `held_to_version`, the hold of a get's hit to the version that the get asks for, leaves `ops` as it stands, since that cell holds a read's `Done` to the version of its first chunk. Four leave out what this cell has no member for: `rig`, `bench`, `plan` and `refused_open`, which build the cell's rig and its bench of what the stand hands them, a plan of the cell's five phases and the open record of a refused open. `planned_in_flight`, the count of gets in flight that a run of the five phases took from its plan, answers none, since this cell's run states none. Four state the words of a refusal themselves, since that cell refuses an input by its variable's name alone: `refused`, `unresolved`, `path_of` and `fitted`. `device`, the cell's probe of a run's volume, compares the serial that the caller admitted itself, since that cell takes none. The type `AdmittedDevice`, what a rig answers for its device directory, is that cell's answer, the path alone. Two call no item of the cell: `scratch_base`, the base of the cases' own directories, and `scratch_checked`, the rule such a base is held to, state a rule of their own, since the start commit's crate holds neither a selection of that base nor a rule for it. A third, `membership`, the pool's one try at the capture mutex for a membership change, calls the start commit's method of the pool for that try, which settles a poisoned mutex itself and returns the guard alone. Its form of the macro `forward_located!` expands to no item. No `cfg`, feature, environment variable or line of a manifest selects a form, so both executors are built with one set of compiler flags. The rig and the bench built here are the measured run's, so a member that both cells hold is set alike in both forms.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use super::super::cell::binding::{Files, Host, OwnerLock, Recorded};
use super::super::cell::device::{Bound, Queued, Sessions, Spdk};
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::{self, Device, Reads, Steps, Tenures};
use super::super::cell::ops::{Local, Outcome};
use super::super::cell::owner::{Opened, Refused, Shape};
use super::super::cell::phases::{Plan, Ran};
use super::super::cell::record::Unjudged;
use super::super::cell::rules::{Composition, Opening};
use super::super::cell::state;
use super::stand::Taken;
use crate::storage::Storage;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::Rig;

/// The cell's guard of a judge run: `judge` runs only where `kept` says the samples file was published, and its lines stand where the reading of `clock` behind it lies inside `limit_us`. The start commit's cell takes what was kept as a `bool` and states the refusal's words itself.
pub(super) fn guarded(
    kept: bool,
    judge: impl FnOnce() -> Result<Vec<String>, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_us: u64,
) -> Result<Vec<String>, Unjudged> {
    measure::guarded(kept, judge, clock, limit_us)
}

/// The cell's values of a tenure in the state directory `state`. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read, and the start commit's cell has no member for them. `stand::tenured` reads the numbers itself, from the open descriptor of that directory it is lent, and refuses a tenure it reads none for ahead of its bind, and one whose lock holds another directory directly behind it: over this cell that hold is the only one. The numbers handed here pin nothing: the tenure is held to the directory behind the descriptor that `stand::tenured` is lent, which stands open through its comparisons.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    let _ = admitted;
    Tenures {
        state,
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// Whether `of`, the cell's values of a tenure, state the admitted directory by the numbers `admitted`. The start commit's cell holds no member for the numbers, so its values agree with every numbers: `stand::tenured` holds a tenure to the numbers it reads from the descriptor it is lent and to nothing in these values.
pub(super) fn agreed(of: &Tenures<'_>, admitted: (u64, u64)) -> bool {
    let _ = (of, admitted);
    true
}

/// `removed_as_read` returns `Ok(false)` for a missing target and `InvalidData` for an opened nonregular file. It proceeds only if the first read fits within `limit`, `own` accepts the bytes, and the entry matches the open file's device and inode. `TAKING` runs between that identity check and the move. Because `dir/name` can change in that interval, the function rechecks the moved entry's identity. The cell's `remove_read` reads once; `removed_as_read` rereads through the same descriptor and calls `Files::discard` only if the second read also qualifies. If the post-move identity check or reread fails, or the second read does not qualify, the function attempts to restore `dir/name`. A failed restore reports the rename error with the aside path. After restoring the entry and syncing `dir`, the function returns `Ok(false)` for a replacement or rejection and propagates other check or read errors. Sync and discard errors propagate directly.
pub(super) fn removed_as_read(
    dir: &Path,
    name: &str,
    limit: usize,
    own: impl Fn(&[u8]) -> bool,
) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind, Read, Seek};
    use std::os::unix::fs::OpenOptionsExt;
    let (target, flags) = (dir.join(name), libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut options = std::fs::OpenOptions::new();
    let file = match options.read(true).custom_flags(flags).open(&target) {
        Ok(file) if file.metadata()?.is_file() => file,
        Ok(_) => return Err(ErrorKind::InvalidData.into()),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let accepted = || -> std::io::Result<bool> {
        let (mut bytes, mut whole) = (Vec::new(), &file);
        whole.rewind()?;
        let bound = (limit as u64).saturating_add(1);
        whole.take(bound).read_to_end(&mut bytes)?;
        Ok(bytes.len() <= limit && own(&bytes))
    };
    if !accepted()? {
        return Ok(false);
    }
    let gone = |error: &Error| error.kind() == ErrorKind::NotFound || state::replaced(error);
    match state::installed(&target, &file) {
        Err(error) if gone(&error) => return Ok(false),
        checked => checked?,
    }
    if let Some(between) = state::TAKING.take() {
        between();
    }
    let taken = dir.join(format!("{name}.{}.aside", std::process::id()));
    match state::aside(&target, &taken) {
        Err(error) if gone(&error) => return Ok(false),
        moved => moved?,
    }
    let again = state::installed(&taken, &file).and_then(|()| accepted());
    if matches!(again, Ok(true)) {
        return Files::discard(&taken).map(|()| true);
    }
    state::aside(&taken, &target).map_err(|error| {
        let (taken, target) = (taken.display(), target.display());
        let kept = format!("{taken} keeps the entry taken from {target}: {error}");
        Error::new(error.kind(), kept)
    })?;
    state::sync_directory(dir)?;
    match again {
        Err(unread) if !state::replaced(&unread) => Err(unread),
        _ => Ok(false),
    }
}

/// The base of the cases' own directories, which this file holds beside the cell's calls since the two trees differ in it as well: the temporary directory in its canonical form where [`scratch_checked`] takes it. The start commit's crate selects no base with a second place to fall back to, so a temporary directory that the rule refuses ends the case here, with the path the rule refuses it with.
pub(super) fn scratch_base() -> PathBuf {
    let temp = std::env::temp_dir();
    scratch_checked(&temp).unwrap_or_else(|entry| {
        let (temp, entry) = (temp.display(), entry.display());
        panic!("the scratch base {temp} is refused at {entry}")
    })
}

/// The canonical form of `base` where only root and the cases' own user can rename an entry on the way to it: each directory from the root of the file system down to that form is owned by root or by that user with no write bit for its group and for others, or is sticky and root's. Where not, the error is one of three paths: the file of the kernel's overflow user, `/proc/sys/kernel/overflowuid`, where its text is not one user ID followed by one newline or names that user or root, since an owner the kernel reports by that ID could then be read as that user's or as root's; `base` as it was handed, where it has no canonical form; and otherwise the first entry, from the root of the file system down to the canonical form, that cannot be read, is no directory or that the rule refuses. The start commit's crate holds no such check, so this form makes its reads itself: the owner and the mode of each level, by which it takes a sticky directory that root owns as well, and the file of the kernel's overflow user, whose text it holds to one user ID and one newline and trims of nothing. The user is the calling thread's effective one, which the later tree's form hands its crate's rule as well. This form reads no file system type, which the later tree's rule can also ask.
pub(super) fn scratch_checked(base: &Path) -> Result<PathBuf, PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let overflow = "/proc/sys/kernel/overflowuid";
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let unmapped = std::fs::read_to_string(overflow).ok();
    let parsed = (unmapped.as_deref())
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok());
    match parsed {
        Some(id) if id != owner && id != 0 => {}
        _ => return Err(PathBuf::from(overflow)),
    }
    let canonical = std::fs::canonicalize(base).map_err(|_| base.to_owned())?;
    let chain: Vec<&Path> = canonical.ancestors().collect();
    for entry in chain.into_iter().rev() {
        let meta = std::fs::symlink_metadata(entry).map_err(|_| entry.to_owned())?;
        let private = (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if !meta.is_dir() || !(private || sticky_root) {
            return Err(entry.to_owned());
        }
    }
    Ok(canonical)
}

/// One try at the capture mutex for a membership change, with a poisoned mutex settled.
pub(super) fn membership(
    storage: &Storage<TestPlatform>,
) -> Result<MutexGuard<'_, crate::storage::recovery::Capture>, crate::storage::GateError> {
    storage.pool().capture_membership_lock()
}

/// The outcomes of a get that the module counts with a span's failed gets. The start commit's cell ends a get whose read handed off other bytes than the pattern's as an error and holds no outcome of its own for it, so this form lists the error alone, where the form for the head's cell lists that cell's outcome for such a read beside the error.
pub(super) fn failed_gets() -> &'static [Outcome] {
    &[Outcome::Error]
}

pub(super) fn held_to_version<'a, R: Rig<'a>>(ops: &mut Local<'_, '_, 'a, R>) {
    let _ = ops;
}

/// A fresh rig of the cell over what the stand hands it: `lock`, which the rig's drivers borrow shared, the values `taken` and `authorities`, the sessions drawn and not taken. It holds no registration, record, figure or stop state of an earlier rig, and it reads no stop state: `Volume::rigged` refuses a stand that an unproven stop left ahead of it. The start commit's `Spdk` attaches with constants of its cell for the tick and the engine budget and holds its volume to no bound on open writes, so it has no member for the three.
pub(super) fn rig<'a, 'l>(
    lock: &'l OwnerLock,
    taken: Taken<'a>,
    authorities: VecDeque<Result<Queued, Refused>>,
) -> Spdk<'a, 'l> {
    Spdk {
        lock,
        host: Host::system(),
        env: taken.env,
        arena: taken.arena,
        registration: None,
        authorities,
        pair: crate::storage::gate_fixture::own(),
        records: None,
        failed: None,
        closed: 0,
        serial: taken.serial,
        run: taken.run,
        cycle: taken.cycle,
        bytes: taken.bytes,
        depth: taken.depth,
        unstopped: false,
        io: None,
        started: taken.started,
        limits: None,
    }
}

/// The cell's bench of the five phases over what the stand hands it: `sessions`, which borrow the stand's owner lock exclusively and draw for the bench, the values `taken`, and the stand's stop state and I/O figures, which the bench starts from. The start commit's bench has no member for the three values that [`rig`] names.
pub(super) fn bench<'a, 'b>(
    sessions: Sessions<'b>,
    taken: Taken<'a>,
    (unstopped, io): (bool, Option<serde_json::Value>),
) -> Bound<'a, 'b> {
    Bound {
        sessions,
        env: taken.env,
        arena: taken.arena,
        serial: taken.serial,
        run: taken.run,
        cycle: taken.cycle,
        bytes: taken.bytes,
        depth: taken.depth,
        unstopped,
        io,
        started: taken.started,
    }
}

/// A plan of the cell's five phases: `population` objects at `rate` gets a second, the seconds of the steady phase, of the saturation, of the restart's span and at most of the refill, and the bounds of the clock and of the samples text. The start commit's plan has no member for a count of fills in flight.
pub(super) fn plan(
    shape: Shape,
    run: &str,
    (population, rate): (u64, u64),
    [steady_s, saturation_s, restart_span_s, refill_cap_s]: [u64; 4],
    (limit_us, samples_limit): (u64, u64),
) -> Plan {
    Plan {
        shape,
        run: run.to_owned(),
        population,
        rate,
        steady_s,
        saturation_s,
        restart_span_s,
        refill_cap_s,
        limit_us,
        samples_limit,
    }
}

/// The open record of the fixture composition for a refused open of `run` in `cycle` with the reason `code`: it names no session, no generation and no owner file. The start commit's record has no member for the physical clock's provider.
pub(super) fn refused_open((run, cycle): (&str, u64), code: &str) -> Opening {
    Opening {
        open: Opened::Refused,
        reason_code: code.to_owned(),
        generation: None,
        session: None,
        owner_file: false,
        run: run.to_owned(),
        cycle,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Fixture,
    }
}

/// The count of gets in flight that a run of the five phases took from its plan, where the cell states it: the start commit's cell states it in neither the run nor its record, so this form answers `None`.
pub(super) fn planned_in_flight(ran: &Ran) -> Option<u32> {
    let _ = ran;
    None
}

/// The refusal of the input variable `KESTRIKE_CELL_{short}` that holds `value`, by the `rule` the value breaks. The value's control characters are escaped, and of a value above 200 bytes the first 200 are shown, less a character they would cut, with the two lengths behind them. The start commit's cell refuses a variable by its name alone, so this form states the words itself, as the later tree's cell states them.
pub(super) fn refused(short: &str, value: &str, rule: &str) -> String {
    let kept = &value[..value.floor_char_boundary(200)];
    let mut shown = String::new();
    for character in kept.chars() {
        match character.is_control() {
            true => shown.extend(character.escape_default()),
            false => shown.push(character),
        }
    }
    if kept.len() < value.len() {
        shown += &format!(" (the first {} of {} bytes)", kept.len(), value.len());
    }
    format!("KESTRIKE_CELL_{short}: {shown}: {rule}")
}

/// The refusal of the state directory `state`, whose path did not resolve, by the kind of its error, in the words both forms state alike.
pub(super) fn unresolved(state: &Path, kind: std::io::ErrorKind) -> String {
    let rule = format!("a path that resolves: the read gave {kind:?}");
    refused("STATE", &state.display().to_string(), &rule)
}

/// The absolute path that the input variable `KESTRIKE_CELL_{short}` of `var` names, or the refusal of a variable that is unset, is no UTF-8 or names no absolute path, in the words both forms state alike.
pub(super) fn path_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    short: &str,
) -> Result<PathBuf, String> {
    let name = format!("KESTRIKE_CELL_{short}");
    let value = var(&name).ok_or_else(|| format!("{name} is not set"))?;
    let text = value
        .into_string()
        .map_err(|value| refused(short, &value.to_string_lossy(), "a value in UTF-8"))?;
    match Path::new(&text).is_absolute() {
        true => Ok(PathBuf::from(text)),
        false => Err(refused(short, &text, "an absolute path")),
    }
}

/// Whether a volume of `size` bytes holds a span of `bytes` with one block of 4,096 bytes behind it, as the start commit's cell reads it, or its refusal by the bytes' variable, in the words both forms state alike.
pub(super) fn fitted(bytes: u64, size: u64) -> Result<(), String> {
    let rule = format!("at least 4096 bytes below the device's size, {size} bytes");
    let fits = measure::fits(bytes, size).then_some(());
    fits.ok_or_else(|| refused("BYTES", &bytes.to_string(), &rule))
}

/// The cell's probe of the run's volume under the owner lock, held to `admitted`, the serial that the run's caller admitted where it named one: a node, or a bound volume of this boot, whose serial reads otherwise is refused, ahead of the identity record and of every bind. The start commit's cell takes no serial, so this form compares the one that the probe answers, which writes nothing. It alone of the form's functions is open beyond the module, so that every run of the hardware tests that probes a volume of the kind is held to that serial by this one comparison.
pub(crate) fn device(
    admitted: Option<&str>,
    inputs: &Inputs,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    let device = measure::device(&inputs.base(), kind, lock)?;
    match admitted.is_none_or(|serial| serial == device.serial) {
        true => Ok(device),
        false => Err(format!(
            "the volume's serial reads {:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another",
            device.serial
        )),
    }
}

/// What a rig of the start commit's cell answers for its device directory: its path alone. A rig of the module's cases names this type in the signature of its `device_dir` and hands on the answer of the cell's rig under it.
pub(super) type AdmittedDevice<'d> = &'d Path;

/// The forward of `Reads::located`, which the kind's `Reads` impl in `admission.rs` expands as its last item. The start commit's `Reads` ends at `resolved`, which the read behind its release asks for the serial's controller, so this form expands to no item.
macro_rules! forward_located {
    () => {};
}
pub(super) use forward_located;

/// `serial_shown` opens `path` with `O_NOFOLLOW` and reads from the descriptor it verifies as a regular file on the same mount as `sys`. If `sys` is a mount root, the mount must be sysfs. The two records the checks read, of `statx` and of `fstatfs`, start zeroed: a call that returns 0 and wrote nothing leaves a record whose mask names no mount id and whose type is no file system's, so the check fails and nothing unwritten is read. The attribute must contain valid UTF-8 and fit within 4,096 bytes. A failed check or I/O error yields `None`. Callers compare the serial exactly, so `serial_shown` removes one final line feed if present, then trims trailing ASCII spaces.
pub(super) fn serial_shown(sys: &Path, path: &Path) -> Option<String> {
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    /// `mount` returns the mount ID of `file` and whether `file` is the root of that mount.
    fn mount(file: &File) -> Option<(u64, bool)> {
        let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
        let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
        let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
        // SAFETY: the path is a NUL-terminated empty string and `found` is writable for one `statx` record.
        let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
        if result != 0 {
            return None;
        }
        // SAFETY: all-zero bytes are a valid `statx` record, so the zeroed record is initialized whether or not the call wrote to it.
        let found = unsafe { found.assume_init() };
        let root = libc::STATX_ATTR_MOUNT_ROOT as u64;
        let known = found.stx_mask & mask != 0 && found.stx_attributes_mask & root != 0;
        known.then_some((found.stx_mnt_id, found.stx_attributes & root != 0))
    }
    fn on_sysfs(file: &File) -> bool {
        let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
        // SAFETY: `found` is writable for one `statfs` record.
        if unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) } != 0 {
            return false;
        }
        // SAFETY: all-zero bytes are a valid `statfs` record, so the zeroed record is initialized whether or not the call wrote to it.
        let found = unsafe { found.assume_init() };
        found.f_type == libc::SYSFS_MAGIC
    }
    const LIMIT: u64 = 4096;
    let root = File::open(sys).ok()?;
    let (base, mounted) = mount(&root)?;
    if mounted && !on_sysfs(&root) {
        return None;
    }
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).custom_flags(flags).open(path).ok()?;
    if !file.metadata().ok()?.is_file() || mount(&file)?.0 != base {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let mut field = String::from_utf8(bytes).ok()?;
    if field.ends_with('\n') {
        field.pop();
    }
    field.truncate(field.trim_end_matches(' ').len());
    Some(field)
}
