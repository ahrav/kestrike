//! An ordinary week of a state directory, over the soak's shared-reach store and the simulated device.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;
use crate::bind::authority_tests::{Placement, Setup};
use crate::soak::bound::{COMPLAINED, owner_lock, recorded, soak_status};
use crate::storage::volume_fixture as volume;

/// A file that takes the room of the file system `dir` stands on.
pub(crate) struct Ballast(PathBuf);

impl Ballast {
    /// Fills the file system of `dir` and gives `free` blocks of 4096 bytes back.
    pub(crate) fn leaving(dir: &Path, free: u64) -> Self {
        use std::io::Write;
        let path = dir.join("ballast");
        let mut file = fs::File::create(&path).unwrap();
        let block = [7u8; 4096];
        let mut blocks = 0u64;
        while file.write_all(&block).is_ok() {
            blocks += 1;
        }
        file.set_len(blocks.saturating_sub(free) * 4096).unwrap();
        Self(path)
    }
}

impl Drop for Ballast {
    fn drop(&mut self) {
        fs::remove_file(&self.0).unwrap();
    }
}

/// The root of the file system that a case may fill, where the run gives one.
pub(crate) fn week() -> Option<PathBuf> {
    std::env::var_os("STATE_WEEK").map(PathBuf::from)
}

pub(crate) fn remount(root: &Path, read_only: bool) {
    let path = std::ffi::CString::new(root.to_str().unwrap()).unwrap();
    let flags = libc::MS_REMOUNT | if read_only { libc::MS_RDONLY } else { 0 };
    // SAFETY: `path` is a NUL-terminated string that outlives the call, and the other pointers are null.
    let done = unsafe {
        libc::mount(
            std::ptr::null(),
            path.as_ptr(),
            std::ptr::null(),
            flags,
            std::ptr::null(),
        )
    };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
}

pub(crate) fn row(what: &str, at: &str, ended: &Ended) {
    let lines = ended.lines.join(" // ").replace('\n', " // ");
    println!("ROW|{what}|{at}|{}|{}|{lines}", ended.status, ended.word);
}

#[derive(Debug)]
pub(crate) struct Ended {
    pub(crate) status: u8,
    pub(crate) word: String,
    pub(crate) lines: Vec<String>,
}

impl Ended {
    pub(crate) fn of(ended: Result<(Option<SoakFailure>, String), String>, reach: Reach) -> Self {
        let mut lines = COMPLAINED.take().unwrap_or_default();
        let receipt = Path::new("/receipt");
        let (status, word) = match ended {
            Err(text) => {
                let (status, line) = soak_status(Err(text), receipt);
                lines.extend(line);
                (status, "refused at the open".to_owned())
            }
            Ok((failure, word)) => {
                let (status, line) =
                    soak_status(Ok(failure.map(|failure| (failure, reach))), receipt);
                lines.extend(line);
                (status, word)
            }
        };
        Self {
            status,
            word,
            lines,
        }
    }
}

/// A state directory whose own lock is given up, so each start takes it.
pub(crate) struct Host {
    pub(crate) setup: Setup,
    parked: PathBuf,
}

impl Host {
    pub(crate) fn new() -> Self {
        let mut setup = Setup::new();
        let parked = crate::scratch::own_dir(&std::env::temp_dir(), "week-parked", 0o700);
        setup.lock = OwnerLock::acquire(&parked).unwrap();
        Self { setup, parked }
    }

    pub(crate) fn state(&self) -> &Path {
        &self.setup.state
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.parked);
    }
}

/// One whole start of the soak over `state`: the owner lock, the record, the store, the attachment's record and
/// the run over the simulated device.
pub(crate) fn start(host: &Host, state: &Path, device: &Media, table: &Control) -> Ended {
    COMPLAINED.set(Some(Vec::new()));
    Ended::of(started(host, state, device, table), Reach::Shared)
}

