//! The tests mount FUSE in private user and mount namespaces. The server
//! reports mode `0o700` and namespace-root ownership for each directory. One
//! case in such namespaces mounts no FUSE: it binds a directory of their
//! tmpfs root onto itself, so the selection's walk crosses a mount that the
//! kernel reports.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::binder::{BindError, BindRequest, STAND_IN_TYPE, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_volume, new_binder, observed, untouched};
use super::configfs_pin_tests::{in_a_copy, mount_code, own_user_namespace};
use super::fixture::base_tests::private_home_base;
use super::fixture::{
    BDF, Fixture, ReplayScratch, StandInType, VOLUME, euid, not_run, owner_dir, run_body, temp_base,
};
use super::kind::DeviceRequest;
use super::local_fs::{Magic, type_of};
use super::mappings::MappingsError;
use crate::bind::{Place, prepare_state_dir, private_state_dir};
use crate::scratch::{HOME_BASE, checked, own_dir, select};

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const REFUSED_AS_EXPECTED: i32 = 0;
const ACCEPTED: i32 = 20;
const REFUSED_ELSEWHERE: i32 = 21;
const SERVER_CHANGED: i32 = 22;
const LOCAL_TWIN_REFUSED: i32 = 23;
const SERVED_AS_FOREIGN: i32 = 24;
const ROOT_READ: i32 = 25;
const SERVER_UNKEPT: i32 = 26;
const LEVEL_REFUSED: i32 = 27;
const ONE_MOUNT: i32 = 28;
const UNCOVERED: i32 = 29;
pub(super) const NO_NAMESPACE: i32 = 30;
pub(super) const NO_FUSE: i32 = 31;
const NO_TMPFS: i32 = 32;
const NO_PROC: i32 = 33;
const NO_CHROOT: i32 = 34;
const NO_BIND: i32 = 35;

pub(super) const LOOKUP: u32 = 1;
pub(super) const FORGET: u32 = 2;
pub(super) const GETATTR: u32 = 3;
pub(super) const STATFS: u32 = 17;
pub(super) const INTERRUPT: u32 = 36;
pub(super) const INIT: u32 = 26;
pub(super) const BATCH_FORGET: u32 = 42;
const GETXATTR: u32 = 22;
const LISTXATTR: u32 = 23;
const ACCESS: u32 = 34;
const STATX: u32 = 52;

/// The opcodes that leave every served entry as it was.
const READS: [u32; 11] = [
    LOOKUP,
    FORGET,
    GETATTR,
    STATFS,
    INTERRUPT,
    INIT,
    BATCH_FORGET,
    GETXATTR,
    LISTXATTR,
    ACCESS,
    STATX,
];

/// `SERVED` names the FUSE root's child directories.
const SERVED: [&[u8]; 3] = [b"base", b"home", b"state"];

const IN_HEADER: usize = 40;

/// The server threads' handles. The forked copy ends with `_exit` while its server may still wait in a device
/// read, so each handle stays here unjoined and undropped.
pub(super) static SERVERS: kept_threads::Kept<()> = kept_threads::Kept::new();

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap())
}

pub(super) fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_ne_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn attr(node: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(88);
    for value in [node, 0, 0, 0, 0, 0] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    let mode = libc::S_IFDIR | 0o700;
    for value in [0, 0, 0, mode, 2, 0, 0, 0, 4096, 0] {
        out.extend_from_slice(&u32::to_ne_bytes(value));
    }
    out
}

fn entry_out(node: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    for value in [node, 1, 0, 0] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&attr(node));
    out
}

fn attr_out(node: u64) -> Vec<u8> {
    let mut out = vec![0; 16];
    out.extend_from_slice(&attr(node));
    out
}

pub(super) fn init_out() -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    for value in [7_u32, 31, 0, 0, 0, 4096, 1, 0, 0, 0] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    out.extend_from_slice(&[0; 24]);
    out
}

pub(super) fn statfs_out() -> Vec<u8> {
    let mut out = vec![0; 40];
    for value in [4096_u32, 255, 4096] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    out.extend_from_slice(&[0; 28]);
    out
}

