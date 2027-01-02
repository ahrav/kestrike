//! A scratch host tree shaped like the kernel's sysfs, procfs and device
//! directories, and a [`Kernel`] that acts on it as the PCI core would.

#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::ffi::CString;
#[cfg(test)]
use std::fs::{self, File};
#[cfg(test)]
use std::io;
#[cfg(test)]
use std::net::Ipv4Addr;
#[cfg(test)]
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
#[cfg(test)]
use std::os::unix::ffi::OsStrExt;
#[cfg(test)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
#[cfg(test)]
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::{Command, ExitStatus, Output, Stdio};
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[cfg(test)]
use super::aside::{Unmoved, move_kept};
#[cfg(test)]
use super::binder::BindError;
#[cfg(test)]
use super::fake_disk::Disks;
#[cfg(test)]
use super::fake_links;
#[cfg(test)]
use super::fake_neighbors;
#[cfg(test)]
use super::fake_routes;
#[cfg(test)]
use super::group::VIABLE;
#[cfg(test)]
use super::host::{CHUNK, Fed, Host};
#[cfg(test)]
use super::host::{Census, Kernel, Started, one_command_a_process, run_once_finished};
#[cfg(test)]
use super::lock::{DEVICE_LOCKS, DeviceLock, OwnerLock};
#[cfg(test)]
use super::metadata::Metadata;
#[cfg(test)]
use super::replay_control;
#[cfg(test)]
use super::wc::sha256;
#[cfg(test)]
use super::wc::{WcManifest, WcModule};
#[cfg(test)]
use crate::exact_child::{self, ExactChild, Outcome};

#[cfg(test)]
pub(super) const VOLUME: &str = "vol-0123456789abcdef0";
#[cfg(test)]
pub(super) const BDF: &str = "0000:00:1f.0";
#[cfg(test)]
pub(super) const INSTANCE: &str = "i-0123456789abcdef0";
#[cfg(test)]
pub(super) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";
/// The `status` line of a process that holds every capability of Linux
/// 6.12, `CAP_SYS_PTRACE` among them, in its effective set.
#[cfg(test)]
pub(super) const TRACER: &str = "CapEff:\t000001ffffffffff\n";
/// The `ns/user` link of a process in the initial user namespace, where the
/// tests run: the running process's own.
#[cfg(test)]
pub(super) const INITIAL_USERNS: &str = "/proc/self/ns/user";
#[cfg(test)]
pub(super) const ENI: &str = "eni-0123456789abcdef0";
#[cfg(test)]
pub(super) const ENI_BDF: &str = "0000:00:06.0";
#[cfg(test)]
pub(super) const ENI_MAC: &str = "0a:11:22:33:44:55";
#[cfg(test)]
pub(super) const ENI_NETDEV: &str = "ens6";
/// The word a restoring command names the fixture ENI by: `if` and the
/// interface index [`Fixture::netdev`] gives [`ENI_BDF`].
#[cfg(test)]
const ENI_IF: &str = "if6";
/// A `proc/net/rt6_stats` the fixture's tables hold still under, in the kernel's format.
#[cfg(test)]
pub(super) const RT6_STATS: &str = "0001 0001 0000 0001 0000 0000 0000\n";
/// The entry the kernel lists at the root of an IPv6 table that holds no route to `::/0`, as one line of
/// `proc/net/ipv6_route`.
#[cfg(test)]
pub(super) const ROOT6: &str = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 \
                                00000000000000000000000000000000 ffffffff 00000001 00000000 00200200       lo\n";
/// The two header lines of `proc/net/dev`, in the kernel's format.
#[cfg(test)]
pub(super) const NET_DEV_HEADER: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n";

/// The `proc/net/dev` line of device `name` with every counter zero, in the kernel's format.
#[cfg(test)]
pub(super) fn net_dev_line(name: &str) -> String {
    format!("{name:>6}:{}\n", "       0".repeat(16))
}

/// Renames device `from` to `to` in the `proc/net/dev` listing at `listing`, as a rename does in the kernel.
#[cfg(test)]
pub(super) fn rename_listed(listing: &Path, from: &str, to: &str) {
    let text = fs::read_to_string(listing).unwrap();
    let renamed = text.replace(&net_dev_line(from), &net_dev_line(to));
    assert_ne!(renamed, text, "premise: the listing names {from}");
    fs::write(listing, renamed).unwrap();
}

/// `mountinfo` reads the first four space-separated fields of each `table`
/// line as `source directory type options` and ignores trailing fields.
/// Each line yields one `self/mountinfo` record with root `root` and mount
/// ID 20 plus the zero-based line index. The record uses `options` on both
/// sides of `-`, defaulting to `rw` when the options field is empty or
/// missing.
#[cfg(test)]
pub(crate) fn mountinfo(table: &str, root: &str) -> String {
    numbered(table, root, 20)
}

#[cfg(test)]
fn numbered(table: &str, root: &str, first: usize) -> String {
    let record = |(number, line): (usize, &str)| {
        let mut fields = line.split(' ');
        let mut field = || fields.next().unwrap_or_default();
        let (source, at, kind, options) = (field(), field(), field(), field());
        let options = if options.is_empty() { "rw" } else { options };
        let id = number + first;
        format!("{id} {id} 0:{id} {root} {at} {options} - {kind} {source} {options}\n")
    };
    table.lines().enumerate().map(record).collect()
}

#[cfg(test)]
pub(super) const RELEASE: &str = "6.1.0-wc";
#[cfg(test)]
pub(super) const SRCVERSION: &str = "4C1D2E3F4A5B6C7D8E9F0A1";
#[cfg(test)]
const MODULE: &str = "/lib/modules/6.1.0-wc/extra/vfio-pci.ko";
/// The approved kernel configuration's VFIO lines: the classic group and
/// container interface and both backends, with iommufd and the device cdev
/// unset.
#[cfg(test)]
pub(super) const CONFIG: &str = "CONFIG_VFIO=y\nCONFIG_VFIO_GROUP=y\nCONFIG_VFIO_CONTAINER=y\nCONFIG_VFIO_IOMMU_TYPE1=m\nCONFIG_VFIO_NOIOMMU=y\n# CONFIG_IOMMUFD is not set\nCONFIG_VFIO_PCI=m\n";
/// The character device every fixture VFIO group node links to, and the
/// device number sysfs reports for it.
#[cfg(test)]
const GROUP_NODE: &str = "/dev/null";
#[cfg(test)]
const GROUP_DEV: &str = "1:3";

#[cfg(test)]
pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) host: Host,
    live: Option<Live>,
}

/// Fixtures alive now, and tests that hold a descriptor whose copy in a
/// child would change what they observe: a lock's file, a listening socket,
/// a stream's end. Only a start behind this count's guard, which
/// [`spawn_quiet`] gives, waits for them; a child started any other way
/// does not. A child process shares the
/// parent's open file descriptions until it executes, so a lock file a test
/// opened stays locked by that child and the test's next lock of the file
/// would refuse; a test spawns a child only through [`spawn_quiet`], which
/// waits until none lives, and holds no fixture or test membership while it calls it.
/// A fixture made [`unlisted`](Fixture::unlisted) holds only paths and no
/// open descriptor, and stays outside this count, so its test may spawn
/// while it holds it.
pub(super) static LIVE: (Mutex<u32>, Condvar) = (Mutex::new(0), Condvar::new());

/// `ENTERED` stores each live membership's id and entering thread name, oldest membership first. For unnamed
/// threads, `ENTERED` stores `an unnamed thread`. Every access happens under the lock of [`LIVE`], so the list
/// holds one entry per counted membership.
static ENTERED: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

/// The caller holds the lock of [`LIVE`], so the names match the count the caller read.
fn entered() -> String {
    let entered = ENTERED.lock().unwrap_or_else(PoisonError::into_inner);
    let threads: Vec<&str> = entered.iter().map(|(_, thread)| thread.as_str()).collect();
    format!(
        "; the threads that entered them, oldest first: {}",
        threads.join(", ")
    )
}