fn started(
    host: &Host,
    state: &Path,
    device: &Media,
    table: &Control,
) -> Result<(Option<SoakFailure>, String), String> {
    let mut lock = owner_lock(&state.join("mappings"))?;
    let bound = recorded(host.setup.host(), &lock)?.nvme;
    let held = crate::soak::store::Hold::take(&lock);
    let prepared = crate::soak::store::open_held(&mut lock, held, &bound)?;
    let authority = lock.prepare_authority(host.setup.host(), &Placement);
    authority.map_err(|error| {
        let cause = crate::bind::state_file_cause(error);
        format!("attach: {error:?}\nkestrike-soak: cause: {cause}")
    })?;
    let Opened { session, label, .. } = prepared.activate()?;
    let (storage, _) = fixture();
    let arena = volume::pools_with(
        crate::storage::test_platform::TestPlatform::heap(4096),
        (16, BUFFER),
        (8, BUFFER),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        2,
    );
    let (inner, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let disk = reserving_as(inner, table, own(), 10);
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::new(Cell::new(0)),
    };
    let bounds = bounds_with(limits(), 1 << 40, 0);
    let kept = (label.as_ref()).map_or(StoreLabel::Unstated, VolumeLabel::kept);
    let taken = session.get() as u32;
    let authority = tenure(bounds, session, own(), Box::new(clock), None).store_labeled(kept);
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    soak.label = label;
    for _ in 0..600 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let ended = soak.close();
    let text = String::from_utf8(ended.receipt.clone()).unwrap();
    let line = text.lines().last().unwrap_or_default().to_owned();
    let reason = line
        .split("\"reason_code\": \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next());
    let word = format!(
        "{} at epoch {taken}, {} device writes",
        reason.unwrap_or("no reason"),
        control.accepted(Operation::Write)
    );
    Ok((ended.failure, word))
}

pub(crate) fn healthy(host: &Host, runs: usize) -> (Media, Control) {
    let (device, table) = (media(MEDIA), registry());
    for _ in 0..runs {
        let ran = start(host, host.state(), &device, &table);
        assert_eq!(ran.status, 0, "premise: a healthy run: {ran:?}");
    }
    (device, table)
}

/// The file system of the state directory has `free` blocks left at the start and room again behind it.
#[test]
fn week_full() {
    let Some(root) = week() else { return };
    for earlier in [0, 1, 2] {
        for free in 0..=8 {
            let host = Host::new();
            let (device, table) = healthy(&host, earlier);
            let what = format!("shared, full, {earlier} earlier runs");
            let ballast = Ballast::leaving(&root, free);
            let ended = start(&host, host.state(), &device, &table);
            drop(ballast);
            row(&what, &format!("{free} blocks free"), &ended);
            for again in 1..=2 {
                let ended = start(&host, host.state(), &device, &table);
                row(
                    &what,
                    &format!("{free} blocks free, room again, start {again}"),
                    &ended,
                );
            }
        }
    }
}

/// The file system is read-only at the start and writable again behind it.
#[test]
fn week_read_only() {
    let Some(root) = week() else { return };
    for earlier in [0, 1] {
        let host = Host::new();
        let (device, table) = healthy(&host, earlier);
        let what = format!("shared, read-only, {earlier} earlier runs");
        remount(&root, true);
        let ended = start(&host, host.state(), &device, &table);
        remount(&root, false);
        row(&what, "read-only", &ended);
        for again in 1..=2 {
            let ended = start(&host, host.state(), &device, &table);
            row(&what, &format!("writable again, start {again}"), &ended);
        }
    }
}

const FILES: [&str; 8] = [
    "mappings",
    "authority",
    "host.key",
    "assignment",
    "bind.lock",
    "soak-store/shard-1",
    "soak-store/watermark",
    "soak-store/label",
];

fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn put(path: &Path, bytes: &[u8], mode: u32) {
    let _ = fs::remove_file(path);
    fs::write(path, bytes).unwrap();
    set_mode(path, mode);
}

/// Each file of the directory absent, empty, cut to its half and unreadable at two starts, then as it stood.
#[test]
fn week_files() {
    for name in FILES {
        for damage in ["absent", "empty", "cut", "mode 0000"] {
            let host = Host::new();
            let (device, table) = healthy(&host, 2);
            let path = host.state().join(name);
            let (bytes, mode) = (fs::read(&path).unwrap(), mode_of(&path));
            match damage {
                "absent" => fs::remove_file(&path).unwrap(),
                "empty" => put(&path, b"", mode),
                "cut" => put(&path, &bytes[..bytes.len() / 2], mode),
                _ => set_mode(&path, 0),
            }
            let what = format!("shared, {name}, {damage}");
            for at in 1..=2 {
                let ended = start(&host, host.state(), &device, &table);
                row(&what, &format!("start {at}"), &ended);
            }
            put(&path, &bytes, mode);
            let ended = start(&host, host.state(), &device, &table);
            row(&what, "the file as it stood", &ended);
        }
    }
}

type Tree = Vec<(PathBuf, Option<Vec<u8>>, u32)>;

/// Every directory and file below `state` with its bytes and its mode.
fn copied_tree(state: &Path) -> Tree {
    let mut tree = Tree::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(state.join(&at)).unwrap() {
            let entry = entry.unwrap();
            let name = at.join(entry.file_name());
            let mode = mode_of(&entry.path());
            match entry.file_type().unwrap().is_dir() {
                true => {
                    tree.push((name.clone(), None, mode));
                    pending.push(name);
                }
                false => tree.push((name, Some(fs::read(entry.path()).unwrap()), mode)),
            }
        }
    }
    tree
}