fn answer(opcode: u32, node: u64, body: &[u8], unread_root: bool) -> Option<Result<Vec<u8>, i32>> {
    match opcode {
        INIT => Some(Ok(init_out())),
        LOOKUP => {
            let name = body.split(|byte| *byte == 0).next().unwrap_or_default();
            let child = SERVED
                .iter()
                .position(|served| *served == name)
                .filter(|_| node == 1);
            Some(child.map(|at| entry_out(at as u64 + 2)).ok_or(libc::ENOENT))
        }
        GETATTR if unread_root && node == 1 => Some(Err(libc::EIO)),
        GETATTR => Some(Ok(attr_out(node))),
        STATFS => Some(Ok(statfs_out())),
        FORGET | BATCH_FORGET | INTERRUPT => None,
        GETXATTR | LISTXATTR | ACCESS | STATX => Some(Err(libc::ENOSYS)),
        _ => Some(Err(libc::EROFS)),
    }
}

pub(super) fn serve(
    mut device: File,
    seen: &Mutex<Vec<u32>>,
    mut answer: impl FnMut(u32, u64, &[u8]) -> Option<Result<Vec<u8>, i32>>,
) {
    let mut buffer = vec![0; 1 << 17];
    loop {
        let read = match device.read(&mut buffer) {
            Ok(read) if read >= IN_HEADER => read,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EINTR | libc::ENOENT)) => {
                continue;
            }
            _ => return,
        };
        let request = &buffer[..read];
        let opcode = word(request, 4);
        seen.lock().unwrap().push(opcode);
        let Some(answer) = answer(opcode, long(request, 16), &request[IN_HEADER..]) else {
            continue;
        };
        let (error, payload) = match answer {
            Ok(payload) => (0, payload),
            Err(errno) => (-errno, Vec::new()),
        };
        let mut reply = Vec::with_capacity(16 + payload.len());
        reply.extend_from_slice(&u32::try_from(16 + payload.len()).unwrap().to_ne_bytes());
        reply.extend_from_slice(&error.to_ne_bytes());
        reply.extend_from_slice(&long(request, 8).to_ne_bytes());
        reply.extend_from_slice(&payload);
        let _answered = device.write(&reply);
    }
}

#[derive(Clone, Copy)]
enum Case {
    Base,
    Fallback,
    UnreadMount,
    StateDir,
}

pub(super) fn mount_fuse(over: &Path, device: &File) -> bool {
    let data = format!(
        "fd={},rootmode=40000,user_id=0,group_id=0\0",
        device.as_raw_fd()
    );
    let mut over = over.as_os_str().as_bytes().to_vec();
    over.push(0);
    // SAFETY: the source, target and type strings are NUL-terminated and
    // outlive the call, and `data` is a NUL-terminated option string.
    let result = unsafe {
        libc::mount(
            c"kestrike-served".as_ptr(),
            over.as_ptr().cast(),
            c"fuse".as_ptr(),
            libc::MS_NOSUID | libc::MS_NODEV,
            data.as_ptr().cast(),
        )
    };
    result == 0
}

/// `rooted` enters a user and mount namespace of the copy's own and mounts a
/// tmpfs at `root`, with the directories of the cases and the host's `/proc`
/// in it. It returns the code of the first step that the host refuses.
fn rooted(root: &Path) -> Result<(), i32> {
    if own_user_namespace(libc::CLONE_NEWNS).is_err() {
        return Err(NO_NAMESPACE);
    }
    if mount_code(Path::new("none"), root, c"tmpfs", 0).is_err() {
        return Err(NO_TMPFS);
    }
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    for (name, mode) in [
        ("fuse", 0o700),
        ("local", 0o700),
        ("open", 0o777),
        ("proc", 0o700),
    ] {
        fs::create_dir(root.join(name)).unwrap();
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(mode)).unwrap();
    }
    let flags = libc::MS_BIND | libc::MS_REC;
    if mount_code(Path::new("/proc"), &root.join("proc"), c"", flags).is_err() {
        return Err(NO_PROC);
    }
    Ok(())
}

fn mounted(root: &Path) -> Result<File, i32> {
    rooted(root)?;
    let Ok(device) = OpenOptions::new().read(true).write(true).open("/dev/fuse") else {
        return Err(NO_FUSE);
    };
    if !mount_fuse(&root.join("fuse"), &device) {
        return Err(NO_FUSE);
    }
    Ok(device)
}

/// Whether the copy's root directory is now `root`, with the working directory there.
fn changed_root(root: &Path) -> bool {
    let mut path = root.as_os_str().as_bytes().to_vec();
    path.push(0);
    // SAFETY: `path` is NUL-terminated and outlives the call.
    let changed = unsafe { libc::chroot(path.as_ptr().cast()) };
    changed == 0 && std::env::set_current_dir("/").is_ok()
}