/// `unshare(CLONE_FS)` gives the thread that runs `body` a private working directory, so changes
/// `body` makes to its working directory affect only its thread. After `body` returns normally, the
/// function checks that the caller's working directory matches its value before `body` ran. A panic
/// of `body` resumes on the caller.
///
/// # Panics
///
/// The function panics before running `body` if `unshare(CLONE_FS)` fails.
#[cfg(test)]
pub(crate) fn in_own_working_directory(body: impl FnOnce() + Send) {
    let shared = || std::env::current_dir().ok();
    let before = shared();
    let ran = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare` takes no memory arguments; `CLONE_FS` gives this thread its own
                // root and working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(
                    unshared,
                    0,
                    "unshare(CLONE_FS): {}",
                    io::Error::last_os_error()
                );
                body();
            })
            .join()
    });
    if let Err(panic) = ran {
        std::panic::resume_unwind(panic);
    }
    assert_eq!(shared(), before, "the caller's working directory");
}

/// The membership in [`LIVE`] of a fixture, or of a test that holds a lock's file, a listening socket or a stream's
/// end. [`Live::enter`] is its one constructor, so each value's drop ends a membership that `enter` began. The
/// value holds the id of its entry in [`ENTERED`].
#[must_use = "the membership ends when the value drops"]
#[cfg(test)]
pub(crate) struct Live(u64);

#[cfg(test)]
impl Live {
    pub(crate) fn enter() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        observed(Edge::Start);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("an unnamed thread").to_owned();
        let mut live = LIVE.0.lock().unwrap_or_else(PoisonError::into_inner);
        *live += 1;
        ENTERED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, name));
        Self(id)
    }
}

#[cfg(test)]
impl Drop for Live {
    fn drop(&mut self) {
        observed(Edge::End);
        let mut live = LIVE.0.lock().unwrap_or_else(PoisonError::into_inner);
        *live -= 1;
        ENTERED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _)| *id != self.0);
        drop(live);
        LIVE.1.notify_all();
    }
}

/// The calling thread's [`EDGES`] observer receives an `Edge` before the [`LIVE`] count changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Edge {
    Start,
    End,
}

#[cfg(test)]
type Observer = Box<dyn FnMut(Edge)>;

#[cfg(test)]
thread_local! {
    /// Taking the observer from `EDGES` prevents nested membership transitions from reentering that observer.
    pub(crate) static EDGES: Cell<Option<Observer>> = const { Cell::new(None) };
}

#[cfg(test)]
fn observed(edge: Edge) {
    let Ok(Some(mut observer)) = EDGES.try_with(Cell::take) else {
        return;
    };
    observer(edge);
    EDGES.set(Some(observer));
}

/// `memberships` returns the count of memberships in [`LIVE`] at the call. When a case holds every membership in
/// [`LIVE`], as in a one-case child, the count is that case's own.
#[cfg(test)]
pub(crate) fn memberships() -> u32 {
    *LIVE.0.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Holds off new fixture and test memberships, once none lives, for the guard's life.
/// [`spawn_quiet`] calls [`quiet_within`] with [`QUIET`] and the process-wide [`EXPIRED`] latch.
pub(crate) fn spawn_quiet() -> MutexGuard<'static, u32> {
    quiet_within(QUIET, &EXPIRED)
}

pub(super) static EXPIRED: AtomicBool = AtomicBool::new(false);

/// How long [`spawn_quiet`] waits for the last membership of [`LIVE`] to
/// end.
pub(super) const QUIET: Duration = Duration::from_secs(300);

/// Returns the guard of [`LIVE`] once its count is zero, waiting at most
/// `bound` from the call's entry into the wait with the lock held. If the count remains above zero at the
/// bound, the call sets `expired`, drops the guard and panics with the count, the bound and the name of the
/// thread that entered each live membership, oldest first.
/// A call that enters while `expired` is set and finds the count above zero panics at once and names the earlier
/// expiry and the entering threads of the memberships live at its check. A call that finds `expired` unset waits
/// up to its own bound and returns the guard if the count reaches zero. A
/// call that finds the count at zero clears `expired` and returns the
/// guard, and the next call that finds live memberships waits up to its
/// `bound`. The panic leaves the count unchanged.
///
/// A panic under the guard poisons the lock. `quiet_within` recovers the guard from each poison error: a call
/// that reads `expired` as unset continues waiting after poison recovery until the count reaches zero or
/// `bound` elapses. The lock stays poisoned, so each subsequent caller recovers the guard from the poison
/// error.
///
/// `quiet_within` uses one deadline for all condition-variable waits: wait start plus `bound`. After a wake,
/// `quiet_within` can reacquire the lock past the deadline. If the count is then zero, `quiet_within` returns
/// the guard.
pub(super) fn quiet_within(bound: Duration, expired: &AtomicBool) -> MutexGuard<'static, u32> {
    quiet_noting(bound, expired, || ())
}

/// [`quiet_within`], calling `waiting` with the lock of [`LIVE`] held each
/// time the wait finds the count above zero. The first call follows the read
/// of `expired` as unset and precedes the wait's first release of the lock.
/// A call that reads `expired` as set and finds the count above zero calls `waiting` once, with the lock held, ahead
/// of its panic.
pub(crate) fn quiet_noting(
    bound: Duration,
    expired: &AtomicBool,
    mut waiting: impl FnMut(),
) -> MutexGuard<'static, u32> {
    let mut live = LIVE.0.lock().unwrap_or_else(PoisonError::into_inner);
    let latched = expired.load(Ordering::Relaxed);
    if latched {
        if *live > 0 {
            waiting();
        }
    } else {
        let entered = Instant::now();
        while *live > 0 {
            waiting();
            let Some(left) = bound.checked_sub(entered.elapsed()) else {
                break;
            };
            live = LIVE
                .1
                .wait_timeout(live, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    if *live == 0 {
        expired.store(false, Ordering::Relaxed);
        return live;
    }
    expired.store(true, Ordering::Relaxed);
    let count = *live;
    let entered = entered();
    drop(live);
    if latched {
        panic!(
            "{count} memberships live and an earlier wait of this process expired: this call did not wait{entered}"
        )
    }
    panic!(
        "{count} memberships live after {bound:?}: a fixture or a test that holds a membership stays live{entered}"
    )
}

/// Runs `command` to its end with no standard input and returns its captured
/// output. The child starts through [`spawn_quiet`]: until it executes it
/// shares this process's open files, and a lock file another test holds
/// would stay locked by it.
#[cfg(test)]
pub(crate) fn output_quiet(command: &mut Command) -> io::Result<Output> {
    let quiet = spawn_quiet();
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    drop(quiet);
    child?.wait_with_output()
}

/// Runs `command` to its end with the standard streams it names, this
/// process's own where it names none, and returns its exit status. The child
/// starts through [`spawn_quiet`], as [`output_quiet`]'s does. The guard
/// ends once the child has executed, so a long run holds off no fixture or test membership.
#[cfg(test)]
pub(crate) fn status_quiet(command: &mut Command) -> io::Result<ExitStatus> {
    let quiet = spawn_quiet();
    let child = command.spawn();
    drop(quiet);
    child?.wait()
}

/// The bind module's copy of the stand-in writer of the measurement cell's binding cases, for the case
/// that forks a copy of the process beside the writer. The function's text is that of
/// `storage/device/spdk/hardware_tests/cell/binding_tests/stand_in.rs`, whose comment states what the
/// call does, what the caller owes and when it panics. The cell's cases cannot call this copy: the
/// cell's directory also builds in the start commit's tree (`cell/start-commit-recipe.md`), whose bind
/// module holds no such writer, and no code of that directory compiled there names an item of the bind
/// module outside `cell/binding.rs`.
/// `the_fixture_module_s_stand_in_writer_has_the_text_of_the_cell_s` holds the two texts equal.
#[cfg(test)]
pub(super) fn written_by_a_child(
    path: &std::path::Path,
    text: &str,
    run: impl FnOnce(&mut std::process::Command) -> std::io::Result<std::process::Output>,
) {
    let staged = path.with_added_extension("staged");
    let mut writer = std::process::Command::new("/bin/sh");
    writer
        .args(["-c", r#"set -C; printf %s "$1" > "$2""#, "sh", text])
        .arg(&staged)
        .env_clear();
    let ended = run(&mut writer)
        .unwrap_or_else(|error| panic!("the writer of {}: {error}", path.display()));
    assert!(
        ended.status.success(),
        "the writer of {} ended with {}: {}",
        path.display(),
        ended.status,
        String::from_utf8_lossy(&ended.stderr)
    );
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&staged, mode).unwrap();
    std::fs::rename(&staged, path).unwrap();
}

/// Writes `text` to `path` as a file of mode 0755 through [`written_by_a_child`], whose child
/// [`output_quiet`] starts. `beside` runs ahead of that start, so what it leaves lives beside the
/// child from the child's start to its end.
///
/// `output_quiet` takes the spawn guard itself. The caller therefore holds no guard of
/// [`spawn_quiet`], which its thread would take a second time without return, and neither the caller
/// nor what `beside` leaves holds a membership of [`LIVE`], which the start would wait out to its
/// bound and then panic.
///
/// # Panics
///
/// As [`written_by_a_child`] does.
#[cfg(test)]
pub(crate) fn executable_beside(path: &Path, text: &str, beside: impl FnOnce()) {
    written_by_a_child(path, text, |writer| {
        beside();
        output_quiet(writer)
    });
}

/// `KESTRIKE_REPLAY_TOOLS` selects the tools binary for replay. When unset, the command uses
/// `scripts/tool.sh`.
#[cfg(test)]
pub(crate) fn tools(tool: &str) -> Command {
    tools_from(std::env::var_os("KESTRIKE_REPLAY_TOOLS"), tool)
}

/// An override binary must accept the canonical checkout root as its first argument and the tool
/// name as its second.
#[cfg(test)]
pub(super) fn tools_from(binary: Option<std::ffi::OsString>, tool: &str) -> Command {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = match binary {
        Some(binary) => {
            let top =
                fs::canonicalize(&top).unwrap_or_else(|error| panic!("{}: {error}", top.display()));
            let binary = std::path::absolute(&binary)
                .unwrap_or_else(|error| panic!("{}: {error}", Path::new(&binary).display()));
            let mut command = Command::new(binary);
            command.arg(top);
            command
        }
        None => {
            let mut command = Command::new("bash");
            command.arg(top.join("scripts/tool.sh"));
            command
        }
    };
    command.arg(tool);
    command
}

/// Resolves `output` against the caller's working directory before the writer changes directory.
#[cfg(test)]
pub(crate) fn replay_tool(tool: &str, args: &[&str], output: &Path) -> Command {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = tools(tool);
    command
        .current_dir(top)
        .args(args)
        .args(["--quint", "quint"])
        .arg("--output")
        .arg(std::path::absolute(output).unwrap());
    command
}

/// `ReplayScratch` owns a private scratch directory and removes it on drop.
#[cfg(test)]
pub(crate) struct ReplayScratch(PathBuf);

#[cfg(test)]
impl ReplayScratch {
    pub(crate) fn create(base: &Path, name: &str) -> Self {
        Self(crate::scratch::own_dir(
            base,
            &format!("{name}-replay"),
            0o700,
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn tool(name: &str, tool: &str, args: &[&str]) -> Self {
        let scratch = Self::create(&temp_base(), name);
        let status = status_quiet(&mut replay_tool(tool, args, scratch.path())).unwrap();
        assert!(status.success(), "trace generation completed");
        scratch
    }

    pub(crate) fn trace(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(format!("{name}.itf.json"))).unwrap()
    }
}

#[cfg(test)]
impl Drop for ReplayScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.path());
    }
}

/// `with_non_utf8_base` gives `run` a private base containing a non-UTF-8 component and removes it on return or unwind.
#[cfg(test)]
pub(crate) fn with_non_utf8_base(run: impl FnOnce(&Path)) {
    use std::ffi::OsStr;
    use std::os::unix::fs::DirBuilderExt;

    let root = ReplayScratch::create(&temp_base(), "bind-paths");
    let base = root.path().join(OsStr::from_bytes(b"base-\xff"));
    fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
    run(&base);
    fs::remove_dir_all(root.path()).unwrap();
}

/// `temp_base` uses the path selected by [`disk_base_on`] on success and the original scratch base on error.
#[cfg(test)]
pub(crate) fn temp_base() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = crate::scratch::temp_base(euid());
    disk_base_on(base, home.as_deref(), &super::local_fs::type_of).unwrap_or_else(|(base, _)| base)
}

/// The mount point of the mount that `dir` stands on, where that mount carries the option `noexec`, and `None`
/// where it carries none. The kernel starts no file of a `noexec` mount, whoever wrote the file and whatever its
/// mode. A case that starts a file it wrote under `dir` therefore asks this first and ends through [`not_run`]
/// with a line that names the mount: there a refused start says nothing of the file or of its writer.
///
/// The mount is the one whose ID `statx` reports for `dir`, and its point and options are the fifth and sixth
/// fields of that ID's line in the calling thread's `mountinfo`.
///
/// # Panics
///
/// If `dir` cannot be opened, `statx` reports no mount ID for it, or the thread's `mountinfo` cannot be read or
/// holds no line of that ID.
#[cfg(test)]
pub(crate) fn noexec_mount(dir: &Path) -> Option<String> {
    use std::os::fd::AsFd;
    const PREMISE: &str =
        "premise: /proc/thread-self/mountinfo holds a line of the mount ID statx reports";
    let held = File::open(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
    let id = crate::scratch::mount_of(held.as_fd()).expect(PREMISE);
    let table = fs::read_to_string("/proc/thread-self/mountinfo").expect(PREMISE);
    let line = (table.lines())
        .find(|line| {
            let first = line.split(' ').next();
            first.is_some_and(|first| first.parse() == Ok(id))
        })
        .expect(PREMISE);
    let mut fields = line.split(' ');
    let (point, options) = (fields.nth(4).expect(PREMISE), fields.next().expect(PREMISE));
    (options.split(',').any(|option| option == "noexec")).then(|| point.to_owned())
}

/// State-directory tests use [`disk_base`] because the state-directory checks reject tmpfs and ramfs.
#[cfg(test)]
pub(crate) fn disk_temp_base() -> PathBuf {
    disk_base(crate::scratch::temp_base(euid()))
}

/// `owner_dir` creates `path` with each missing parent and leaves `path` at mode 0755 under every umask.
#[cfg(test)]
pub(crate) fn owner_dir(path: impl AsRef<Path>) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let path = path.as_ref();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// `record_at` writes `bytes` as the whole content of `path` and leaves the file at mode 0600 under every umask.
#[cfg(test)]
pub(crate) fn record_at(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes.as_ref())
}

/// `disk_base` returns `base` when its filesystem type is known and differs from both tmpfs and ramfs. Otherwise,
/// `disk_base` prepares `$HOME/.tmp/kestrike-disk-scratch` and returns that directory's canonical path.
///
/// # Panics
///
/// When `base` requires a fallback, `disk_base` panics if `HOME` is unset or relative, `prepare_state_dir` or the
/// canonicalization fails, or the fallback's filesystem type is unknown, tmpfs or ramfs.
#[cfg(test)]
pub(crate) fn disk_base(base: PathBuf) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    disk_base_on(base, home.as_deref(), &super::local_fs::type_of).unwrap_or_else(
        |(base, fallback)| {
            panic!(
                "the state-directory cases need a scratch base on a file system other than tmpfs and ramfs: {} \
                 and {fallback:?} meet none",
                base.display()
            )
        },
    )
}

/// # Errors
///
/// On error, `disk_base_on` returns the original `base` paired with `Some(fallback)` for an absolute `home` and
/// `None` otherwise.
#[cfg(test)]
pub(super) fn disk_base_on(
    base: PathBuf,
    home: Option<&Path>,
    read_type: crate::scratch::ReadType<'_>,
) -> Result<PathBuf, (PathBuf, Option<PathBuf>)> {
    use std::os::fd::AsFd;
    let durable = |base: &Path| {
        let kind = File::open(base).and_then(|held| read_type(held.as_fd()));
        kind.is_ok_and(|kind| !super::authority::tmpfs_or_ramfs(kind))
    };
    if durable(&base) {
        return Ok(base);
    }
    let fallback = home
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".tmp/kestrike-disk-scratch"));
    let made = fallback.as_deref().and_then(|fallback| {
        super::prepare_state_dir(fallback, euid()).ok()?;
        let resolved = fs::canonicalize(fallback).ok()?;
        durable(&resolved).then_some(resolved)
    });
    made.ok_or((base, fallback))
}

#[cfg(test)]
pub(crate) fn euid() -> u32 {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    unsafe { libc::geteuid() }
}

#[cfg(test)]
pub(crate) fn assert_exited_children_wait() {
    // SAFETY: all-zero bytes are a valid `sigaction`, and a null new action makes the call only store the current
    // one in `current`.
    let current = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current),
            0
        );
        current
    };
    let ignored = current.sa_sigaction == libc::SIG_IGN;
    let unwaited = current.sa_flags & libc::SA_NOCLDWAIT != 0;
    assert!(
        !ignored && !unwaited,
        "premise: an exited child stays until this process waits; SIGCHLD reads ignored {ignored}, SA_NOCLDWAIT {unwaited}"
    );
}

/// The first call selects the fixture root; later calls reuse that path.
#[cfg(test)]
pub(crate) fn tmpfs_or_temp_dir() -> PathBuf {
    static BASE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BASE.get_or_init(|| tmpfs_or(Path::new("/dev/shm"), temp_base))
        .clone()
}

#[cfg(test)]
pub(super) fn tmpfs_or(shm: &Path, fallback: fn() -> PathBuf) -> PathBuf {
    match crate::scratch::checked(shm, euid()) {
        Ok(base) if on_writable_tmpfs(&base) => base,
        _ => fallback(),
    }
}

#[cfg(test)]
pub(crate) fn on_writable_tmpfs(dir: &Path) -> bool {
    tmpfs_probe(dir, system_statfs, effective_access)
}

#[cfg(test)]
type Statfs = fn(&std::ffi::CStr, &mut libc::statfs) -> libc::c_int;

#[cfg(test)]
fn system_statfs(path: &std::ffi::CStr, found: &mut libc::statfs) -> libc::c_int {
    // SAFETY: `path` is NUL-terminated and `found` is writable for one `statfs` record.
    unsafe { libc::statfs(path.as_ptr(), found) }
}

/// `effective_access` asks the kernel through `faccessat2` whether the
/// effective user and groups, which `mkdir` uses, may write and search the
/// directory at `path`. A kernel or sandbox that blocks or lacks the syscall
/// answers `ENOSYS` or `EPERM`, and `effective_access` returns `false`.
#[cfg(test)]
fn effective_access(path: &std::ffi::CStr) -> bool {
    use super::tool::{Word, raw};
    // SAFETY: the number selects `faccessat2(dirfd, pathname, mode, flags)`, which reads the
    // NUL-terminated `path`, which outlives the call, writes no memory of the caller and keeps no
    // pointer. `faccessat2` reads four arguments, and entry observers see zeros in slots five
    // and six.
    let answered = unsafe {
        raw(
            libc::SYS_faccessat2,
            [
                Word::from(libc::AT_FDCWD),
                path.as_ptr().expose_provenance() as Word,
                Word::from(libc::W_OK | libc::X_OK),
                Word::from(libc::AT_EACCESS),
                0,
                0,
            ],
        )
    };
    answered == 0
}

/// A `statfs` that returns `0` and writes nothing leaves the zeroed record's
/// type at `0`, which differs from `TMPFS_MAGIC`.
#[cfg(test)]
fn tmpfs_probe(dir: &Path, statfs: Statfs, access: fn(&std::ffi::CStr) -> bool) -> bool {
    let Ok(path) = CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `statfs` holds integers alone, so the zeroed record is initialized.
    let mut found = unsafe { std::mem::MaybeUninit::<libc::statfs>::zeroed().assume_init() };
    if statfs(&path, &mut found) != 0 || found.f_type != libc::TMPFS_MAGIC {
        return false;
    }
    if !fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    access(&path)
}

#[cfg(test)]
impl Fixture {
    /// An instance with the volume's controller `nvme1` at [`BDF`] on `nvme`,
    /// one namespace of `sector`-byte sectors, beside the boot volume `nvme0`,
    /// `vfio-pci` loaded and VFIO in no-IOMMU mode.
    pub(super) fn new(sector: u32) -> Self {
        Self::under(&temp_base(), sector)
    }

    pub(super) fn watched(sector: u32) -> Self {
        if let Err(refused) = super::changes::Changes::new() {
            panic!("{}", inotify_premise(refused));
        }
        let mut fixture = Self::new(sector);
        fixture.host.unwatched = false;
        fixture
    }

    /// [`new`](Self::new) with the fixture's tree under `base`, for a test
    /// whose premise depends on the filesystem that holds the tree.
    pub(super) fn under(base: &Path, sector: u32) -> Self {
        let root = crate::scratch::own_dir(base, "bind-fixture", 0o700);
        let host = host_at(&root);
        let fixture = Self {
            root,
            host,
            live: Some(Live::enter()),
        };
        for dir in [
            "sys/class/iommu",
            "sys/bus/pci/drivers/nvme",
            "sys/bus/pci/drivers/ena",
            "sys/bus/pci/drivers/vfio-pci",
            "dev/vfio",
            "proc/self",
            "proc/sys/kernel/random",
        ] {
            fs::create_dir_all(fixture.root.join(dir)).unwrap();
        }
        owner_dir(fixture.state_dir()).unwrap();
        fixture.file(
            "sys/module/vfio/parameters/enable_unsafe_noiommu_mode",
            "Y\n",
        );
        fixture.file(
            "sys/devices/virtual/dmi/id/board_asset_tag",
            &format!("{INSTANCE}\n"),
        );
        fixture.file("proc/sys/kernel/random/boot_id", &format!("{BOOT}\n"));
        // procfs links `thread-self` to the calling thread's directory. The
        // fixture uses the process's status and mount table for the calling
        // thread.
        symlink("self", fixture.host.proc.join("thread-self")).unwrap();
        // procfs links `net` to the leader's `self/net`.
        symlink("self/net", fixture.host.proc.join("net")).unwrap();
        fixture.mounts("/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        fixture.root_mount(Some(20));
        fixture.file("proc/filesystems", "nodev\tsysfs\nnodev\tproc\n\txfs\n");
        fs::create_dir_all(fixture.host.proc.join("self/ns")).unwrap();
        symlink(INITIAL_USERNS, fixture.host.proc.join("self/ns/user")).unwrap();
        fixture.file("proc/self/ns/net", "");
        fixture.file("proc/swaps", "Filename Type Size Used Priority\n");
        fixture.file("proc/uptime", "100.00 400.00\n");
        fixture.file("proc/stat", "processes 1\n");
        fixture.file("proc/self/status", &format!("Name:\ttest\n{TRACER}"));
        fixture.file("sys/kernel/uevent_seqnum", "7065\n");
        fixture.file("proc/kallsyms", "ffffffff81000000 T _stext\n");
        fixture.file("proc/thread-self/net/rt6_stats", RT6_STATS);
        fixture.file("proc/sys/net/ipv6/conf/default/disable_ipv6", "0\n");
        fixture.file("proc/thread-self/net/dev", NET_DEV_HEADER);
        fixture.controller("nvme0", "0000:00:04.0", "vol0aaaaaaaaaaaaaaaaa", sector);
        fixture.partition("nvme0n1", "nvme0n1p1");
        fixture.controller("nvme1", BDF, "vol0123456789abcdef0", sector);
        fixture.file("proc/sys/kernel/osrelease", &format!("{RELEASE}\n"));
        fixture.file(&format!("boot/config-{RELEASE}"), CONFIG);
        fixture.file(
            &MODULE[1..],
            &format!("\x7fELF write-combining vfio-pci\0srcversion={SRCVERSION}\0depends=vfio\0"),
        );
        fixture.file("sys/module/vfio_pci/srcversion", &format!("{SRCVERSION}\n"));
        fixture.file("sys/module/vfio_pci/initstate", "live\n");
        fixture.netdev("ens5", "0000:00:05.0", "0a:00:00:00:00:01", 0x1003);
        fixture.netdev(ENI_NETDEV, ENI_BDF, ENI_MAC, 0x1003);
        fixture.file(
            &format!("neigh/{ENI_NETDEV}"),
            &format!(
                "{}{}",
                neighbor_entry("10.0.1.9", Some("0a:00:00:00:01:09"), "REACHABLE"),
                neighbor_entry("10.0.1.1", Some("0a:00:00:00:01:01"), "REACHABLE")
            ),
        );
        fixture.file(
            "proc/thread-self/net/route",
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\nens5\t00000000\t0100000A\t0003\t0\t0\t0\t00000000\t0\t0\t0\nens6\t0001000A\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\n",
        );
        fixture
    }

    /// Adds `line` to the neighbor entries of `netdev`: one entry's JSON
    /// object and a newline, as [`neighbor_entry`] renders it.
    pub(super) fn neighbor(&self, netdev: &str, line: &str) {
        let path = self.root.join("neigh").join(netdev);
        let table = neighbor_table(&path).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{table}{line}")).unwrap();
    }

    /// A network device `name` of function `bdf` on `ena` with an ENA PCI
    /// ID, MAC `mac` and interface flags `flags`. Its interface index is the
    /// function's PCI device number, so `0000:00:06.0` is `if6`.
    pub(super) fn netdev(&self, name: &str, bdf: &str, mac: &str, flags: u32) {
        let slot = bdf
            .rsplit(':')
            .next()
            .and_then(|slot| slot.split('.').next());
        let index = u32::from_str_radix(slot.expect("a PCI address"), 16).unwrap();
        self.file(
            &format!("sys/class/net/{name}/ifindex"),
            &format!("{index}\n"),
        );
        let pci = self.host.pci(bdf);
        self.file(&format!("sys/bus/pci/devices/{bdf}/vendor"), "0x1d0f\n");
        self.file(&format!("sys/bus/pci/devices/{bdf}/device"), "0xec20\n");
        self.file(
            &format!("sys/bus/pci/devices/{bdf}/driver_override"),
            "(null)\n",
        );
        self.group(bdf);
        symlink(
            self.host.sys.join("bus/pci/drivers/ena"),
            pci.join("driver"),
        )
        .unwrap();
        let net = format!("sys/class/net/{name}");
        self.file(&format!("{net}/address"), &format!("{mac}\n"));
        self.file(&format!("{net}/flags"), &format!("0x{flags:x}\n"));
        self.file(&format!("{net}/mtu"), "9001\n");
        self.file(&format!("{net}/addr_assign_type"), "0\n");
        symlink(&pci, self.root.join(&net).join("device")).unwrap();
        self.live_netdev(name);
    }

    /// Adds `name` to `proc/net/dev`, the kernel's listing of devices by their current names.
    pub(super) fn live_netdev(&self, name: &str) {
        let path = self.host.proc.join("thread-self/net/dev");
        let listing = fs::read_to_string(&path).unwrap_or_else(|_| NET_DEV_HEADER.to_owned());
        fs::write(path, format!("{listing}{}", net_dev_line(name))).unwrap();
    }

    /// The manifest approving the kernel and module of the fixture host `host`.
    pub(super) fn manifest_of(host: &Host) -> WcManifest {
        let digest = |relative: &str| sha256(&fs::read(host.root.join(relative)).unwrap());
        WcManifest {
            kernel: RELEASE.to_owned(),
            config_sha256: digest(&format!("boot/config-{RELEASE}")),
            patch: "wc-1".to_owned(),
            modules: vec![WcModule {
                name: "vfio_pci".to_owned(),
                file: MODULE.into(),
                sha256: digest(&MODULE[1..]),
                srcversion: SRCVERSION.to_owned(),
            }],
        }
    }

    /// Places `bdf` alone in IOMMU group [`group_of`]`(bdf)`, linked as sysfs links it.
    pub(super) fn group(&self, bdf: &str) {
        let group = self
            .host
            .sys
            .join(format!("kernel/iommu_groups/{}", group_of(bdf)));
        fs::create_dir_all(group.join("devices")).unwrap();
        fs::write(group.join("devices").join(bdf), "").unwrap();
        symlink(&group, self.host.pci(bdf).join("iommu_group")).unwrap();
    }

    /// Writes `text` as the file `relative` of the fixture's tree, behind
    /// [`routed6`](Self::routed6) for that path.
    pub(super) fn file(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        self.routed6(&path);
        fs::write(path, text).unwrap();
    }

    /// A kernel that holds an IPv6 address table holds an IPv6 route table
    /// beside it. Where `path` is an `if_inet6` a case is about to write
    /// and no `ipv6_route` stands beside it, the fixture writes the route
    /// table of a namespace with no IPv6 route there, the root entries of
    /// its main and its local table ([`ROOT6`]). A case that needs a host
    /// whose route table cannot be read removes it behind its write.
    pub(super) fn routed6(&self, path: &Path) {
        let routes = path.with_file_name("ipv6_route");
        if path.ends_with("net/if_inet6") && !routes.exists() {
            fs::write(routes, ROOT6.repeat(2)).unwrap();
        }
    }

    /// `mounts` accepts the same table format as [`mountinfo`] and writes
    /// the records to the fixture's `proc/thread-self/mountinfo` with `/` as each
    /// mount root.
    pub(super) fn mounts(&self, table: &str) {
        self.rooted_mounts(&[(table, "/")]);
    }

    /// `rooted_mounts` writes the fixture's `proc/thread-self/mountinfo` from
    /// `parts` in their order, each table's lines as records whose root is
    /// the part's root.
    pub(super) fn rooted_mounts(&self, parts: &[(&str, &str)]) {
        let mut records = String::new();
        for &(table, root) in parts {
            records.push_str(&numbered(table, root, 20 + records.lines().count()));
        }
        self.table(&records);
    }

    pub(super) fn root_mount(&self, id: Option<u64>) {
        let path = self.host.proc.join(super::identity::PLANTED_ROOT);
        match id {
            Some(id) => fs::write(path, format!("pos:\t0\nflags:\t012100000\nmnt_id:\t{id}\n")),
            None => fs::remove_file(path),
        }
        .unwrap();
    }

    /// Each `.mount-id` models the configfs mount visible to path lookup: a
    /// configfs record shadows its configfs ancestors at the same mount
    /// point; among the rest, the last record is the visible one.
    pub(super) fn table(&self, records: &str) {
        use super::identity::{beneath_root, unescaped};
        self.file("proc/thread-self/mountinfo", records);
        let mounts: Vec<_> = super::identity::records(records).flatten().collect();
        let parent = |id: u64| {
            let found = mounts.iter().find(|mount| mount.id == id)?;
            (found.parent != id).then_some(found.parent)
        };
        let above = |upper: u64, lower: u64| {
            let mut at = parent(upper);
            for _step in 0..mounts.len() {
                match at {
                    Some(id) if id == lower => return true,
                    Some(id) => at = parent(id),
                    None => break,
                }
            }
            false
        };
        let planted = |kind: &str| matches!(kind, "configfs" | "sysfs");
        for mount in mounts.iter().filter(|mount| planted(mount.kind)) {
            let at = unescaped(mount.at).filter(|at| beneath_root(at).is_some());
            let under = mounts.iter().any(|other| {
                other.kind == mount.kind
                    && unescaped(other.at) == unescaped(mount.at)
                    && above(other.id, mount.id)
            });
            if let Some(at) = at.filter(|_| !under) {
                let dir = self.host.under_root(&at);
                if fs::create_dir_all(&dir).is_ok() {
                    fs::write(dir.join(".mount-id"), format!("{}\n", mount.id)).unwrap();
                }
            }
        }
    }

    /// Loop device `name` configured over the file at absolute host path
    /// `backing`: its `backing_file` names `backing`, and its node is a hard
    /// link of that file, which stands in for the kernel's record of the
    /// backing file.
    pub(super) fn loop_device(&self, name: &str, backing: &str) {
        self.file(
            &format!("sys/block/{name}/loop/backing_file"),
            &format!("{backing}\n"),
        );
        fs::hard_link(
            self.host.under_root(Path::new(backing)),
            self.host.dev.join(name),
        )
        .unwrap();
    }

    /// An NVMe controller with its node, one namespace `<name>n1` and its PCI device on `nvme`.
    pub(super) fn controller(&self, name: &str, bdf: &str, serial: &str, sector: u32) {
        let pci = self.host.pci(bdf);
        self.file(&format!("sys/bus/pci/devices/{bdf}/vendor"), "0x1d0f\n");
        self.file(&format!("sys/bus/pci/devices/{bdf}/device"), "0x8061\n");
        self.file(
            &format!("sys/bus/pci/devices/{bdf}/driver_override"),
            "(null)\n",
        );
        self.group(bdf);
        symlink(
            self.host.sys.join("bus/pci/drivers/nvme"),
            pci.join("driver"),
        )
        .unwrap();
        let class = self.host.sys.join("class/nvme").join(name);
        self.file(
            &format!("sys/class/nvme/{name}/serial"),
            &format!("{serial:<20}\n"),
        );
        self.file(
            &format!("sys/class/nvme/{name}/model"),
            "Amazon Elastic Block Store              \n",
        );
        symlink(&pci, class.join("device")).unwrap();
        // The controller's character device number, as sysfs states it.
        self.file(&format!("sys/class/nvme/{name}/dev"), "241:0\n");
        let ns = format!("sys/class/nvme/{name}/{name}n1");
        self.file(&format!("{ns}/nsid"), "1\n");
        self.file(&format!("{ns}/size"), &format!("{}\n", (64u64 << 30) / 512));
        self.file(
            &format!("{ns}/queue/logical_block_size"),
            &format!("{sector}\n"),
        );
        fs::create_dir_all(
            self.host
                .sys
                .join("block")
                .join(format!("{name}n1/holders")),
        )
        .unwrap();
        let node = self.host.dev.join(format!("{name}n1"));
        fs::write(&node, "").unwrap();
        fs::write(self.host.dev.join(name), "").unwrap();
        self.number(&format!("{name}n1"), &node);
    }

    /// Plants the filesystem device of regular file `node` as the sysfs
    /// device number of block device `name`, the identity the fixture host's
    /// claim compares a regular-file node against.
    fn number(&self, name: &str, node: &Path) {
        let device = fs::metadata(node).unwrap().dev();
        self.file(
            &format!("sys/class/block/{name}/dev"),
            &format!("{}:{}\n", libc::major(device), libc::minor(device)),
        );
    }

    pub(super) fn partition(&self, namespace: &str, partition: &str) {
        fs::create_dir_all(
            self.host
                .sys
                .join("block")
                .join(namespace)
                .join(partition)
                .join("holders"),
        )
        .unwrap();
        fs::write(self.host.dev.join(partition), "").unwrap();
    }

    /// A VFIO group file the kernel refuses to open, as it does while a
    /// process holds the group or one of its devices; a directory stands in,
    /// which [`FakeKernel::open_group`] refuses with `EBUSY`.
    pub(super) fn hold(&self, group_file: &Path) {
        let _ = fs::remove_file(group_file);
        fs::create_dir_all(group_file).unwrap();
    }

    /// Ends [`hold`](Self::hold): the group file is the group's character device again.
    pub(super) fn unhold(&self, group_file: &Path) {
        fs::remove_dir(group_file).unwrap();
        symlink(GROUP_NODE, group_file).unwrap();
    }

    /// A process `pid` whose leader shows a start tick, so a listing of the
    /// process table can tell it from another process under its ID. A
    /// leader with no start recorded yet gets start tick 0.
    pub(super) fn process(&self, pid: u32) {
        if fs::symlink_metadata(self.root.join(format!("proc/{pid}/task/{pid}/stat"))).is_err() {
            self.thread_started(pid, pid, 0);
        }
    }

    /// A process `pid` holding a descriptor open on `target`.
    pub(super) fn open(&self, pid: u32, target: &Path) {
        self.process(pid);
        Self::hold_in(&self.root.join(format!("proc/{pid}/fd")), target);
    }

    /// Thread `tid` of process `pid` holding a descriptor open on `target` in
    /// its own table, as after `unshare(CLONE_FILES)`. The process's `task`
    /// directory lists its leader too, as procfs does. A thread with no start
    /// recorded yet gets start tick 0.
    pub(super) fn open_on_thread(&self, pid: u32, tid: u32, target: &Path) {
        self.process(pid);
        fs::create_dir_all(self.root.join(format!("proc/{pid}/task/{pid}/fd"))).unwrap();
        Self::hold_in(&self.root.join(format!("proc/{pid}/task/{tid}/fd")), target);
        if fs::symlink_metadata(self.root.join(format!("proc/{pid}/task/{tid}/stat"))).is_err() {
            self.thread_started(pid, tid, 0);
        }
    }

    /// Records that thread `tid` of process `pid` started `ticks` clock ticks
    /// after boot, in the thread's procfs `stat` entry.
    pub(super) fn thread_started(&self, pid: u32, tid: u32, ticks: u64) {
        let fields = " 0".repeat(18);
        self.file(
            &format!("proc/{pid}/task/{tid}/stat"),
            &format!("{tid} (thread) S{fields} {ticks}\n"),
        );
    }

    /// Adds a descriptor open on `target`, created empty when absent, to the table at `fd`.
    fn hold_in(fd: &Path, target: &Path) {
        if fs::symlink_metadata(target).is_err() {
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, "").unwrap();
        }
        fs::create_dir_all(fd).unwrap();
        let held = fs::read_dir(fd).unwrap().count();
        symlink(target, fd.join((3 + held).to_string())).unwrap();
    }

    /// Leaves [`LIVE`], so a test that holds this fixture can spawn a child
    /// process: the fixture holds files alone, and the test opens no lock
    /// while it spawns.
    pub(super) fn unlisted(mut self) -> Self {
        self.live = None;
        self
    }

    pub(super) fn state_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    pub(super) fn device_locks(&self) -> PathBuf {
        self.host.under_root(Path::new(DEVICE_LOCKS))
    }

    pub(super) fn lock_device(&self, bdf: &str) -> DeviceLock {
        device_acquired_once_free(&self.device_locks(), bdf).unwrap()
    }
}

/// The fixture host whose tree lies under `root`, as [`Fixture::new`] lays
/// it out.
#[cfg(test)]
pub(crate) fn host_at(root: &Path) -> Host {
    Host {
        root: root.to_owned(),
        sys: root.join("sys"),
        proc: root.join("proc"),
        dev: root.join("dev"),
        file_nodes: true,
        unwatched: true,
        ..Host::system()
    }
}

/// A `StandInOverflow` selects an overflow user ID file for the calling thread while the guard lives. Dropping the
/// guard clears the selection and removes a file that [`holding`](Self::holding) made. The guard stays on the thread
/// that made it.
#[must_use]
#[cfg(test)]
pub(crate) struct StandInOverflow {
    made: Option<PathBuf>,
    _one_thread: std::marker::PhantomData<*const ()>,
}

#[cfg(test)]
impl StandInOverflow {
    /// `reading` selects `path` as the calling thread's overflow user ID file. The guard leaves the file as it finds
    /// it.
    ///
    /// # Panics
    ///
    /// When another guard of the calling thread lives.
    pub(crate) fn reading(path: &Path) -> Self {
        super::lock::STAND_IN_OVERFLOW.with_borrow_mut(|standing| {
            assert!(
                standing.is_none(),
                "a thread reads one stand-in overflow file at a time"
            );
            *standing = Some(path.to_owned());
        });
        Self {
            made: None,
            _one_thread: std::marker::PhantomData,
        }
    }

    /// `holding` creates `overflowuid` exclusively in `dir` with mode `0o600`, writes `text` to it and selects it as
    /// the calling thread's overflow user ID file. The guard's drop removes that file.
    ///
    /// # Panics
    ///
    /// When another guard of the calling thread lives, or when the file's creation or write fails.
    pub(crate) fn holding(dir: &Path, text: &str) -> Self {
        use std::io::Write;
        let path = dir.join("overflowuid");
        let mut guard = Self::reading(&path);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        guard.made = Some(path);
        file.write_all(text.as_bytes()).unwrap();
        guard
    }
}

#[cfg(test)]
impl Drop for StandInOverflow {
    fn drop(&mut self) {
        drop(super::lock::STAND_IN_OVERFLOW.try_with(|standing| standing.replace(None)));
        if let Some(made) = &self.made {
            let removed = fs::remove_file(made);
            if !std::thread::panicking() {
                removed.unwrap();
            }
        }
    }
}

/// Dropping `StandInType` clears the calling thread's stand-in type reader.
#[must_use]
#[cfg(test)]
pub(crate) struct StandInType(std::marker::PhantomData<*const ()>);

#[cfg(test)]
impl StandInType {
    /// # Panics
    ///
    /// `set` panics if the calling thread already has a stand-in type reader.
    pub(crate) fn set(reader: super::binder::TypeReader) -> Self {
        assert!(
            super::binder::STAND_IN_TYPE.get().is_none(),
            "a thread holds one stand-in type reader at a time"
        );
        super::binder::STAND_IN_TYPE.set(Some(reader));
        Self(std::marker::PhantomData)
    }
}

#[cfg(test)]
impl Drop for StandInType {
    fn drop(&mut self) {
        let _cleared = super::binder::STAND_IN_TYPE.try_with(|reader| reader.set(None));
    }
}

#[cfg(test)]
impl Drop for Fixture {
    fn drop(&mut self) {
        use std::io::Write;
        if std::thread::panicking()
            && !self.host.unwatched
            && let Err(refused) = super::changes::Changes::new()
        {
            let premise = inotify_premise(refused);
            let _ = writeln!(io::stderr(), "at the fixture's drop, {premise}");
        }
        let _ = remove_unmounted(&self.root);
    }
}

#[cfg(test)]
pub(super) fn remove_unmounted(root: &Path) -> io::Result<()> {
    use std::io::Write;
    let free = fs::canonicalize(root).and_then(|at| {
        let table = fs::read_to_string("/proc/thread-self/mountinfo")?;
        let mut records = super::identity::records(&table).peekable();
        if records.peek().is_none() {
            return Err(io::Error::other("the mount table holds no record"));
        }
        for record in records {
            let point = record
                .and_then(|mount| super::identity::unescaped(mount.at))
                .ok_or_else(|| io::Error::other("a record of the mount table does not parse"))?;
            if point.starts_with(&at) {
                let held = format!("{} is a mount point", point.display());
                return Err(io::Error::other(held));
            }
        }
        Ok(())
    });
    if let Err(reason) = &free {
        let _ = writeln!(io::stderr(), "{}: not removed: {reason}", root.display());
    }
    free.and_then(|()| fs::remove_dir_all(root))
}

/// For a failed inotify allocation, `inotify_premise` reports `error`, its
/// errno (0 if unavailable) and the host's per-user limit of instances. If
/// the limit read fails, `inotify_premise` reports `unreadable` with the
/// read error; a process at its descriptor limit fails that read with
/// `EMFILE`.
#[cfg(test)]
pub(crate) fn inotify_premise(error: io::Error) -> String {
    let limit = match fs::read_to_string("/proc/sys/fs/inotify/max_user_instances") {
        Ok(limit) => limit.trim().to_owned(),
        Err(unread) => format!("unreadable ({unread})"),
    };
    let errno = error.raw_os_error().unwrap_or(0);
    format!(
        "premise: the kernel grants an inotify instance; it refused one with errno {errno} ({error}) under fs.inotify.max_user_instances {limit}"
    )
}

#[derive(Clone, Copy)]
#[cfg(test)]
pub(super) enum Slots {
    Every,
    Filled,
}

/// The `fdinfo` text Linux 6.12 prints for a ring whose registered-file
/// table holds `files`, one slot each, between the fields that precede and
/// follow the table.
#[cfg(test)]
pub(super) fn ring_info(files: &[&str]) -> String {
    ring_info_listing(Slots::Every, files)
}

/// The `fdinfo` text of a ring whose registered-file table holds `files`,
/// one slot each, where `<none>` is an empty slot.
#[cfg(test)]
pub(super) fn ring_info_listing(slots: Slots, files: &[&str]) -> String {
    let lines: String = files
        .iter()
        .enumerate()
        .filter(|(_, file)| matches!(slots, Slots::Every) || **file != "<none>")
        .map(|(slot, file)| format!("{slot:5}: {file}\n"))
        .collect();
    format!(
        "pos:\t0\nflags:\t02000002\nmnt_id:\t17\nino:\t1057\nSqThreadCpu:\t-1\nUserFiles:\t{}\n{lines}UserBufs:\t0\nPollList:\n",
        files.len()
    )
}

/// Gives the task whose directory under the fixture's process table is
/// `task` a ring as descriptor `fd`, with `info` as the ring's `fdinfo`.
/// The link reads as a ring's does and leads to a file of that name beside
/// it, so the descriptor answers `statx` as a ring's does on procfs. The
/// task's process is one [`Fixture::process`] makes, and the task, when it
/// is a thread with no start recorded yet, gets start tick 0.
#[cfg(test)]
pub(super) fn hold_ring(fixture: &Fixture, task: &str, fd: u32, info: &str) {
    let mut ids = task.split('/').filter_map(|id| id.parse().ok());
    let pid = ids
        .next()
        .expect("a task directory starts with its process ID");
    fixture.process(pid);
    if let Some(tid) = ids.next()
        && fs::symlink_metadata(fixture.root.join(format!("proc/{task}/stat"))).is_err()
    {
        fixture.thread_started(pid, tid, 0);
    }
    let table = fixture.root.join("proc").join(task).join("fd");
    fs::create_dir_all(&table).unwrap();
    fs::write(table.join("anon_inode:[io_uring]"), "").unwrap();
    symlink("anon_inode:[io_uring]", table.join(fd.to_string())).unwrap();
    fixture.file(&format!("proc/{task}/fdinfo/{fd}"), info);
}

/// What `path` names against `held`, a descriptor a case opened on the file it laid there and keeps open across
/// the act it tests: whether the name links that file, by device and inode, and the file's link count. A file
/// system can give a freed inode number to the next file made, so a case that compares a number it read
/// earlier takes a file laid in the removed one's place for the one it laid; while the descriptor is open the
/// laid file's number is given to no other file. `None` where the name links no entry or a look fails.
#[cfg(test)]
pub(crate) fn laid(path: &Path, held: &File) -> Option<(bool, u64)> {
    let (named, held) = (fs::symlink_metadata(path).ok()?, held.metadata().ok()?);
    let same = (named.dev(), named.ino()) == (held.dev(), held.ino());
    Some((same, held.nlink()))
}

/// `data_opened` returns `true` if an inotify watch on `path` receives `IN_OPEN` while `act` runs. The kernel
/// queues `IN_OPEN` when a process opens the watched inode for reading or writing.
///
/// # Panics
///
/// `data_opened` panics if `path` contains a NUL byte, inotify initialization or watch registration fails, or a
/// read returns an error other than `WouldBlock`.
#[cfg(test)]
pub(crate) fn data_opened(path: &Path, act: impl FnOnce()) -> bool {
    let watch = OpenWatch::on(path);
    act();
    watch.opened()
}

#[cfg(test)]
pub(crate) struct OpenWatch(File);

#[cfg(test)]
impl OpenWatch {
    pub(crate) fn on(path: &Path) -> Self {
        use std::os::fd::{FromRawFd, OwnedFd};
        // SAFETY: `inotify_init1` takes flags alone.
        let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(watch >= 0, "{}", io::Error::last_os_error());
        // SAFETY: a nonnegative result is a descriptor this call now owns.
        let watch = unsafe { OwnedFd::from_raw_fd(watch) };
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated string that outlives the call, and `watch` is an open inotify descriptor.
        let added =
            unsafe { libc::inotify_add_watch(watch.as_raw_fd(), name.as_ptr(), libc::IN_OPEN) };
        assert!(added >= 0, "{}", io::Error::last_os_error());
        Self(File::from(watch))
    }

    /// `opened` reads the watch's queue until it is empty and returns whether a record carried `IN_OPEN`.
    /// The kernel coalesces successive identical unread events, so one `IN_OPEN` record can represent multiple opens.
    ///
    /// # Panics
    ///
    /// `opened` panics if a record carries `IN_Q_OVERFLOW` or a read returns an error other than `WouldBlock`.
    pub(crate) fn opened(&self) -> bool {
        let mut opened = false;
        let mut buffer = [0u8; 4096];
        loop {
            let read = match io::Read::read(&mut &self.0, &mut buffer) {
                Ok(0) => return opened,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return opened,
                Err(error) => panic!("the watch's read: {error}"),
            };
            let mut at = 0;
            // Each inotify event starts with a 16-byte header: the mask stands at bytes 4 to 8, and the final
            // four bytes encode the padded byte length of the name field.
            while let Some(header) = buffer[..read].get(at..at + 16) {
                let word = |from: usize| {
                    let bytes = header[from..from + 4].try_into();
                    u32::from_ne_bytes(bytes.expect("a slice of four bytes"))
                };
                assert_eq!(
                    word(4) & libc::IN_Q_OVERFLOW,
                    0,
                    "the watch's queue overflowed"
                );
                opened |= word(4) & libc::IN_OPEN != 0;
                at += 16 + word(12) as usize;
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn watch_tells_a_pin(path: &Path) -> bool {
    let pin = libc::O_PATH | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut pinned = None;
    let raised = data_opened(path, || {
        pinned = super::held_directory::opened_path(path, pin, 0).ok();
    });
    let pinned = pinned.expect("premise: the case pins its own entry");
    assert_ne!(
        flags_of(pinned.as_raw_fd()) & libc::O_PATH,
        0,
        "premise: the case's own pin holds `O_PATH`; a pin without it is an open for data, which returns \
         at once under `O_NONBLOCK` and raises the event on every kernel"
    );
    !raised
}

#[cfg(test)]
pub(crate) const NO_WATCH: &str = "the kernel queues a watch's open event at an `O_PATH` pin, as Linux before 6.5 does, so a \
                                   watch does not tell a pin from an open for data: the case needs Linux 6.5 or later";

#[cfg(test)]
pub(crate) fn flags_of(descriptor: RawFd) -> libc::c_int {
    let info = format!("/proc/thread-self/fdinfo/{descriptor}");
    let info = fs::read_to_string(info).unwrap();
    let stated = info.lines().find_map(|line| line.strip_prefix("flags:"));
    let stated = stated.expect("the entry holds a `flags:` line");
    libc::c_int::from_str_radix(stated.trim(), 8).expect("octal flags")
}

#[cfg(test)]
pub(crate) fn flags_at(path: &Path) -> Vec<libc::c_int> {
    let named = match (path.parent(), path.file_name()) {
        (Some(above), Some(name)) => fs::canonicalize(above).unwrap().join(name),
        _ => path.to_owned(),
    };
    let table = Path::new("/proc/thread-self/fd");
    let mut flags = Vec::new();
    for entry in fs::read_dir(table).unwrap() {
        let number = entry.unwrap().file_name();
        // Another thread can close a descriptor between `read_dir` and `read_link`, so `flags_at` skips failed
        // link reads.
        if !fs::read_link(table.join(&number)).is_ok_and(|link| link == named) {
            continue;
        }
        let number = number.to_str().and_then(|number| number.parse().ok());
        flags.push(flags_of(
            number.expect("a descriptor's entry is named by its number"),
        ));
    }
    flags
}

/// Replaces the file at `path` with a FIFO. A read of the path then waits
/// until a test's writer opens the FIFO, so the writer changes the fixture
/// at that read. A ring reading refuses a FIFO at a record's path as
/// unread, without a wait. A case that times a change by a reading's read
/// of a ring's `fdinfo` leaves the record a regular file and holds the
/// reader inside its open of it ([`held_at_opens`]).
#[cfg(test)]
pub(crate) fn make_fifo(path: &Path) {
    let _ = fs::remove_file(path);
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

/// A Unix socket address holds at most 107 bytes of path. The address names the directory by a descriptor, so
/// its length is independent of the directory's own path.
#[cfg(test)]
pub(crate) fn make_socket(path: &Path) {
    let (directory, name) = (path.parent().unwrap(), path.file_name().unwrap());
    let held = File::open(directory).unwrap();
    let address = super::replay_control::address(&held, Path::new(name));
    drop(std::os::unix::net::UnixListener::bind(address).unwrap());
}

/// Opens `fifo` for reading without waiting and returns the open end, or
/// `None` when the path cannot be opened. While the caller holds the end,
/// a writer's open of the FIFO succeeds whenever it starts: one still
/// waiting for a read after the check has ended is released, and one that
/// reaches its open later does not wait.
#[cfg(test)]
pub(super) fn release(fifo: &Path) -> Option<File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(fifo)
        .ok()
}

/// The lock requests of this process that `/proc/locks` lists on the
/// entries of the directory `locks`: for each, the entry's name and whether
/// the request waits.
/// `/proc/locks` lists a waiting request behind `->`, and each request with
/// its process ID as the fourth word from the line's end and its file's
/// inode number as the last part of the third. A request counts where its
/// process ID is this process's, as procfs numbers it in `/proc/self`, and
/// its inode is an entry's. The device number is not compared: a file
/// system can list its locks under another device number than its files
/// read. So a request of this process on a file of another file system
/// that holds an entry's inode number still counts. The kernel
/// hands the list out in parts and holds no lock between two of them, so
/// a read made while other locks of the host come and go can leave a
/// request out: a caller that waits for a request reads again, and none
/// takes one read for every lock that stands.
///
/// # Panics
///
/// Where `/proc/locks` or the link `/proc/self` cannot be read.
#[cfg(test)]
pub(super) fn lock_requests(locks: &Path) -> Vec<(String, bool)> {
    let entries: Vec<(u64, String)> = (fs::read_dir(locks).into_iter().flatten())
        .filter_map(|entry| {
            let entry = entry.ok()?;
            Some((
                entry.metadata().ok()?.ino(),
                entry.file_name().into_string().ok()?,
            ))
        })
        .collect();
    let own = fs::read_link("/proc/self").expect("premise: procfs names this process");
    let listed = fs::read_to_string("/proc/locks").expect("premise: procfs lists the locks");
    let requests = listed.lines().filter_map(|line| {
        let mut words = line.split_whitespace().rev();
        let inode: u64 = words.nth(2)?.rsplit(':').next()?.parse().ok()?;
        let process = words.next()?;
        let (_, name) = entries.iter().find(|(entry, _)| *entry == inode)?;
        (Path::new(process) == own).then(|| (name.clone(), line.contains("->")))
    });
    requests.collect()
}

#[cfg(test)]
pub(crate) fn once_free<T>(mut ask: impl FnMut() -> T, transient: impl Fn(&T) -> bool) -> T {
    let asked = Instant::now();
    loop {
        let answer = ask();
        if !transient(&answer) || asked.elapsed() >= Duration::from_secs(10) {
            return answer;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
pub(crate) fn would_block<T>(taken: &io::Result<T>) -> bool {
    taken
        .as_ref()
        .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock)
}

#[cfg(test)]
pub(crate) fn acquired_once_free(state: &Path) -> io::Result<OwnerLock> {
    once_free(|| OwnerLock::acquire(state), would_block)
}

#[cfg(test)]
pub(crate) fn device_acquired_once_free(dir: &Path, bdf: &str) -> io::Result<DeviceLock> {
    once_free(|| DeviceLock::acquire(dir, bdf), would_block)
}

#[cfg(test)]
pub(crate) fn kept_moved_once_free(state: &Path) -> (Result<usize, Unmoved>, Vec<String>) {
    let busy = BindError::Lock(io::ErrorKind::WouldBlock.into()).to_string();
    let run = || {
        let mut lines = Vec::new();
        let ended = move_kept(state, &mut |line| lines.push(line));
        (ended, lines)
    };
    let held = |(ended, _): &(Result<usize, Unmoved>, Vec<String>)| matches!(ended, Err(Unmoved::Refused(causes)) if causes.len() == 2 && causes[0] == busy);
    once_free(run, held)
}

/// Holds one read end of each FIFO that appears at `fifos` until
/// `finished` answers true, so a writer that opens one of them after the
/// check has ended, or makes it again, still opens. A path that names no
/// FIFO is left alone, and a FIFO already held is not opened again.
#[cfg(test)]
pub(super) fn hold_readers(fifos: &[&Path], finished: impl Fn() -> bool) {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let mut held: Vec<((u64, u64), File)> = Vec::new();
    while !finished() {
        for fifo in fifos {
            let found = fs::metadata(fifo)
                .ok()
                .filter(|meta| meta.file_type().is_fifo())
                .map(|meta| (meta.dev(), meta.ino()));
            if let Some(id) = found.filter(|id| held.iter().all(|(known, _)| known != id))
                && let Some(reader) = release(fifo)
            {
                held.push((id, reader));
            }
        }
        std::thread::yield_now();
    }
}

/// The text of the fixture's neighbor table at `path`, and no text for a
/// table no test wrote. A table that stands and cannot be read as text is
/// an error, which a listing of it fails with and a writer of it panics
/// on with the table's bytes as they were.
#[cfg(test)]
fn neighbor_table(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        table => table,
    }
}

/// One line of a fixture's neighbor table: the entry's JSON object as
/// `ip -4 -json -N neigh show dev <netdev>` prints it, and a newline. The
/// state `NONE` is the kernel's state zero, for which `ip` prints no
/// `state` member.
#[cfg(test)]
pub(super) fn neighbor_entry(address: &str, mac: Option<&str>, state: &'static str) -> String {
    let mut entry = fake_neighbors::Entry::at(address);
    if let Some(mac) = mac {
        entry = entry.lladdr(mac);
    }
    if state != "NONE" {
        entry = entry.state(state);
    }
    entry.line()
}

/// The command lines of the route read a restore of the fixture's ENI runs
/// between its addresses and its routes, in the order it runs them: the
/// ENI's routes by its interface index and every IPv4 route of the host,
/// which the fake kernel answers as one read, one entry of its count of
/// processes, where the system kernel starts a process for each, and the
/// host's links, from a further process. The last two
/// name no device.
#[cfg(test)]
pub(super) const ROUTE_READ: [&str; 3] = [
    "ip -4 -o route show table all dev if6",
    "ip -4 -o route show table all",
    fake_links::LINKS,
];

/// The local-table entry the kernel derives from the ENI's address, as the
/// complete listing of the host's IPv4 routes prints it. The fake kernel
/// prints it for that listing until a case scripts the listing.
#[cfg(test)]
pub(super) const ENS6_LOCAL: &str =
    "local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5 \n";

#[cfg(test)]
pub(super) const LOOPBACK_LOCAL: &str =
    "local 127.0.0.1 dev lo table local proto kernel scope host src 127.0.0.1 \n";

/// A change another actor makes to the fixture host.
#[cfg(test)]
pub(super) type Action = Box<dyn FnOnce()>;

/// The PCI core over a fixture: override writes set the attribute, unbind
/// removes the driver link, and bind links the driver the override allows.
/// A device's own `driver/unbind` reaches whichever driver holds it, and a
/// driver's `unbind` refuses with `ENODEV` a device that driver does not
/// hold.
/// `fail` names a control file whose next write fails; `ignore` names one
/// the kernel accepts without acting on. Each names a path suffix, or a
/// suffix of `<path>=<value>` to pick one value's write, such as
/// `vfio-pci/bind=0000:00:06.0`. A solicitation replaces the hop's
/// entry in `neigh/<netdev>`: a hop in `answers` gets a `REACHABLE` entry
/// with its MAC and any other hop an `INCOMPLETE` one, and with
/// `solicit_fails` set the send then reports failure.
#[cfg(test)]
pub(super) struct FakeKernel {
    pub(super) host: Host,
    /// Standard output by command line; a command without an entry prints nothing, and one mapped to `None` fails.
    pub(super) outputs: RefCell<HashMap<String, Option<String>>>,
    /// Outputs the next runs of a command line print, one per run in order,
    /// with `None` failing its run, before `outputs` answers it again.
    pub(super) queued: RefCell<HashMap<String, VecDeque<Option<String>>>>,
    pub(super) runs: RefCell<Vec<String>>,
    /// Each tool process the binder started, as its program and
    /// arguments, in order. A process that was started and never fed
    /// stands here and not in `runs`. A settled listing run is one entry
    /// here and in `processes`, however many times the system kernel
    /// would start its program.
    pub(super) starts: RefCell<Vec<String>>,
    /// The length of `runs` when each tool process began, in order: the
    /// commands one process read are the `runs` from its entry up to the
    /// next entry.
    pub(super) processes: RefCell<Vec<usize>>,
    /// Each run asked for with a standard-output bound of its own, in
    /// order: the place of its process in `processes` and the bound.
    pub(super) wide: RefCell<Vec<(usize, usize)>>,
    /// The commands of each run of keyed proxy lookups a neighbor read
    /// started, one a line, in order. Such a run stands here and, by its
    /// start, in `lookup_starts`, in none of `starts`, `processes` and
    /// `runs`, and takes no `run_cost`: those tell of a read's two listings.
    pub(super) lookups: RefCell<Vec<String>>,
    /// Each run of keyed proxy lookups the binder started, as its program
    /// and arguments, in order. A run that was started and never fed stands
    /// here and not in `lookups`.
    pub(super) lookup_starts: RefCell<Vec<String>>,
    /// What the next runs of keyed proxy lookups end with, one per run in
    /// order, before the fixture's proxy entries answer one again
    /// ([`looked_up`](Self::looked_up)).
    pub(super) lookup_ends: RefCell<VecDeque<io::Result<String>>>,
    /// Each solicitation, as `<hop> dev <netdev>`.
    pub(super) solicits: RefCell<Vec<String>>,
    /// The MAC each hop answers a solicitation with.
    pub(super) answers: RefCell<HashMap<Ipv4Addr, &'static str>>,
    /// Actions run by successive settles, one each, modelling the kernel finishing a change.
    pub(super) on_settle: RefCell<Vec<Box<dyn FnOnce()>>>,
    /// The virtual clock, advanced by each settle's interval and by
    /// `run_cost` for each command line run.
    pub(super) clock: Cell<Instant>,
    pub(super) run_cost: Cell<Duration>,
    /// When `settle_ends_early` is set, `settle` returns before advancing
    /// `clock` or invoking `on_settle`.
    pub(super) settle_ends_early: Cell<bool>,
    pub(super) solicit_fails: Cell<bool>,
    pub(super) fail: RefCell<Option<&'static str>>,
    pub(super) ignore: RefCell<Option<&'static str>>,
    pub(super) writes: RefCell<Vec<(String, String)>>,
    /// What every group status request reports: its flags, or `None` for a failed request.
    pub(super) group_status: RefCell<Option<u32>>,
    /// Every group file open: its path, and how many writes preceded it.
    pub(super) group_opens: RefCell<Vec<(PathBuf, usize)>>,
    /// The descriptor of each group file opened, by path.
    pub(super) group_fds: RefCell<Vec<(PathBuf, RawFd)>>,
    /// For each `vfio-pci` unbind, whether the descriptor last opened on the
    /// device's group node was still open on that node's character device.
    pub(super) guarded_unbinds: RefCell<Vec<bool>>,
    /// An action run once, after the next accepted write whose path or
    /// `<path>=<value>` ends with the pattern, modelling a change another
    /// actor makes between two of the binder's writes.
    pub(super) after_write: RefCell<Option<(&'static str, Action)>>,
    /// An action run once, when the command line next runs and before its
    /// answer, modelling a change another actor makes while the command runs.
    /// A run of keyed proxy lookups is named by its first command.
    pub(super) during_run: RefCell<Option<(String, Action)>>,
    /// Whether a program [`Kernel::start`] starts runs at its finish, through
    /// [`run_once_finished`], where it otherwise runs whole at its feed. A
    /// change [`during_run`](Self::during_run) makes then falls behind the
    /// feed of every program started beside it.
    pub(super) at_finish: Cell<bool>,
    /// The IPv6 routes and the IPv6 rules of the host, which the kernel
    /// prints as the JSON of [`fake_routes::READ6`] for a capture's IPv6
    /// program until a case scripts that command line in `outputs`: at
    /// first the local-table entry of the loopback's address and the two
    /// rules a host holds until one is added. The link listing of that
    /// program shows the fixture's devices and, behind them, one link for
    /// each other device a route here names.
    pub(super) routes6: RefCell<Vec<fake_routes::Route>>,
    pub(super) rules6: RefCell<Vec<fake_routes::Rule>>,
    /// The link of each device whose address listing a case scripted
    /// through [`fake_links::script_addresses`], by the device's name. A
    /// host shows a device's names alike in each listing of it, so the
    /// link listing of a capture's program of the links and the IPv4
    /// rules shows such a device as its address listing does
    /// ([`links4`](Self::links4)).
    pub(super) addressed: RefCell<HashMap<String, fake_links::Link>>,
    /// Each run that was started holding an open file
    /// ([`Kernel::run_holding`]): its input, and the inode of that file.
    pub(super) holding: RefCell<Vec<(String, u64)>>,
    /// An action run once, before the next write whose path or
    /// `<path>=<value>` ends with the pattern takes effect.
    pub(super) before_write: RefCell<Option<(&'static str, Action)>>,
    /// A file every write and run is appended to as it happens, so a parent
    /// process reads the log of a child it killed: `write <path>=<value>
    /// <record>`, with the value trimmed, logged before the write takes
    /// effect, with the record
    /// file's bytes in hexadecimal at that moment, or `-` when it is absent,
    /// and `run <command line>`.
    pub(super) journal: RefCell<Option<Journal>>,
    /// The block devices: each namespace's soft block size and open files.
    pub(super) disk: Disks,
}