/// Puts `tree` below `state`: into an emptied directory where `emptied` is set, else over what stands.
fn put_tree(state: &Path, tree: &Tree, emptied: bool) {
    if emptied {
        for entry in fs::read_dir(state).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => fs::remove_dir_all(&path).unwrap(),
                false => fs::remove_file(&path).unwrap(),
            }
        }
    }
    for (name, bytes, mode) in tree {
        let path = state.join(name);
        match bytes {
            None => {
                let _ = fs::create_dir(&path);
                set_mode(&path, *mode);
            }
            Some(bytes) => put(&path, bytes, *mode),
        }
    }
}

/// A copy of the whole directory put back `later` runs behind the run it was taken at.
#[test]
fn week_put_back() {
    for (taken, later) in [(1, 0), (1, 1), (1, 2), (1, 3), (2, 1), (3, 2)] {
        for emptied in [true, false] {
            let host = Host::new();
            let (device, table) = healthy(&host, taken);
            let copy = copied_tree(host.state());
            for _ in 0..later {
                assert_eq!(start(&host, host.state(), &device, &table).status, 0);
            }
            let last = copied_tree(host.state());
            put_tree(host.state(), &copy, emptied);
            let how = if emptied {
                "into an emptied directory"
            } else {
                "over what stands"
            };
            let what =
                format!("shared, copy of run {taken} put back behind {later} later runs, {how}");
            for at in 1..=later + 3 {
                let ended = start(&host, host.state(), &device, &table);
                row(&what, &format!("start {at}"), &ended);
            }
            put_tree(host.state(), &last, true);
            let ended = start(&host, host.state(), &device, &table);
            row(&what, "the last copy put back", &ended);
        }
    }
}

/// One file of an older copy put back beside the others as they stand.
#[test]
fn week_put_back_one() {
    for name in FILES {
        let host = Host::new();
        let (device, table) = healthy(&host, 1);
        let path = host.state().join(name);
        let (bytes, mode) = (fs::read(&path).unwrap(), mode_of(&path));
        for _ in 0..2 {
            assert_eq!(start(&host, host.state(), &device, &table).status, 0);
        }
        let last = copied_tree(host.state());
        put(&path, &bytes, mode);
        let what =
            format!("shared, {name} alone of the copy of run 1 put back behind 2 later runs");
        for at in 1..=3 {
            let ended = start(&host, host.state(), &device, &table);
            row(&what, &format!("start {at}"), &ended);
        }
        put_tree(host.state(), &last, true);
        let ended = start(&host, host.state(), &device, &table);
        row(&what, "the last copy put back", &ended);
    }
}

/// The mode of the directory, of the store directory and of each file, changed and set back.
#[test]
fn week_modes() {
    let changes = [("", 0o755), ("", 0o750), ("", 0o777), ("soak-store", 0o755)]
        .into_iter()
        .chain(
            FILES
                .into_iter()
                .flat_map(|name| [(name, 0o644), (name, 0o666)]),
        );
    for (name, mode) in changes {
        let host = Host::new();
        let (device, table) = healthy(&host, 1);
        let path = match name {
            "" => host.state().to_owned(),
            name => host.state().join(name),
        };
        let before = mode_of(&path);
        set_mode(&path, mode);
        let what = format!("shared, mode of {name:?} from {before:04o} to {mode:04o}");
        for at in 1..=2 {
            let ended = start(&host, host.state(), &device, &table);
            row(&what, &format!("start {at}"), &ended);
        }
        set_mode(&path, before);
        let ended = start(&host, host.state(), &device, &table);
        row(&what, "the mode as it stood", &ended);
    }
}

/// The directory under another name, with the start at the new name, at the old one and at a link.
#[test]
fn week_moved() {
    let host = Host::new();
    let (device, table) = healthy(&host, 1);
    let old = host.state().to_owned();
    let new = old.with_file_name("moved");
    let go = |at: &Path, word: &str| {
        let ended = start(&host, at, &device, &table);
        row("shared, the directory renamed", word, &ended);
    };
    fs::rename(&old, &new).unwrap();
    go(&new, "at the new path");
    go(&old, "at the old path");
    std::os::unix::fs::symlink(&new, &old).unwrap();
    go(&old, "at the old path, a link to the new one");
    fs::remove_file(&old).unwrap();
    let tree = copied_tree(&new);
    fs::DirBuilder::new().create(&old).unwrap();
    set_mode(&old, 0o700);
    put_tree(&old, &tree, true);
    go(&old, "a copy at another path");
    go(&new, "the first directory behind the copy's run");
    go(&new, "the first directory, once more");
    go(&old, "the copy behind the first directory's runs");
    fs::remove_dir_all(&new).unwrap();
}