fn served(device: File, root: &Path, case: Case) -> i32 {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let served = Arc::clone(&seen);
    let unread_root = matches!(case, Case::UnreadMount);
    SERVERS.keep([std::thread::spawn(move || {
        serve(device, &served, |opcode, node, body| {
            answer(opcode, node, body, unread_root)
        })
    })]);
    if !changed_root(root) {
        return NO_CHROOT;
    }
    let outcome = judged_in_root(case);
    if seen
        .lock()
        .unwrap()
        .iter()
        .any(|opcode| !READS.contains(opcode))
    {
        eprintln!("the server received opcodes {:?}", seen.lock().unwrap());
        return SERVER_CHANGED;
    }
    outcome
}

fn judged_in_root(case: Case) -> i32 {
    let served_private = fs::symlink_metadata("/fuse/base")
        .is_ok_and(|meta| meta.is_dir() && meta.uid() == 0 && meta.mode() & 0o7777 == 0o700);
    if !served_private {
        return SERVED_AS_FOREIGN;
    }
    let local = Path::new("/local");
    if checked(local, 0).as_deref() != Ok(local) || private_state_dir(local, 0).is_err() {
        return LOCAL_TWIN_REFUSED;
    }
    let fuse = Path::new("/fuse");
    match case {
        Case::Base => match checked(Path::new("/fuse/base"), 0) {
            Ok(_) => ACCEPTED,
            Err(at) if at == fuse => REFUSED_AS_EXPECTED,
            Err(_) => REFUSED_ELSEWHERE,
        },
        Case::Fallback => match select(Path::new("/open"), Some(Path::new("/fuse/home")), 0) {
            Ok(_) => ACCEPTED,
            Err(refusal) if refusal.ends_with(" refused at /fuse") => REFUSED_AS_EXPECTED,
            Err(_) => REFUSED_ELSEWHERE,
        },
        Case::UnreadMount => {
            if fs::symlink_metadata(fuse).is_ok() {
                return ROOT_READ;
            }
            match select(Path::new("/open"), Some(fuse), 0) {
                Ok(_) => ACCEPTED,
                Err(refusal) if refusal.ends_with(" refused at /fuse") => REFUSED_AS_EXPECTED,
                Err(_) => REFUSED_ELSEWHERE,
            }
        }
        Case::StateDir => {
            // The walk refuses the mount point, the first entry on the way that stands on the served type,
            // and the preparation's refusal names that entry and that type.
            use super::binder::{PathFault, StateDirFault, StateDirRefusal};
            let state = Path::new("/fuse/state");
            let checked = private_state_dir(state, 0);
            let prepared = prepare_state_dir(&state.join("kestrike"), 0);
            let named = |error: &io::Error| {
                StateDirRefusal::of(error).is_some_and(|refusal| {
                    let served = matches!(
                        refusal.fault(),
                        StateDirFault::Untrusted(PathFault::FileSystem(kind))
                            if *kind == libc::FUSE_SUPER_MAGIC
                    );
                    served && refusal.path() == fuse
                })
            };
            match (checked, prepared) {
                (Ok(()), _) | (_, Ok(())) => ACCEPTED,
                (Err(at), Err(error))
                    if at == fuse
                        && error.kind() == io::ErrorKind::PermissionDenied
                        && named(&error) =>
                {
                    REFUSED_AS_EXPECTED
                }
                _ => REFUSED_ELSEWHERE,
            }
        }
    }
}

/// `kept` checks the copy after [`served`] has dropped its locals. After the server spawns,
/// `SERVERS.keep([])` must report exactly one retained handle.
fn kept(outcome: i32) -> i32 {
    if SERVERS.keep([]) != 1 {
        return SERVER_UNKEPT;
    }
    outcome
}