/// Where a [`FakeKernel`] appends its log, and the record file each write
/// entry captures.
#[cfg(test)]
pub(super) struct Journal {
    pub(super) log: File,
    pub(super) record: PathBuf,
}

#[cfg(test)]
impl Journal {
    fn append(&mut self, entry: &str) {
        use std::io::Write;
        self.log.write_all(format!("{entry}\n").as_bytes()).unwrap();
    }
}

#[cfg(test)]
impl FakeKernel {
    /// The devices under `sys/class/net`, in index order, each an Ethernet
    /// device with no altname, as a link listing of the fixture host shows
    /// them.
    pub(super) fn links(&self) -> Vec<fake_links::Link> {
        let net = self.host.sys.join("class/net");
        let read = |name: &str, file: &str| {
            fs::read_to_string(net.join(name).join(file))
                .map(|text| text.trim().to_owned())
                .ok()
        };
        let mut devices: Vec<(u32, String)> = fs::read_dir(&net)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                Some((read(&name, "ifindex")?.parse().ok()?, name))
            })
            .collect();
        devices.sort();
        devices
            .into_iter()
            .map(|(index, name)| {
                let mac = read(&name, "address").unwrap_or_default();
                fake_links::Link::ether(index, &name, &mac)
            })
            .collect()
    }

    /// The links a capture's IPv6 program lists: the fixture's devices
    /// and, behind them, one link for each other device an IPv6 route of
    /// the fixture names, in the routes' order, and then for each other
    /// device an IPv6 rule of the fixture selects by and is attached to
    /// ([`fake_routes::Rule::devices`]), in the rules' order, at the
    /// interface indexes from 1001 on.
    fn links6(&self) -> Vec<fake_links::Link> {
        let mut links = self.links();
        let (routes, rules) = (self.routes6.borrow(), self.rules6.borrow());
        let named = (routes.iter().flat_map(|route| route.devices()))
            .chain(rules.iter().flat_map(|rule| rule.devices()));
        for name in named {
            if links.iter().all(|link| link.name != name) {
                let index = 1001 + u32::try_from(links.len()).unwrap();
                links.push(fake_links::Link::ether(index, name, "0a:00:00:00:10:01"));
            }
        }
        links
    }

    /// What the fixture's own tables print for `line`, one of the three
    /// listings of a capture's IPv6 program ([`fake_routes::READ6`]): its
    /// links, its IPv6 routes and its IPv6 rules. `None` for another line.
    pub(super) fn listed6(&self, line: &str) -> Option<String> {
        match fake_routes::READ6.iter().position(|read| *read == line)? {
            0 => Some(fake_links::json_numeric(&self.links6())),
            1 => Some(fake_routes::json(&self.routes6.borrow())),
            _ => Some(fake_routes::rules_json(&self.rules6.borrow())),
        }
    }

    /// The links a capture's program of the links and the IPv4 rules
    /// lists: the host's links as its IPv6 program lists them
    /// ([`links6`](Self::links6)), each device whose address listing a
    /// case scripted through [`fake_links::script_addresses`] as that
    /// listing shows it, at its place among the others or behind them
    /// where the host held no device of that name. No link stands for a
    /// name an IPv4 rule selects by: a name that no device of the host
    /// holds is held by no link, as on a host whose device lost it.
    fn links4(&self) -> Vec<fake_links::Link> {
        let mut links = self.links6();
        for (name, scripted) in self.addressed.borrow().iter() {
            match links.iter_mut().find(|link| link.name == *name) {
                Some(link) => *link = scripted.clone(),
                None => links.push(scripted.clone()),
            }
        }
        links.sort_by_key(|link| link.index);
        links
    }

    /// What the fixture's own tables print for `line`, one of the two
    /// listings of a capture's program of the links and the IPv4 rules
    /// ([`fake_routes::READ4`]): its links, and its IPv4 rules, which are
    /// the rules of the printed listing a case scripted, or of the
    /// fixture's own, in the tool's JSON ([`fake_routes::rules4_json`]):
    /// the kernel holds one table of rules and the tool prints it in two
    /// forms. `None` for another line.
    pub(super) fn listed4(&self, line: &str) -> Option<String> {
        match fake_routes::READ4.iter().position(|read| *read == line)? {
            0 => Some(fake_links::json_numeric(&self.links4())),
            _ => {
                let outputs = self.outputs.borrow();
                let printed = outputs.get(fake_routes::RULES4_PRINTED);
                let printed = printed.and_then(Option::as_deref).unwrap_or_default();
                Some(fake_routes::rules4_json(printed))
            }
        }
    }

    pub(super) fn new(host: &Host) -> Self {
        let outputs = HashMap::from([
            (
                fake_links::VERSION.to_owned(),
                Some(fake_links::VERSION_LINE.to_owned()),
            ),
            (
                "ip -4 -o route show table all dev ens6".to_owned(),
                Some("10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003\n".to_owned()),
            ),
            // The local-table entry of the ENI's address, as the listing of every table prints it: a
            // route outside the main table lists its table.
            (
                ROUTE_READ[1].to_owned(),
                Some(ENS6_LOCAL.to_owned()),
            ),
            (
                fake_links::address_listing("ens6"),
                Some(fake_links::addressed(
                    &fake_links::ens6(),
                    &[fake_links::ens6_address()],
                )),
            ),
            // The second ENI of the cases that add one stands at the PCI slot 7, which gives it
            // the interface index 7 in the fixture's sysfs and in its link listings.
            (
                fake_links::address_listing("ens7"),
                Some(fake_links::addressed(
                    &fake_links::Link::ether(7, "ens7", ENI_MAC),
                    &[fake_links::Address::inet("10.0.1.7", 24, "ens7").broadcast("10.0.1.255")],
                )),
            ),
            // The rules a host holds until one is added or deleted.
            (
                "ip -4 -o rule show".to_owned(),
                Some(
                    "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n"
                        .to_owned(),
                ),
            ),
        ]);
        Self {
            host: host.clone(),
            outputs: RefCell::new(outputs),
            queued: RefCell::new(HashMap::new()),
            runs: RefCell::new(Vec::new()),
            starts: RefCell::new(Vec::new()),
            processes: RefCell::new(Vec::new()),
            wide: RefCell::new(Vec::new()),
            lookups: RefCell::new(Vec::new()),
            lookup_starts: RefCell::new(Vec::new()),
            lookup_ends: RefCell::new(VecDeque::new()),
            solicits: RefCell::new(Vec::new()),
            answers: RefCell::new(HashMap::new()),
            on_settle: RefCell::new(Vec::new()),
            clock: Cell::new(Instant::now()),
            run_cost: Cell::new(Duration::ZERO),
            settle_ends_early: Cell::new(false),
            solicit_fails: Cell::new(false),
            fail: RefCell::new(None),
            ignore: RefCell::new(None),
            writes: RefCell::new(Vec::new()),
            group_status: RefCell::new(Some(VIABLE)),
            group_opens: RefCell::new(Vec::new()),
            group_fds: RefCell::new(Vec::new()),
            guarded_unbinds: RefCell::new(Vec::new()),
            after_write: RefCell::new(None),
            during_run: RefCell::new(None),
            at_finish: Cell::new(false),
            routes6: RefCell::new(vec![fake_routes::Route::local("::1", "lo")]),
            rules6: RefCell::new(fake_routes::host_rules()),
            addressed: RefCell::new(HashMap::new()),
            holding: RefCell::new(Vec::new()),
            before_write: RefCell::new(None),
            journal: RefCell::new(None),
            disk: Disks::new(host),
        }
    }
}