/// The host's boot, its instance and its name change and the directory does not.
#[test]
fn week_host() {
    for (file, text, what) in [
        (
            "proc/sys/kernel/random/boot_id",
            "6f2a9a1c-0000-4000-8000-000000000002\n",
            "the boot changed",
        ),
        (
            "sys/devices/virtual/dmi/id/board_asset_tag",
            "i-0fedcba9876543210\n",
            "the instance changed",
        ),
        (
            "proc/sys/kernel/hostname",
            "another-name\n",
            "the host's name changed",
        ),
    ] {
        let host = Host::new();
        let (device, table) = healthy(&host, 1);
        let below = file.split_once('/').unwrap();
        let of = host.setup.host();
        let path = if below.0 == "proc" {
            of.proc.join(below.1)
        } else {
            of.sys.join(below.1)
        };
        let before = fs::read(&path).ok();
        fs::write(&path, text).unwrap();
        for at in 1..=2 {
            let ended = start(&host, host.state(), &device, &table);
            row(&format!("shared, {what}"), &format!("start {at}"), &ended);
        }
        match before {
            Some(before) => fs::write(&path, before).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        let ended = start(&host, host.state(), &device, &table);
        row(&format!("shared, {what}"), "as it stood", &ended);
    }
}

/// Whatever write of a start meets a full file system, the lines of the start name that cause.
#[test]
fn a_start_over_a_full_file_system_names_the_cause_at_each_of_its_writes() {
    use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
    let mut silent = Vec::new();
    for step in [RecordStep::Create, RecordStep::Write] {
        for ahead in 0..8 {
            let host = Host::new();
            let (device, table) = healthy(&host, 1);
            let mut outcomes = vec![(step, Scripted::Pass); ahead];
            outcomes.push((step, Scripted::Errno(libc::ENOSPC)));
            SCRIPT.set(Some(Script {
                outcomes,
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
            let ended = start(&host, host.state(), &device, &table);
            let left = SCRIPT.take().unwrap().outcomes;
            if !left.is_empty() {
                break;
            }
            row(
                "shared, ENOSPC scripted",
                &format!("{step:?} {}", ahead + 1),
                &ended,
            );
            if ended.status != 0 && !ended.lines.join(" ").contains("No space left on device") {
                silent.push((step, ahead + 1, ended.lines));
            }
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

/// The owner of the directory, of the store directory and of each file, changed to another user and set back. It runs
/// as root of a user namespace that maps the other user, where the run names that user.
#[test]
fn week_owners() {
    let Some(other) = std::env::var("STATE_WEEK_OTHER").ok() else {
        return;
    };
    let other: u32 = other.parse().unwrap();
    let names = ["", "soak-store"].into_iter().chain(FILES);
    for name in names {
        let host = Host::new();
        let (device, table) = healthy(&host, 1);
        let path = match name {
            "" => host.state().to_owned(),
            name => host.state().join(name),
        };
        let what = format!("shared, owner of {name:?} to another user");
        std::os::unix::fs::chown(&path, Some(other), Some(other)).unwrap();
        for at in 1..=2 {
            let ended = start(&host, host.state(), &device, &table);
            row(&what, &format!("start {at}"), &ended);
        }
        std::os::unix::fs::chown(&path, Some(0), Some(0)).unwrap();
        let ended = start(&host, host.state(), &device, &table);
        row(&what, "the owner as it stood", &ended);
    }
}

/// An assignment whose first field states the version ahead of this build's.
#[test]
fn week_earlier_assignment() {
    let host = Host::new();
    let (device, table) = healthy(&host, 1);
    let path = host.state().join("assignment");
    let (bytes, mode) = (fs::read(&path).unwrap(), mode_of(&path));
    let mut earlier = bytes.clone();
    earlier[..4].copy_from_slice(&2u32.to_le_bytes());
    put(&path, &earlier, mode);
    let ended = start(&host, host.state(), &device, &table);
    row("shared, assignment, earlier version", "start 1", &ended);
    put(&path, &bytes, mode);
    let ended = start(&host, host.state(), &device, &table);
    row("shared, assignment, earlier version", "as it stood", &ended);
}