/// `crossed` lays a private level directly below a sticky directory that others can write and has [`checked`] and
/// [`select`] judge it, first with no mount at the level and then behind a bind of the level onto itself. Ahead of
/// the second judgment it reads the two directories through descriptors of its own, by [`Place::of`], which is no
/// code of the selection: the bind reads one device and two mount IDs.
fn crossed(root: &Path) -> i32 {
    if !changed_root(root) {
        return NO_CHROOT;
    }
    let (sticky, level) = (Path::new("/sticky"), Path::new("/sticky/level"));
    for (dir, mode) in [(sticky, 0o1777), (level, 0o700)] {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    }
    let home = Path::new("/local");
    let judged = || (checked(level, 0), select(level, Some(home), 0));
    let taken = level.to_owned();
    if judged() != (Ok(taken.clone()), Ok(taken.clone())) {
        return LEVEL_REFUSED;
    }
    if mount_code(level, level, c"", libc::MS_BIND).is_err() {
        return NO_BIND;
    }
    let place = |dir| Place::of(&held_link(dir)).unwrap();
    let (above, below) = (place(sticky), place(level));
    if above.mount == below.mount || above.dev != below.dev {
        eprintln!("the sticky directory reads {above:?} and the level {below:?}");
        return ONE_MOUNT;
    }
    let found = judged();
    eprintln!("behind the bind, with {above:?} above {below:?}: {found:?}");
    match found {
        (Err(at), Ok(base)) if at == taken && base == home.join(HOME_BASE) => REFUSED_AS_EXPECTED,
        (Ok(_), _) => ACCEPTED,
        (_, Ok(base)) if base == taken => ACCEPTED,
        _ => REFUSED_ELSEWHERE,
    }
}

/// `outcome_of` returns the exit code of `judged` in a copy of this process, on a directory that is the copy's own.
fn outcome_of(judged: impl FnOnce(&Path) -> i32) -> i32 {
    let dir = own_dir(&temp_base(), "bind-fuse", 0o700);
    let root = dir.join("root");
    fs::create_dir(&root).unwrap();
    let outcome = in_a_copy(|| judged(&root));
    fs::remove_dir_all(&dir).unwrap();
    outcome
}

/// `unrooted` takes the `not run` path for the code of a step that the host refused on the way to the copy's root,
/// and panics for every other code.
fn unrooted(code: i32) {
    match code {
        NO_NAMESPACE => not_run("this host refuses a user and mount namespace"),
        NO_TMPFS => not_run("this host refuses a tmpfs mount in a user namespace"),
        NO_PROC => not_run("this host refuses a bind of /proc in a user namespace"),
        NO_CHROOT => not_run("this host refuses chroot in a user namespace"),
        code => panic!("the copy exited {code}"),
    }
}

fn expect_refused(case: Case) {
    let outcome = outcome_of(|root| match mounted(root) {
        Ok(device) => kept(served(device, root, case)),
        Err(unserved) => unserved,
    });
    match outcome {
        REFUSED_AS_EXPECTED => {}
        NO_FUSE => not_run("this host mounts no FUSE file system in a user namespace"),
        SERVED_AS_FOREIGN => panic!("premise: the served directory reads as root's, mode 0o700"),
        ROOT_READ => panic!("premise: the server answers its root's read with an error"),
        LOCAL_TWIN_REFUSED => panic!("premise: a private directory on the tmpfs root passes"),
        ACCEPTED => panic!("a directory under the FUSE mount was accepted"),
        REFUSED_ELSEWHERE => panic!("the refusal names another level than the FUSE mount's"),
        SERVER_CHANGED => panic!("the FUSE server received a request that changes an entry"),
        SERVER_UNKEPT => panic!("the kept list holds no handle of the FUSE server's thread"),
        code => unrooted(code),
    }
}

/// The selection reads the kernel's own mount IDs where its walk crosses a real mount. A private level directly
/// below a sticky directory that others can write is taken, and behind a bind of that level onto itself, which
/// leaves its device number as it was and gives it a mount ID of its own, `checked` refuses it at the level and
/// `select` returns the home fallback. An entry of the selection that handed the walk a device number would take the
/// level both times.
#[test]
fn a_level_bound_onto_itself_directly_below_a_sticky_directory_is_refused_by_the_kernel_s_mount_ids()
 {
    run_body(
        "bind::fuse_base_tests::a_level_bound_onto_itself_directly_below_a_sticky_directory_is_refused_by_the_kernel_s_mount_ids",
        CHILD_DEADLINE,
        || match outcome_of(|root| rooted(root).map_or_else(|unmade| unmade, |()| crossed(root))) {
            REFUSED_AS_EXPECTED => {}
            NO_BIND => not_run("this host refuses a bind mount in a user namespace"),
            LEVEL_REFUSED => panic!("premise: with no mount at the level both entries take it"),
            ONE_MOUNT => panic!("premise: the bind reads one device number and two mount IDs"),
            ACCEPTED => {
                panic!("a level on another mount than the sticky directory above it was taken")
            }
            REFUSED_ELSEWHERE => panic!(
                "the check names another entry than the level, or the selection returns another base than the home fallback"
            ),
            code => unrooted(code),
        },
    );
}