#[cfg(test)]
impl FakeKernel {
    /// A line in `outputs`, or one with a reply still queued, takes
    /// precedence over the fixture's
    /// `neigh/<netdev>` and `proxy/<netdev>` files, so a test can make a
    /// listing fail or print a text outside the form. Each file holds one
    /// entry's JSON object a line, and a listing prints them as one array. As
    /// in the kernel, proxy entries
    /// are a table of their own: `neigh/<netdev>` answers only the `nud all`
    /// listing of its device, and `proxy/<netdev>` only a `neigh show proxy`,
    /// which is asked by no device and prints
    /// the entries of every `proxy/<netdev>` file, each with its device's
    /// name as the member `dev`, and then those of the file
    /// [`fake_neighbors::PROXIES_OF_NO_DEVICE`], which a lookup for any
    /// device matches, with no such member.
    fn neighbors(&self, line: &str) -> Option<io::Result<String>> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let queued = |line: &str| {
            let queued = self.queued.borrow();
            queued.get(line).is_some_and(|replies| !replies.is_empty())
        };
        if self.outputs.borrow().contains_key(line) || queued(line) {
            return None;
        }
        let root = &self.host.root;
        let listed = |netdev: &str| {
            let table = neighbor_table(&root.join("neigh").join(netdev));
            Some(table.map(|table| fake_neighbors::json(&table)))
        };
        let proxies = || -> io::Result<String> {
            let tables = fs::read_dir(root.join("proxy")).into_iter().flatten();
            let mut tables: Vec<PathBuf> = tables.map(|table| table.unwrap().path()).collect();
            tables.sort();
            let mut entries = String::new();
            for table in tables {
                let device = table.file_name().unwrap().to_str().unwrap();
                for entry in neighbor_table(&table)?.lines() {
                    entries += &fake_neighbors::of_device(entry, device);
                }
            }
            entries += &neighbor_table(&root.join(fake_neighbors::PROXIES_OF_NO_DEVICE))?;
            Ok(fake_neighbors::json(&entries))
        };
        match words[..] {
            [
                "ip",
                "-4",
                "-json",
                "-N",
                "neigh",
                "show",
                "dev",
                netdev,
                "nud",
                "all",
            ] => listed(netdev),
            ["ip", "-4", "-json", "-N", "neigh", "show", "proxy"] => Some(proxies()),
            ["ip", "-4", "neigh", "flush", "to", hop, "dev", netdev] => {
                self.remove_neighbor(netdev, hop.parse().unwrap());
                Some(Ok(String::new()))
            }
            _ => None,
        }
    }

    /// The end of a run of `ip` with `-force -batch -` that is fed `input`,
    /// one keyed proxy lookup a line, as the runner hands it to the binder:
    /// what a case scripted in `lookup_ends` for the run, or the answer of
    /// the fixture's proxy entries, which a listing that a case scripted
    /// need not show. As the kernel does, a lookup finds the entry of its
    /// address in `proxy/<netdev>` or among those of no device, and passes
    /// over the entry of another device. `ip` prints one array for each
    /// entry found and [`fake_neighbors::not_found`] for each lookup with
    /// none, runs every line, and ends with a failure where one line failed:
    /// the runner then answers with the standard error alone. A change that
    /// [`during_run`](Self::during_run) holds for the run's first command
    /// falls ahead of either answer.
    fn looked_up(&self, input: &str) -> io::Result<String> {
        let commands = input.lines().map(|line| format!("{}\n", line.trim_end()));
        self.lookups.borrow_mut().push(commands.collect());
        let first = input.lines().next().map(str::trim_end);
        let due = (self.during_run.borrow().as_ref())
            .is_some_and(|(during, _)| Some(during.as_str()) == first);
        if due && let Some((_, action)) = self.during_run.take() {
            action();
        }
        if let Some(end) = self.lookup_ends.borrow_mut().pop_front() {
            return end;
        }
        let root = &self.host.root;
        let (mut printed, mut said) = (String::new(), String::new());
        for (at, command) in input.lines().enumerate() {
            let words: Vec<&str> = command.split_whitespace().collect();
            let ["neigh", "get", "proxy", hop, "dev", netdev] = words[..] else {
                panic!("{command:?} is no keyed proxy lookup");
            };
            let own = format!("{{\"dst\":\"{hop}\"");
            let held = |table: &str| -> io::Result<Option<String>> {
                let table = neighbor_table(&root.join(table))?;
                Ok((table.lines().find(|entry| entry.starts_with(&own))).map(str::to_owned))
            };
            let of_device = held(&format!("proxy/{netdev}"))?
                .map(|entry| fake_neighbors::of_device(&entry, netdev));
            let found = match of_device {
                Some(entry) => Some(entry),
                None => held(fake_neighbors::PROXIES_OF_NO_DEVICE)?,
            };
            match found {
                Some(entry) => printed += &fake_neighbors::json(&entry),
                None => said += &fake_neighbors::not_found(at + 1),
            }
        }
        if said.is_empty() {
            return Ok(printed);
        }
        Err(io::Error::other(said))
    }

    /// One read of `program` with `args` that is fed `input`, with
    /// `bound` bytes as the most a process of it prints. `-batch -` runs each input
    /// line as its own command line, after the other options, and stops at
    /// the first that fails. A batch that is
    /// fed no line prints what a case scripted in `outputs` for the
    /// program and its options alone, with no command behind them, and
    /// nothing where no case did: a real tool fed no command prints
    /// nothing. A program that takes one command a process
    /// ([`one_command_a_process`]) and is fed lines runs each line as its
    /// own command line behind its arguments as well, as a settled
    /// listing run of the system kernel starts it once for each line: the
    /// fake answers such a read as the one read of a batch, with one
    /// entry in `processes`. Fed nothing, such a program runs the one
    /// command its arguments hold. `-force -batch -`, which runs every line, is a neighbor
    /// read's run of keyed proxy lookups
    /// ([`looked_up`](FakeKernel::looked_up)), which is answered ahead of
    /// the bound. Every other batch is one process and has the bound for
    /// all its commands: where their outputs together pass `bound` bytes
    /// it fails as `FileTooLarge`, behind its
    /// commands, as the tool runner stops a tool that prints past the
    /// bound of its run. A program that takes one command a process has
    /// the bound for each command by itself where the read came in by the
    /// settled entry (`settled`, from
    /// [`start_settled_listing`](Kernel::start_settled_listing)), as each
    /// command is then a process of the system kernel's: the first command
    /// whose output passes `bound` bytes ends the read as `FileTooLarge`,
    /// ahead of every later command. A plain run or listing of such a
    /// program is one process of the system kernel's, and has the one
    /// bound for all it prints.
    fn run_bounded(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        bound: usize,
        settled: bool,
    ) -> io::Result<String> {
        if args.contains(&"-force") {
            return self.looked_up(input);
        }
        let (options, commands): (&[&str], Vec<&str>) =
            match (one_command_a_process(args), input.is_empty()) {
                (false, _) => (&args[..args.len() - 2], input.lines().collect()),
                (true, false) => (args, input.lines().collect()),
                (true, true) => (args, vec![""]),
            };
        let mut stdout = String::new();
        // Where the output of the process in hand starts: a batch and a plain run are one process,
        // and a settled read of a program that takes one command a process starts one for each
        // command.
        let (each, mut from) = (settled && one_command_a_process(args), 0);
        let past = || {
            io::Error::new(
                io::ErrorKind::FileTooLarge,
                "the process printed past the standard-output bound of its run",
            )
        };
        self.processes.borrow_mut().push(self.runs.borrow().len());
        if commands.is_empty() {
            let unfed = std::iter::once(program)
                .chain(options.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(Some(text)) = self.outputs.borrow().get(&unfed) {
                stdout.push_str(text);
            }
        }
        for command in commands {
            if each {
                if stdout.len() - from > bound {
                    return Err(past());
                }
                from = stdout.len();
            }
            let line = std::iter::once(program)
                .chain(options.iter().copied())
                .chain(command.split_whitespace())
                .collect::<Vec<_>>()
                .join(" ");
            let stopped = replay_control::network_phase(&replay_control::mode(), &line);
            if let Some(phase) = stopped {
                replay_control::before(phase, &line);
            }
            self.runs.borrow_mut().push(line.clone());
            if let Some(journal) = self.journal.borrow_mut().as_mut() {
                journal.append(&format!("run {line}"));
            }
            self.clock.set(self.clock.get() + self.run_cost.get());
            let due = self
                .during_run
                .borrow()
                .as_ref()
                .is_some_and(|(during, _)| *during == line);
            if due && let Some((_, action)) = self.during_run.take() {
                action();
            }
            if let Some(answer) = self.neighbors(&line) {
                stdout.push_str(&answer?);
                continue;
            }
            let next = self
                .queued
                .borrow_mut()
                .get_mut(&line)
                .and_then(VecDeque::pop_front);
            let answer = next.or_else(|| self.outputs.borrow().get(&line).cloned());
            match answer.as_ref() {
                Some(Some(text)) => stdout.push_str(text),
                Some(None) => return Err(io::Error::other("refused")),
                // A link listing no case scripted shows the fixture's devices, in each of the two
                // listings a restore reads.
                None if line == fake_links::LINKS => {
                    stdout.push_str(&fake_links::json(&self.links()));
                }
                // The three listings of a capture's IPv6 program that no case scripted show the
                // fixture's own links, IPv6 routes and IPv6 rules, and the two of its program of
                // the links and the IPv4 rules the fixture's links and the rules of its printed
                // IPv4 rule listing.
                None => {
                    let listed = self.listed6(&line).or_else(|| self.listed4(&line));
                    stdout.push_str(&listed.unwrap_or_default());
                }
            }
            if let Some(phase) = stopped {
                self.restore_network(&line);
                replay_control::after(phase, &line, true);
            }
        }
        if stdout.len() - from > bound {
            return Err(past());
        }
        Ok(stdout)
    }

    /// Has each of the next `runs` runs of keyed lookups, of `hops` hops
    /// each, show every hop absent, whatever entries the host holds: a proxy
    /// entry that a read lists is then one that left ahead of its lookup, and
    /// the listing alone can refuse its hop.
    pub(super) fn show_absent(&self, hops: usize, runs: usize) {
        let said: String = (1..=hops).map(fake_neighbors::not_found).collect();
        let ends = std::iter::repeat_n(said, runs).map(|said| Err(io::Error::other(said)));
        self.lookup_ends.borrow_mut().extend(ends);
    }

    /// Removes `hop`'s entry from `netdev`'s neighbor file, reporting whether it had one.
    fn remove_neighbor(&self, netdev: &str, hop: Ipv4Addr) -> bool {
        let path = self.host.root.join("neigh").join(netdev);
        let table = neighbor_table(&path).unwrap();
        // Each line is one entry's object, which opens with its address.
        let own = format!("{{\"dst\":\"{hop}\"");
        let kept: String = table
            .lines()
            .filter(|entry| !entry.starts_with(&own))
            .map(|entry| format!("{entry}\n"))
            .collect();
        let removed = kept.len() != table.len();
        fs::write(path, kept).unwrap();
        removed
    }

    /// The name of `bdf`'s VFIO group device in the fixture's VFIO mode.
    fn group_name(&self, bdf: &str) -> String {
        let no_iommu = Host::read(
            &self
                .host
                .sys
                .join("module/vfio/parameters/enable_unsafe_noiommu_mode"),
        )
        .as_deref()
            == Some("Y");
        let group = group_of(bdf);
        if no_iommu {
            format!("noiommu-{group}")
        } else {
            group.to_string()
        }
    }

    /// Whether the descriptor last opened on `bdf`'s group node is still
    /// open on the node's character device.
    fn guarded(&self, bdf: &str) -> bool {
        let node = self.host.dev.join("vfio").join(self.group_name(bdf));
        let fds = self.group_fds.borrow();
        let Some(&(_, fd)) = fds.iter().rev().find(|(path, _)| *path == node) else {
            return false;
        };
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `stat` is writable for one record; a closed `fd` fails the call.
        let open = unsafe { libc::fstat(fd, stat.as_mut_ptr()) } == 0;
        // SAFETY: a zero result means the kernel filled the record.
        open && unsafe { stat.assume_init() }.st_rdev == libc::makedev(1, 3)
    }

    /// Adds or removes `bdf`'s VFIO group device as `vfio-pci` does at bind
    /// and unbind: its sysfs class entry and its `/dev/vfio` node, named for
    /// the fixture's VFIO mode.
    fn vfio_group(&self, bdf: &str, present: bool) -> io::Result<()> {
        let name = self.group_name(bdf);
        let class = self.host.sys.join("class/vfio").join(&name);
        let node = self.host.dev.join("vfio").join(&name);
        if present {
            fs::create_dir_all(&class)?;
            fs::write(class.join("dev"), format!("{GROUP_DEV}\n"))?;
            symlink(GROUP_NODE, node)
        } else {
            fs::remove_dir_all(class)?;
            fs::remove_file(node)
        }
    }
}

/// A run `FakeKernel::start` defers to `feed`, so the scripted output and
/// the recorded run belong to the moment the input arrives. `settled`
/// says that the run came in by the settled entry, which has the bound of
/// a tool's output for each command
/// ([`run_bounded`](FakeKernel::run_bounded)).
#[cfg(test)]
struct Deferred<'k> {
    kernel: &'k FakeKernel,
    program: String,
    args: Vec<String>,
    settled: bool,
}

#[cfg(test)]
impl Started for Deferred<'_> {
    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let bound = super::tool::LIMITS.stdout;
        let ran = (self.kernel).run_bounded(&self.program, &args, input, bound, self.settled);
        Box::new(Ran(ran))
    }
}

/// The result of a scripted run, held from its feed to its finish.
#[cfg(test)]
struct Ran(io::Result<String>);

#[cfg(test)]
impl Fed for Ran {
    fn finish(self: Box<Self>) -> io::Result<String> {
        self.0
    }
}

/// The settled listing run of a kernel that answers a listing itself, in
/// one answer: `listed`, that kernel's listing run, held to `census` as
/// [`Kernel::start_settled_listing`] holds a run. The reading is taken
/// ahead of the feed of an input that is not empty and behind the
/// answer, and the answer counts only where the two are equal. An answer
/// the census moved across fails the read, and so does a reading that
/// fails: the kernel has no second answer to give in its place. With no
/// census, and for an input of zero bytes, the run is `listed` as it
/// stands.
#[cfg(test)]
pub(crate) fn one_answer<'k>(
    listed: Box<dyn Started + 'k>,
    census: Option<Box<Census<'k>>>,
) -> Box<dyn Started + 'k> {
    match census {
        Some(census) => Box::new(Counted { listed, census }),
        None => listed,
    }
}