/// `covered` makes `/working`, which holds `state`, the working directory and mounts a tmpfs over its name. The
/// kernel's `.` is then the directory below the mount, and the text of the working directory names the mount's
/// root, a private directory that holds no `state`. It has `make_state_dir` make the relative `state`, which
/// the kernel's own creation finds standing, and reads both directories' entries behind the call.
fn covered(root: &Path) -> i32 {
    use super::binder::{StateDirFault, StateDirRefusal, make_state_dir};
    if !changed_root(root) {
        return NO_CHROOT;
    }
    let working = Path::new("/working");
    let state = working.join("state");
    for dir in [working, state.as_path()] {
        fs::create_dir(dir).unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::env::set_current_dir(working).unwrap();
    if mount_code(Path::new("none"), working, c"tmpfs", 0).is_err() {
        return NO_TMPFS;
    }
    fs::set_permissions(working, fs::Permissions::from_mode(0o700)).unwrap();
    // The entries of the kernel's working directory, and of the directory its text names.
    let entries = || {
        let count = |dir: &str| fs::read_dir(dir).map(Iterator::count).ok();
        (count("."), count("/working"))
    };
    let text = std::env::current_dir().ok();
    if text.as_deref() != Some(working) || entries() != (Some(1), Some(0)) {
        eprintln!(
            "the working directory's text reads {text:?}, with entries {:?}",
            entries()
        );
        return UNCOVERED;
    }
    let made = make_state_dir(Path::new("state"), 0);
    eprintln!("behind the cover: {made:?}, with entries {:?}", entries());
    let Err(refused) = made else {
        return ACCEPTED;
    };
    if entries() != (Some(1), Some(0)) {
        return ACCEPTED;
    }
    let elsewhere = StateDirRefusal::of(&refused).is_some_and(|refusal| {
        let stale = matches!(
            refusal.fault(),
            StateDirFault::Unexamined(_, cause) if cause.raw_os_error() == Some(libc::ESTALE)
        );
        stale && refusal.path() == Path::new(".")
    });
    match elsewhere {
        true => REFUSED_AS_EXPECTED,
        false => REFUSED_ELSEWHERE,
    }
}

/// A relative level is made below the kernel's working directory or nowhere, over a real mount. The walk of a
/// relative path starts from the text of the working directory, which names the root of a mount that covers
/// the working directory, and the kernel's `.` is the directory below that mount, which holds the level
/// already. A maker that made the level below the directory its walk started in would make it in the mount's
/// root and answer success: the call is refused for the difference of place at `.`, and neither directory
/// holds a new entry.
#[test]
fn a_relative_state_directory_under_a_covered_working_directory_is_refused_and_nothing_is_made() {
    run_body(
        "bind::fuse_base_tests::a_relative_state_directory_under_a_covered_working_directory_is_refused_and_nothing_is_made",
        CHILD_DEADLINE,
        || match outcome_of(|root| rooted(root).map_or_else(|unmade| unmade, |()| covered(root))) {
            REFUSED_AS_EXPECTED => {}
            UNCOVERED => panic!(
                "premise: the working directory's text names the mount over it, whose root holds no entry, \
                 and the kernel's `.` holds `state`"
            ),
            ACCEPTED => panic!(
                "a relative level was made, or the call answered success, under a working directory that \
                 a mount covers"
            ),
            REFUSED_ELSEWHERE => panic!("the refusal is not the difference of place at `.`"),
            code => unrooted(code),
        },
    );
}

#[test]
fn a_scratch_base_under_a_fuse_mount_is_refused_at_the_mount() {
    run_body(
        "bind::fuse_base_tests::a_scratch_base_under_a_fuse_mount_is_refused_at_the_mount",
        CHILD_DEADLINE,
        || expect_refused(Case::Base),
    );
}

#[test]
fn a_home_fallback_under_a_fuse_mount_is_refused_before_anything_is_made_in_it() {
    run_body(
        "bind::fuse_base_tests::a_home_fallback_under_a_fuse_mount_is_refused_before_anything_is_made_in_it",
        CHILD_DEADLINE,
        || expect_refused(Case::Fallback),
    );
}

#[test]
fn a_home_fallback_at_a_fuse_mount_whose_root_read_fails_is_refused_at_the_mount() {
    run_body(
        "bind::fuse_base_tests::a_home_fallback_at_a_fuse_mount_whose_root_read_fails_is_refused_at_the_mount",
        CHILD_DEADLINE,
        || expect_refused(Case::UnreadMount),
    );
}

#[test]
fn a_state_directory_under_a_fuse_mount_is_refused_before_anything_is_made_in_it() {
    run_body(
        "bind::fuse_base_tests::a_state_directory_under_a_fuse_mount_is_refused_before_anything_is_made_in_it",
        CHILD_DEADLINE,
        || expect_refused(Case::StateDir),
    );
}

thread_local! {
    static SERVED_AT: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
    static UNREAD_AT: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

fn identity(held: BorrowedFd<'_>) -> (u64, u64) {
    let meta = File::from(held.try_clone_to_owned().unwrap())
        .metadata()
        .unwrap();
    (meta.dev(), meta.ino())
}

fn link_identity(path: &Path) -> (u64, u64) {
    let meta = fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

fn stand_in_type(held: BorrowedFd<'_>) -> io::Result<Magic> {
    let seen = Some(identity(held));
    if seen == SERVED_AT.get() {
        Ok(libc::FUSE_SUPER_MAGIC)
    } else if seen == UNREAD_AT.get() {
        Err(io::Error::from_raw_os_error(libc::EIO))
    } else {
        type_of(held)
    }
}

fn held_link(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)
        .unwrap()
}

#[test]
fn a_state_directory_entry_on_a_served_type_or_an_unread_type_is_refused() {
    let base = Some(temp_base())
        .filter(|base| private_state_dir(base, euid()).is_ok())
        .or_else(|| std::env::var_os("HOME").map(|_| private_home_base()));
    let Some(base) = base else {
        return not_run("the scratch base fails the state directory's rule, and HOME is unset");
    };
    let scratch = ReplayScratch::create(&base, "bind-served-state");
    let dir = scratch.path().to_owned();
    let state = dir.join("state");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(&state, &link).unwrap();
    assert_eq!(
        type_of(held_link(&link).as_fd()).unwrap(),
        type_of(held_link(&dir).as_fd()).unwrap(),
        "premise: fstatfs on a link's descriptor reports the file system that holds the link"
    );
    STAND_IN_TYPE.set(Some(stand_in_type));
    let premise = private_state_dir(&link, euid());
    let mut outcomes = Vec::new();
    for (served, unread, path, refused) in [
        (Some(&state), None, &state, &state),
        (Some(&dir), None, &state, &dir),
        (None, Some(&state), &state, &state),
        (Some(&link), None, &link, &link),
    ] {
        SERVED_AT.set(served.map(|at| link_identity(at)));
        UNREAD_AT.set(unread.map(|at| link_identity(at)));
        outcomes.push((private_state_dir(path, euid()), refused.clone()));
    }
    SERVED_AT.set(Some(link_identity(&state)));
    UNREAD_AT.set(None);
    let made = state.join("made");
    let prepared = prepare_state_dir(&made, euid());
    STAND_IN_TYPE.set(None);
    let made_exists = made.exists();
    drop(scratch);
    assert_eq!(
        premise,
        Ok(()),
        "premise: the private directory and its link pass"
    );
    for (outcome, refused) in outcomes {
        assert_eq!(
            outcome,
            Err(refused.clone()),
            "refused at {}",
            refused.display()
        );
    }
    assert_eq!(
        prepared.map_err(|error| (error.kind(), error.to_string())),
        Err((
            io::ErrorKind::PermissionDenied,
            format!(
                "{} must be root's or the owner's, writable by them alone, on a local file system type",
                state.display()
            )
        )),
        "preparation under a served type is refused, and its message names the file system type"
    );
    assert!(!made_exists, "the refused preparation made nothing");
}

#[test]
fn a_bind_refuses_an_other_state_directory_on_a_served_type_or_an_unread_type_ahead_of_its_record()
{
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let other = fixture.root.join("other-owner");
    owner_dir(&other).unwrap();
    fs::copy(mappings_path(&fixture.state_dir()), mappings_path(&other)).unwrap();
    binder.release(&[]).unwrap();
    let manifest = Fixture::manifest_of(&binder.host);
    let bind = || {
        let bound = binder.bind(&BindRequest {
            device: Some(DeviceRequest::ebs(VOLUME)),
            eni: None,
            posture: ALLOWLISTED,
            wc: &manifest,
            others: std::slice::from_ref(&other),
        });
        match bound {
            Err(BindError::Mappings(MappingsError::Io(error))) => {
                Ok((error.kind(), error.to_string()))
            }
            Err(BindError::OtherOwner { state_dir, .. }) => Err(Some(state_dir)),
            _ => Err(None),
        }
    };
    let control = bind();
    let reader = StandInType::set(stand_in_type);
    SERVED_AT.set(Some(link_identity(&other)));
    let served = bind();
    SERVED_AT.set(None);
    UNREAD_AT.set(Some(link_identity(&other)));
    let unread = bind();
    UNREAD_AT.set(None);
    drop(reader);
    assert_eq!(
        control,
        Err(Some(other.clone())),
        "control: on the kernel's own type the consult reads the record that names the controller"
    );
    assert_eq!(
        served,
        Ok((
            io::ErrorKind::PermissionDenied,
            format!(
                "{} must be root's or the owner's, writable by them alone, on a local file system type",
                other.display()
            )
        )),
        "a directory on a served type is refused in the state directory's words"
    );
    let unread_type = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        unread,
        Ok((
            unread_type.kind(),
            format!("{}: {unread_type}", other.display())
        )),
        "a directory whose type read fails is refused with that read's error"
    );
    assert!(
        !mappings_path(&fixture.state_dir()).exists(),
        "no refused bind left a record"
    );
    assert_eq!(
        observed(&fixture, BDF).0.as_deref(),
        Some("nvme"),
        "no refused bind moved the controller"
    );
}

/// The other directory stands with no record, so it names no device of the release. Under the kernel's own
/// type the release reads it and restores the controller. Under a served type, or a failed read of the type,
/// the release stops before it reads the other directory's record, and preserves every driver file and its own
/// record byte for byte.
///
/// A release that reads no type of `others` restores the controller in all three rows.
#[test]
fn a_release_refuses_an_other_state_directory_on_a_served_type_or_an_unread_type_ahead_of_its_record()
 {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    let other = fixture.root.join("other-owner");
    owner_dir(&other).unwrap();
    let own = mappings_path(&fixture.state_dir());
    let recorded = fs::read(&own).unwrap();
    binder.kernel.writes.borrow_mut().clear();
    let release = |served: bool, unread: bool| {
        let at = Some(link_identity(&other));
        SERVED_AT.set(at.filter(|_| served));
        UNREAD_AT.set(at.filter(|_| unread));
        let consulted = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = std::rc::Rc::clone(&consulted);
        let ahead = super::replay_control::ahead_of("consultRead", move || seen.set(true));
        let released = binder.release(std::slice::from_ref(&other));
        drop(ahead);
        let refusal = match released {
            Ok(()) => None,
            Err(BindError::Mappings(MappingsError::Io(error))) => {
                Some((error.kind(), error.to_string()))
            }
            Err(error) => panic!("a release that ends with another refusal: {error}"),
        };
        let wrote = !untouched(&binder);
        (refusal, consulted.get(), wrote, fs::read(&own).ok())
    };
    let reader = StandInType::set(stand_in_type);
    let served = release(true, false);
    let unread = release(false, true);
    let control = release(false, false);
    drop(reader);
    let sentence = format!(
        "{} must be root's or the owner's, writable by them alone, on a local file system type",
        other.display()
    );
    assert_eq!(
        served,
        (
            Some((io::ErrorKind::PermissionDenied, sentence)),
            false,
            false,
            Some(recorded.clone())
        ),
        "(the refusal, whether the consult reached its read of the other record, whether a driver file was \
         written, the release's own record) under a served type"
    );
    let unread_type = io::Error::from_raw_os_error(libc::EIO);
    let sentence = format!("{}: {unread_type}", other.display());
    assert_eq!(
        unread,
        (
            Some((unread_type.kind(), sentence)),
            false,
            false,
            Some(recorded)
        ),
        "the same four under a failed read of the type"
    );
    assert_eq!(
        control,
        (None, true, true, None),
        "control: under the kernel's own type the release reads the other directory, writes and removes its record"
    );
    assert_eq!(
        observed(&fixture, BDF).0.as_deref(),
        Some("nvme"),
        "the control restored the controller"
    );
}