/// A listing run [`one_answer`] holds to a census.
#[cfg(test)]
struct Counted<'k> {
    listed: Box<dyn Started + 'k>,
    census: Box<Census<'k>>,
}

#[cfg(test)]
impl Started for Counted<'_> {
    fn feed<'s>(self: Box<Self>, input: &str) -> Box<dyn Fed + 's>
    where
        Self: 's,
    {
        let Self { listed, census } = *self;
        if input.is_empty() {
            return listed.feed(input);
        }
        let ahead = census();
        Box::new(CountedAnswer {
            answer: listed.feed(input),
            census,
            ahead,
        })
    }
}

/// The one answer of a [`Counted`] run, with the census's reading ahead
/// of it.
#[cfg(test)]
struct CountedAnswer<'k> {
    answer: Box<dyn Fed + 'k>,
    census: Box<Census<'k>>,
    ahead: io::Result<[u32; 7]>,
}

#[cfg(test)]
impl Fed for CountedAnswer<'_> {
    fn finish(self: Box<Self>) -> io::Result<String> {
        let Self {
            answer,
            census,
            ahead,
        } = *self;
        let ahead = ahead?;
        let output = answer.finish()?;
        if census()? != ahead {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the census moved across the listing's one answer",
            ));
        }
        Ok(output)
    }
}

#[cfg(test)]
impl FakeKernel {
    /// The start of `program` with `args`, noted in `starts`: a run
    /// deferred to its feed, or to its finish where `at_finish` is set.
    /// `settled` says that the start is a settled listing run's, whose
    /// deferred run has the bound of a tool's output for each command
    /// ([`run_bounded`](FakeKernel::run_bounded)); a run at its finish goes
    /// through [`run`](Kernel::run) and has one bound from either entry.
    fn started<'k>(&'k self, program: &str, args: &[&str], settled: bool) -> Box<dyn Started + 'k> {
        let started = std::iter::once(program).chain(args.iter().copied());
        let trace = match args.contains(&"-force") {
            true => &self.lookup_starts,
            false => &self.starts,
        };
        (trace.borrow_mut()).push(started.collect::<Vec<_>>().join(" "));
        if self.at_finish.get() {
            return run_once_finished(self, program, args, None);
        }
        Box::new(Deferred {
            kernel: self,
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            settled,
        })
    }
}

#[cfg(test)]
impl Kernel for FakeKernel {
    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        Ok(self.started(program, args, false))
    }

    /// The fake answers each listing from its one scripted table, which no
    /// other program writes between two answers, so one answer is whole: a
    /// settled listing run is its plain listing run, held to `census`
    /// ([`one_answer`]), with the bound of a tool's output for each
    /// command of a program that takes one command a process, as each is
    /// a process of the system kernel's settled read. It stands in `starts`
    /// and in `processes` as one entry, which is one read and not one
    /// process: the system kernel starts the program of a settled listing
    /// run at least twice.
    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        Ok(one_answer(self.started(program, args, true), census))
    }

    /// A directory at `path` stands for a group file another process holds.
    fn open_group(&self, path: &Path) -> io::Result<File> {
        let writes = self.writes.borrow().len();
        self.group_opens
            .borrow_mut()
            .push((path.to_owned(), writes));
        if path.is_dir() {
            return Err(io::Error::from_raw_os_error(libc::EBUSY));
        }
        let file = File::options().read(true).write(true).open(path)?;
        self.group_fds
            .borrow_mut()
            .push((path.to_owned(), file.as_raw_fd()));
        Ok(file)
    }

    fn group_status(&self, _group: &File) -> io::Result<u32> {
        self.group_status
            .borrow()
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ENOTTY))
    }

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.disk.open(node, claim)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        self.disk.geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        self.disk.size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        self.disk.set_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        self.disk.sync(device)
    }

    /// A hop in `answers` answers the solicitation's ARP request, so its
    /// entry becomes `REACHABLE` with its MAC.
    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.solicits
            .borrow_mut()
            .push(format!("{hop} dev {netdev}"));
        let entry = match self.answers.borrow().get(&hop) {
            Some(mac) => neighbor_entry(&hop.to_string(), Some(mac), "REACHABLE"),
            None => neighbor_entry(&hop.to_string(), None, "INCOMPLETE"),
        };
        self.remove_neighbor(netdev, hop);
        let path = self.host.root.join("neigh").join(netdev);
        let table = neighbor_table(&path)?;
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, format!("{table}{entry}"))?;
        if self.solicit_fails.get() {
            return Err(io::Error::other("unsent"));
        }
        Ok(())
    }

    fn now(&self) -> Instant {
        self.clock.get()
    }

    fn settle(&self, interval: Duration) {
        if self.settle_ends_early.get() {
            return;
        }
        self.clock.set(self.clock.get() + interval);
        let mut pending = self.on_settle.borrow_mut();
        if !pending.is_empty() {
            let action = pending.remove(0);
            drop(pending);
            action();
        }
    }

    /// The fake notes the bound the run was asked with and runs the
    /// program as [`run`](Kernel::run) does, with `stdout` in the place of
    /// `run`'s bound on a process's output: the process fails as
    /// `FileTooLarge` where it prints more than `stdout` bytes
    /// ([`run_bounded`](FakeKernel::run_bounded)).
    fn run_within(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        stdout: usize,
    ) -> io::Result<String> {
        let process = self.processes.borrow().len();
        self.wide.borrow_mut().push((process, stdout));
        self.run_bounded(program, args, input, stdout, false)
    }

    /// The fake starts no process: it notes the run's input with the inode
    /// of the file the run was handed, and runs the program as
    /// [`run`](Kernel::run) does.
    fn run_holding(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        held: BorrowedFd<'_>,
    ) -> io::Result<String> {
        let inode = File::from(held.try_clone_to_owned()?).metadata()?.ino();
        self.holding.borrow_mut().push((input.to_owned(), inode));
        self.run(program, args, input)
    }

    /// The fake's read ([`run_bounded`](FakeKernel::run_bounded))
    /// under the bound the tool runner captures of a tool's standard
    /// output (`LIMITS` in `tool.rs`), one bound for all the run prints.
    fn run(&self, program: &str, args: &[&str], input: &str) -> io::Result<String> {
        self.run_bounded(program, args, input, super::tool::LIMITS.stdout, false)
    }

    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        let held = (path.parent()).filter(|held| held.starts_with("/proc/thread-self/fd"));
        let named;
        let path = match held {
            Some(held) => {
                named = self.named(held)?.join(path.file_name().unwrap());
                &named
            }
            None => path,
        };
        let file = path.file_name().unwrap().to_str().unwrap();
        // A `driver_override` path names its device in its parent directory;
        // a `bind` or `unbind` write names it in the written value.
        let device = match file {
            "driver_override" => path
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            _ => value,
        };
        let stopped = replay_control::driver_before(device, file, value);
        let written = self.apply(path, value, held);
        if let Some(phase) = stopped {
            replay_control::after(phase, device, written.is_ok());
        }
        written
    }
}

#[cfg(test)]
impl FakeKernel {
    fn named(&self, held: &Path) -> io::Result<PathBuf> {
        let left = || io::Error::from_raw_os_error(libc::ENOENT);
        let sys = fs::canonicalize(&self.host.sys)?;
        let below = fs::canonicalize(held)?;
        let below = below.strip_prefix(sys).map_err(|_| left())?;
        Ok(self.host.sys.join(below))
    }

    /// The kernel's handling of one driver write.
    fn apply(&self, path: &Path, value: &str, held: Option<&Path>) -> io::Result<()> {
        let relative = path
            .strip_prefix(&self.host.sys)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        self.writes
            .borrow_mut()
            .push((relative.clone(), value.to_owned()));
        let file = path.file_name().unwrap().to_str().unwrap();
        let names = |pattern: &str| {
            relative.ends_with(pattern) || format!("{relative}={value}").ends_with(pattern)
        };
        if let Some(journal) = self.journal.borrow_mut().as_mut() {
            let record = fs::read(&journal.record).map_or_else(
                |_| "-".to_owned(),
                |bytes| bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
            );
            journal.append(&format!("write {relative}={} {record}", value.trim()));
        }
        let before = self
            .before_write
            .borrow()
            .as_ref()
            .is_some_and(|(pattern, _)| names(pattern));
        if before && let Some((_, action)) = self.before_write.take() {
            action();
        }
        let opened;
        let path = match held {
            Some(held) => {
                opened = self.named(held)?.join(file);
                &opened
            }
            None => path,
        };
        if replay_control::write_refused() {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        if self.fail.borrow().is_some_and(names) {
            self.fail.replace(None);
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        if self.ignore.borrow().is_some_and(names) {
            return Ok(());
        }
        let written = match file {
            "driver_override" => fs::write(
                path,
                if value.trim().is_empty() {
                    "(null)\n".to_owned()
                } else {
                    format!("{value}\n")
                },
            ),
            "unbind" => {
                let dir = path.parent().unwrap();
                let named = dir.parent().unwrap().ends_with("bus/pci/drivers");
                let held = self.host.driver(value);
                if named && held.as_deref() != dir.file_name().unwrap().to_str() {
                    return Err(io::Error::from_raw_os_error(libc::ENODEV));
                }
                if held.as_deref() == Some("nvme") {
                    self.disk.unbound(value);
                }
                if held.as_deref() == Some("vfio-pci") {
                    let guarded = self.guarded(value);
                    self.guarded_unbinds.borrow_mut().push(guarded);
                    self.vfio_group(value, false)?;
                }
                fs::remove_file(self.host.pci(value).join("driver"))
            }
            "bind" => {
                let driver = path.parent().unwrap();
                let device = self.host.pci(value);
                let allowed = self.host.driver_override(value).flatten();
                if allowed.is_some_and(|name| driver.file_name().unwrap() != name.as_str())
                    || device.join("driver").exists()
                {
                    return Err(io::Error::from_raw_os_error(libc::ENODEV));
                }
                if driver.ends_with("vfio-pci") {
                    self.vfio_group(value, true)?;
                }
                symlink(driver, device.join("driver"))
            }
            _ => Err(io::Error::from_raw_os_error(libc::EINVAL)),
        };
        if written.is_ok() {
            if file == "unbind" && value == ENI_BDF && replay_control::connected() {
                self.reset_network();
            }
            let due = self
                .after_write
                .borrow()
                .as_ref()
                .is_some_and(|(pattern, _)| names(pattern));
            if due && let Some((_, action)) = self.after_write.take() {
                action();
            }
        }
        written
    }

    /// Applies a restoring command of a supervised release or rollback to
    /// the ENI's network files, which the supervisor reads as the ENI's
    /// network state: `mtu` and `flags` as sysfs holds them, and the
    /// assigned addresses and routes in `addresses` and `routes`.
    fn restore_network(&self, line: &str) {
        let net = self.host.sys.join("class/net").join(ENI_NETDEV);
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["ip", "link", "set", "dev", ENI_IF, "mtu", mtu] => {
                fs::write(net.join("mtu"), format!("{mtu}\n")).unwrap();
            }
            ["ip", "link", "set", "dev", ENI_IF, state @ ("up" | "down")] => {
                let flags = fs::read_to_string(net.join("flags")).unwrap();
                let flags = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).unwrap();
                let flags = if state == "up" { flags | 1 } else { flags & !1 };
                fs::write(net.join("flags"), format!("0x{flags:x}\n")).unwrap();
            }
            [
                "ip",
                kind @ ("addr" | "route"),
                "replace",
                ref values @ ..,
                "dev",
                ENI_IF,
            ] => {
                let file = if kind == "addr" {
                    "addresses"
                } else {
                    "routes"
                };
                fs::write(net.join(file), values.join(" ")).unwrap();
            }
            _ => panic!("a restore runs {line}"),
        }
    }

    /// Clears the ENI's network files and neighbor entries, as the kernel
    /// drops an interface's state when its device leaves `ena`.
    fn reset_network(&self) {
        let net = self.host.sys.join("class/net").join(ENI_NETDEV);
        fs::write(net.join("mtu"), "1500\n").unwrap();
        fs::write(net.join("flags"), "0x1002\n").unwrap();
        fs::write(net.join("addresses"), "").unwrap();
        fs::write(net.join("routes"), "").unwrap();
        fs::write(self.host.root.join("neigh").join(ENI_NETDEV), "").unwrap();
    }
}

/// Instance metadata for the fixture: the primary interface and the dataplane ENI in subnet 10.0.1.0/24.
#[cfg(test)]
pub(super) struct FakeMetadata(pub(super) Mutex<HashMap<String, String>>);

#[cfg(test)]
impl FakeMetadata {
    pub(super) fn new() -> Self {
        let base = "network/interfaces/macs/";
        let mut paths =
            HashMap::from([(base.to_owned(), format!("0a:00:00:00:00:01/\n{ENI_MAC}/\n"))]);
        for (mac, id, device, ip) in [
            (
                "0a:00:00:00:00:01",
                "eni-0aaaaaaaaaaaaaaaa",
                "0",
                "10.0.0.5",
            ),
            (ENI_MAC, ENI, "1", "10.0.1.5"),
        ] {
            for (field, value) in [
                ("interface-id", id),
                ("device-number", device),
                ("network-card", "0"),
                ("local-ipv4s", ip),
                ("subnet-id", "subnet-0123"),
                (
                    "subnet-ipv4-cidr-block",
                    if device == "0" {
                        "10.0.0.0/24"
                    } else {
                        "10.0.1.0/24"
                    },
                ),
            ] {
                paths.insert(format!("{base}{mac}/{field}"), value.to_owned());
            }
        }
        Self(Mutex::new(paths))
    }
}

#[cfg(test)]
impl Metadata for FakeMetadata {
    fn get(&self, path: &str) -> io::Result<String> {
        self.0
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

/// The fixture IOMMU group of `bdf`: its device number.
#[cfg(test)]
pub(super) fn group_of(bdf: &str) -> u32 {
    let slot = bdf.rsplit(':').next().unwrap().split('.').next().unwrap();
    u32::from_str_radix(slot, 16).unwrap()
}

/// [`not_run`] panics when the environment contains `KESTRIKE_REQUIRE_BODY` with any value.
#[cfg(test)]
pub(super) const REQUIRE_BODY: &str = "KESTRIKE_REQUIRE_BODY";

/// Whether a case of this process called [`not_run`].
#[cfg(test)]
static NOT_RUN: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn not_run(reason: &str) {
    NOT_RUN.store(true, Ordering::Relaxed);
    assert!(
        std::env::var_os(REQUIRE_BODY).is_none(),
        "not run where {REQUIRE_BODY} requires the case's body: {reason}"
    );
    eprintln!("not run: {reason}");
}

/// The line [`run_body`] prints for case `id` whose body returned in its child with no call of [`not_run`].
#[cfg(test)]
pub(super) fn body_ran(id: &str) -> String {
    format!("body ran {id}")
}

/// Runs `body` as the case `id` in a one-case child of the test executable, and judges the child's run
/// within `deadline` of its spawn. `id` is the calling test thread's name. The spawn waits for every live
/// fixture and test membership to end, so the caller holds none. Where the child's body returns with
/// no call of [`not_run`] in the child's own process, the child reports [`body_ran`] and the caller prints it;
/// a body that forks passes a copy's skip to [`not_run`] in the child as a code.
#[cfg(test)]
pub(crate) fn run_body(id: &str, deadline: Duration, body: impl FnOnce()) {
    let caller = std::thread::current();
    assert_eq!(
        caller.name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    if exact_child::is_child(id) {
        exact_child::report(&exact_child::entered(id));
        body();
        if !NOT_RUN.load(Ordering::Relaxed) {
            exact_child::report(&body_ran(id));
        }
        return;
    }
    let outcome = ExactChild::spawn(id, &[])
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
        .finish(Instant::now() + deadline);
    assert!(
        exact_child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
    if matches!(&outcome, Outcome::Completed { reports } if reports.contains(&body_ran(id))) {
        println!("{}", body_ran(id));
    } else {
        not_run("the case's child took a `not run` path");
    }
}

/// Runs `body` on a thread of its own under `filter`, a seccomp filter that
/// reports calls to a listener, and hands each reported call to `judge` in
/// the kernel's place, as a host's system call policy can stand there.
/// Where `judge` returns an error number, the call fails with it and does
/// not run, and with 0 it returns 0 and does not run; where `judge` returns
/// `None`, the call runs as the kernel runs it. `judge` runs on the calling
/// thread while the reported call waits, so it can read and write what the
/// call's arguments name in this process. Returns `body`'s value.
///
/// A listener's install ends the process where it fails, as
/// `seccomp::install` states, so a case calls this in a child of its own.
#[cfg(test)]
pub(super) fn listened<T: Send>(
    filter: &[libc::sock_filter],
    body: impl FnOnce() -> T + Send,
    mut judge: impl FnMut(&libc::seccomp_data) -> Option<libc::c_int>,
) -> T {
    answered(filter, body, |call| judge(call).map(Err))
}

/// `answered` runs `body` under `filter` as [`listened`] does.
/// `Some(Ok(result))` emulates a return value of `result`. `Some(Err(0))`
/// emulates success with return value 0; `Some(Err(errno))` with positive
/// `errno` emulates failure with that error. For `None`, the kernel runs
/// the call.
#[cfg(test)]
pub(super) fn answered<T: Send>(
    filter: &[libc::sock_filter],
    body: impl FnOnce() -> T + Send,
    mut judge: impl FnMut(&libc::seccomp_data) -> Option<Result<i64, libc::c_int>>,
) -> T {
    std::thread::scope(|scope| {
        let (watch, watching) = std::sync::mpsc::channel();
        let run = scope.spawn(move || {
            let flags = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
            watch.send(crate::seccomp::install(filter, flags)).unwrap();
            body()
        });
        let listener = (watching.recv().ok().flatten())
            .expect("premise: the filter gave the thread a listener");
        let listener = listener.as_raw_fd();
        let proceed = u32::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE)
            .expect("the flag fits the reply's word");
        loop {
            let mut ready = libc::pollfd {
                fd: listener,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `ready` is one valid `pollfd`.
            unsafe { libc::poll(&raw mut ready, 1, -1) };
            // The kernel hangs up once no filtered thread is left.
            if ready.revents & libc::POLLIN == 0 {
                break;
            }
            // SAFETY: an all-zero report is valid, and the kernel fills it.
            let mut report: libc::seccomp_notif = unsafe { std::mem::zeroed() };
            let receive = libc::SECCOMP_IOCTL_NOTIF_RECV;
            // SAFETY: `report` is writable for one report.
            if unsafe { libc::ioctl(listener, receive, &raw mut report) } != 0 {
                continue;
            }
            let (val, error, flags) = match judge(&report.data) {
                Some(Ok(result)) => (result, 0, 0),
                Some(Err(errno)) => (0, -errno, 0),
                None => (0, 0, proceed),
            };
            let reply = libc::seccomp_notif_resp {
                id: report.id,
                val,
                error,
                flags,
            };
            // SAFETY: `reply` is one valid reply.
            unsafe { libc::ioctl(listener, libc::SECCOMP_IOCTL_NOTIF_SEND, &raw const reply) };
        }
        run.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Runs `body` as [`listened`] does, under a filter that reports two kinds
/// of call on an open descriptor: a query of the descriptor's own
/// attributes, which [`Host::regular`] makes of each file it has opened,
/// and a read of [`CHUNK`] bytes, the piece a ring's record is read
/// through. `judge` is handed the number of each reported call and the
/// path its descriptor is open on, as the kernel shows it, and answers as
/// [`listened`]'s judge does. A reported call whose descriptor shows no
/// path runs. The path is read from this process's descriptor table, so
/// each thread `body` runs or starts shares that table.
#[cfg(test)]
pub(super) fn listened_behind_opens<T: Send>(
    body: impl FnOnce() -> T + Send,
    mut judge: impl FnMut(libc::c_long, &Path) -> Option<libc::c_int>,
) -> T {
    let word = |value: i64| u32::try_from(value).expect("a word of the filter");
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k,
    };
    let jump = |test: u32, k: u32, jt: u8, jf: u8| libc::sock_filter {
        jt,
        jf,
        ..statement(libc::BPF_JMP | test | libc::BPF_K, k)
    };
    let load = |offset: u32| statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, offset);
    // The system call's number is the first word of `seccomp_data`. The
    // third argument, the flags of `statx` and the count of `read`, starts
    // at byte 32, and its low word stands there on a little-endian host.
    let third = if cfg!(target_endian = "big") { 36 } else { 32 };
    let piece = i64::try_from(CHUNK).expect("a piece's length");
    let filter = [
        load(0),
        jump(libc::BPF_JEQ, word(libc::SYS_statx), 0, 2),
        load(third),
        jump(libc::BPF_JSET, word(libc::AT_EMPTY_PATH.into()), 4, 3),
        jump(libc::BPF_JEQ, word(libc::SYS_read), 0, 2),
        load(third),
        jump(libc::BPF_JEQ, word(piece), 1, 0),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    listened(&filter, body, |call| {
        // Either call names its descriptor as its first argument.
        let fd = i32::try_from(call.args[0]).ok()?;
        let open = fs::read_link(format!("/proc/self/fd/{fd}")).ok()?;
        judge(libc::c_long::from(call.nr), &open)
    })
}

/// Runs `body` as [`listened_behind_opens`] does and holds it inside each
/// open that queries the opened file's type, as [`Host::regular`] does,
/// and a ring reading through it for each ring's record. `at` runs with
/// the opened file's path, as the kernel shows it, while the reader stands
/// behind its `openat` and ahead of that query, with no byte of the file
/// read. `at` runs on the calling thread, so a case changes the fixture at
/// that open: a path it replaces by a rename leaves the held reader the
/// file it opened, and a file it writes in place reads to the held reader
/// as written. A case calls this in a child of its own, as [`listened`]
/// states.
#[cfg(test)]
pub(super) fn held_at_opens<T: Send>(
    body: impl FnOnce() -> T + Send,
    mut at: impl FnMut(&Path),
) -> T {
    listened_behind_opens(body, |call, open| {
        if call == libc::SYS_statx {
            at(open);
        }
        None
    })
}

#[cfg(test)]
pub(super) fn watched<T: Send>(body: impl FnOnce() -> T + Send, mut at: impl FnMut(&Path)) -> T {
    use std::os::unix::fs::FileExt;
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let jump = |test: u32, k: u32, jt: u8, jf: u8| libc::sock_filter {
        code: (libc::BPF_JMP | test | libc::BPF_K) as u16,
        jt,
        jf,
        k,
    };
    // The system call's number is the first word of `seccomp_data`, its
    // first argument starts at byte 16 and its third at byte 32. On
    // little-endian targets, the filter reads each argument's low word
    // there. It reports an `openat` whose flags hold `O_NONBLOCK` and a
    // `statx` whose directory is `AT_FDCWD`.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        jump(libc::BPF_JEQ, libc::SYS_openat as u32, 0, 2),
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 32),
        jump(libc::BPF_JSET, libc::O_NONBLOCK as u32, 4, 3),
        jump(libc::BPF_JEQ, libc::SYS_statx as u32, 0, 2),
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 16),
        jump(libc::BPF_JEQ, libc::AT_FDCWD as u32, 1, 0),
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let memory = File::open("/proc/self/mem").unwrap();
    std::thread::scope(|scope| {
        let (watch, watching) = std::sync::mpsc::channel();
        let filter = &filter;
        let run = scope.spawn(move || {
            let flags = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
            watch.send(crate::seccomp::install(filter, flags)).unwrap();
            body()
        });
        while let Ok(Some(listener)) = watching.recv() {
            let listener = listener.as_raw_fd();
            loop {
                let mut ready = libc::pollfd {
                    fd: listener,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: `ready` is one valid `pollfd`.
                unsafe { libc::poll(&mut ready, 1, -1) };
                // The kernel hangs up once no filtered thread is left.
                if ready.revents & libc::POLLIN == 0 {
                    break;
                }
                // SAFETY: an all-zero report is valid, and the kernel fills it.
                let mut report: libc::seccomp_notif = unsafe { std::mem::zeroed() };
                let receive = libc::SECCOMP_IOCTL_NOTIF_RECV;
                // SAFETY: `report` is writable for one report.
                if unsafe { libc::ioctl(listener, receive, &raw mut report) } != 0 {
                    continue;
                }
                let mut text = [0; 4096];
                let read = memory.read_at(&mut text, report.data.args[1]).unwrap_or(0);
                let path = text[..read].split(|&byte| byte == 0).next();
                at(Path::new(std::ffi::OsStr::from_bytes(
                    path.unwrap_or_default(),
                )));
                let reply = libc::seccomp_notif_resp {
                    id: report.id,
                    val: 0,
                    error: 0,
                    flags: libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
                };
                // SAFETY: `reply` is one valid reply.
                unsafe { libc::ioctl(listener, libc::SECCOMP_IOCTL_NOTIF_SEND, &raw const reply) };
            }
        }
        run.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

#[cfg(test)]
#[path = "fixture_base_tests.rs"]
pub(super) mod base_tests;
