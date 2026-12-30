//! An ordinary scratch pool yields `None` from `HeldMemory::page_bytes()`.

use std::ffi::OsStr;
use std::fs;
use std::num::NonZeroU32;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::authority_tests::states;
use super::super::cut_tests::{STRAY, reached, rendezvous};
use super::super::{HeldMemory, HeldRanges, Host, OwnerLock};
use super::SWEPT;
use crate::exact_child::{self, ExactChild, Outcome};
use crate::storage::device::{marked_ahead, quiet_boot};

struct Place {
    state: PathBuf,
    pool: PathBuf,
    lock: OwnerLock,
}

impl Place {
    fn new() -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let state = crate::scratch::own_dir(&states(owner), "held-memory", 0o700);
        let pool = crate::scratch::own_dir(&states(owner), "held-pool", 0o700);
        let lock = OwnerLock::acquire(&state).unwrap();
        Self { state, pool, lock }
    }

    fn owner_dir(&self) -> PathBuf {
        owner_under(&self.state, &self.pool)
    }

    fn start(&self) -> HeldMemory {
        self.lock.held_memory(&self.pool).unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.state);
        let _ = fs::remove_dir_all(&self.pool);
    }
}

fn owner_under(state: &Path, pool: &Path) -> PathBuf {
    let state = fs::metadata(state).unwrap();
    pool.join(format!("kestrike-held-{:x}-{:x}", state.dev(), state.ino()))
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn filled(held: &HeldMemory, name: &str, len: u64) {
    held.mapped(name, len, |_| Ok(())).unwrap();
}

#[test]
fn each_start_takes_a_numbered_directory_of_mode_0700_under_the_owner_s_name() {
    let place = Place::new();
    let (first, second) = (place.start(), place.start());
    assert_eq!(first.path(), place.owner_dir().join("0"));
    assert_eq!(second.path(), place.owner_dir().join("1"));
    for (dir, wanted) in [
        (place.owner_dir(), 0o700),
        (first.path().to_owned(), 0o1700),
    ] {
        let mode = fs::metadata(dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, wanted);
    }
    assert_eq!(first.page_bytes(), None);
}

#[test]
fn a_file_stands_behind_the_end_of_its_start_and_a_later_start_leaves_it() {
    let place = Place::new();
    let dead = place.start();
    filled(&dead, "arena", 8192);
    filled(&dead, "library-0", 4096);
    let dead_path = dead.path().to_owned();
    drop(dead);
    let standing = place.lock.held_standing(&place.pool).unwrap();
    assert_eq!((standing.held.files, standing.held.bytes), (2, 12288));
    assert_eq!(standing.path, place.owner_dir());
    assert_eq!(
        standing.to_string(),
        format!(
            "2 files of 12288 bytes in length stand in {}",
            place.owner_dir().display()
        )
    );

    let next = place.start();
    assert_eq!(next.path(), place.owner_dir().join("1"));
    filled(&next, "arena", 4096);
    let removed = next.clear_released().unwrap();
    assert_eq!((removed.files, removed.bytes), (1, 4096));
    assert_eq!(names(&place.owner_dir()), ["0"]);
    assert_eq!(names(&dead_path), ["arena", "library-0"]);
}

#[test]
fn two_owners_of_one_pool_hold_two_directories_and_neither_removes_the_other_s_file() {
    let (one, mut other) = (Place::new(), Place::new());
    let _ = fs::remove_dir_all(std::mem::replace(&mut other.pool, one.pool.clone()));
    assert_ne!(one.owner_dir(), other.owner_dir());
    let (mine, theirs) = (one.start(), other.start());
    filled(&mine, "arena", 4096);
    filled(&theirs, "arena", 4096);
    mine.clear_released().unwrap();
    assert_eq!(names(theirs.path()), ["arena"]);
    let standing = one.lock.held_standing(&one.pool).unwrap();
    assert_eq!(standing.held.files, 0);
    theirs.clear_released().unwrap();
}

#[test]
fn a_name_the_native_library_s_start_unlinks_is_refused_and_a_taken_name_is_left() {
    let place = Place::new();
    let held = place.start();
    for swept in ["spdk_pid7map_0", "rtemap_3", SWEPT] {
        assert_eq!(
            held.mapped(swept, 4096, |_| Ok(())),
            Err(libc::EINVAL),
            "{swept}"
        );
    }
    filled(&held, "arena", 4096);
    assert_eq!(held.mapped("arena", 8192, |_| Ok(())), Err(libc::EEXIST));
    assert_eq!(held.stands().unwrap().bytes, 4096);
    assert_eq!(
        held.mapped("refused", 4096, |_| Err::<(), _>(libc::ENOMEM)),
        Err(libc::ENOMEM)
    );
    assert_eq!(names(held.path()), ["arena"]);
}

#[test]
fn an_entry_at_the_owner_s_name_that_is_no_private_directory_of_the_user_is_refused() {
    let place = Place::new();
    let elsewhere = crate::scratch::own_dir(&place.pool, "elsewhere", 0o700);
    symlink(&elsewhere, place.owner_dir()).unwrap();
    let linked = place.lock.held_memory(&place.pool).unwrap_err();
    assert_eq!(linked.raw_os_error(), Some(libc::ENOTDIR), "{linked}");
    assert_eq!(names(&elsewhere), [""; 0]);
    fs::remove_file(place.owner_dir()).unwrap();

    fs::create_dir(place.owner_dir()).unwrap();
    fs::set_permissions(place.owner_dir(), fs::Permissions::from_mode(0o750)).unwrap();
    let open = place.lock.held_memory(&place.pool).unwrap_err();
    assert_eq!(open.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        open.to_string()
            .ends_with("grants its group or other users a right"),
        "{open}"
    );
    assert!(place.lock.held_standing(&place.pool).is_err());
}

#[test]
fn a_start_makes_its_directory_at_the_first_ask_and_an_absent_pool_holds_nothing() {
    let place = Place::new();
    let start = place.lock.held_start(&place.pool).unwrap();
    assert!(start.made().is_none());
    assert_eq!(names(&place.pool), [""; 0], "the pool holds no entry yet");
    let first = start.directory().unwrap().path().to_owned();
    assert_eq!(first, place.owner_dir().join("0"));
    assert_eq!(
        start.directory().unwrap().path(),
        first,
        "one directory a start"
    );
    assert_eq!(start.made().unwrap().path(), first);
    assert_eq!(names(&place.owner_dir()), ["0"]);

    let absent = place.pool.join("absent");
    let standing = place.lock.held_standing(&absent).unwrap();
    assert!(standing.held.is_empty());
    let unmade = place.lock.held_start(&absent).unwrap();
    let refused = unmade.directory().unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::NotFound);
    assert!(unmade.made().is_none());
}

#[test]
fn one_file_that_stands_is_said_in_the_singular() {
    let place = Place::new();
    filled(&place.start(), "arena", 4096);
    let standing = place.lock.held_standing(&place.pool).unwrap();
    let said = format!(
        "1 file of 4096 bytes in length stands in {}",
        place.owner_dir().display()
    );
    assert_eq!(standing.to_string(), said);
}

#[test]
fn a_pool_with_the_set_group_id_bit_takes_a_start_and_a_right_of_the_group_is_refused() {
    let place = Place::new();
    fs::set_permissions(&place.pool, fs::Permissions::from_mode(0o3775)).unwrap();
    let start = place.start();
    let inherited = fs::metadata(place.owner_dir())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(
        inherited & 0o2077,
        0o2000,
        "the owner's directory inherits the bit alone"
    );
    filled(&start, "arena", 4096);
    assert_eq!(place.lock.held_standing(&place.pool).unwrap().held.files, 1);

    fs::set_permissions(place.owner_dir(), fs::Permissions::from_mode(0o2710)).unwrap();
    let refused = place.lock.held_memory(&place.pool).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn a_start_s_directory_too_long_for_the_native_library_is_refused_with_its_length_and_the_limit() {
    let place = Place::new();
    let mut pool = place.pool.clone();
    while pool.as_os_str().len() < 3_900 {
        pool.push("p".repeat(100));
    }
    pool.push("p".repeat(4_040 - pool.as_os_str().len() - 1));
    assert_eq!(pool.as_os_str().len(), 4_040);
    crate::bind::fixture::owner_dir(&pool).unwrap();
    let start = place.lock.held_start(&pool).unwrap();
    let refused = start.directory().unwrap_err();
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::InvalidInput,
        "{refused}"
    );
    let said = refused.to_string();
    let long = 4_040 + 1 + place.owner_dir().file_name().unwrap().len() + 2;
    assert!(
        said.ends_with(&format!(
            "is {long} bytes long, and the native library takes 4062"
        )),
        "{said}"
    );
    assert!(start.made().is_none());
    let owner = pool.join(place.owner_dir().file_name().unwrap());
    assert_eq!(names(&owner), [""; 0], "no directory of a start was made");
}

#[test]
fn a_pool_of_another_page_size_or_file_system_is_refused_in_words_that_name_both_sizes() {
    let place = Place::new();
    let pool = place.pool.display();
    let ordinary = place.lock.held_start(&place.pool).unwrap();
    assert_eq!(
        ordinary.directory_of(2 << 20).unwrap_err(),
        format!(
            "the hugepage pool {pool} stands on a file system other than hugetlbfs, and the arena takes \
             2097152-byte hugepages"
        )
    );
    let other = place.lock.held_start(&place.pool).unwrap().paged(1 << 30);
    assert_eq!(
        other.directory_of(2 << 20).unwrap_err(),
        format!(
            "the hugepage pool {pool} is a mount of 1073741824-byte pages, and the arena takes \
             2097152-byte pages"
        )
    );
    let fitting = place.lock.held_start(&place.pool).unwrap().paged(2 << 20);
    assert_eq!(
        fitting.directory_of(2 << 20).unwrap().page_bytes(),
        Some(2 << 20)
    );
    let absent = place.lock.held_start(&place.pool.join("absent")).unwrap();
    let said = absent.directory_of(2 << 20).unwrap_err();
    assert!(
        said.starts_with("the start's directory under the hugepage pool "),
        "{said}"
    );
}

#[test]
fn a_start_clears_its_files_behind_a_release_and_leaves_them_behind_a_kept_custody() {
    let place = Place::new();
    let unmade = place.lock.held_start(&place.pool).unwrap();
    assert_eq!(unmade.clear_behind(true).unwrap(), None);
    assert_eq!(
        names(&place.pool),
        [""; 0],
        "a start with no directory makes none"
    );

    let kept = place.lock.held_start(&place.pool).unwrap();
    filled(kept.directory().unwrap(), "arena", 4096);
    assert_eq!(kept.clear_behind(false).unwrap(), None);
    assert_eq!(
        names(kept.made().unwrap().path()),
        ["arena"],
        "a kept custody keeps its files"
    );

    let released = place.lock.held_start(&place.pool).unwrap();
    filled(released.directory().unwrap(), "arena", 8192);
    let removed = released.clear_behind(true).unwrap().unwrap();
    assert_eq!((removed.files, removed.bytes), (1, 8192));
    assert!(!released.made().unwrap().path().exists());
    assert_eq!(
        names(kept.made().unwrap().path()),
        ["arena"],
        "and no file of another start"
    );
}

#[test]
fn a_clean_up_goes_on_over_an_entry_it_cannot_unlink_and_returns_that_error() {
    let place = Place::new();
    let start = place.start();
    filled(&start, "arena", 4096);
    fs::create_dir(start.path().join("blocked")).unwrap();
    filled(&start, "library-0", 4096);
    let refused = start.clear_released().unwrap_err();
    assert_eq!(refused.raw_os_error(), Some(libc::EISDIR), "{refused}");
    assert_eq!(
        names(start.path()),
        ["blocked"],
        "each file is gone, and the directory stands"
    );
    let standing = place.lock.held_standing(&place.pool).unwrap();
    assert_eq!(
        standing.held.files, 1,
        "what stands is read at the next start"
    );
}

#[test]
fn a_start_with_no_mark_is_told_what_stands_of_an_earlier_start() {
    let place = Place::new();
    assert_eq!(place.lock.held_note(&place.pool), None, "nothing stands");
    assert_eq!(place.lock.held_note(&place.pool.join("absent")), None);
    filled(&place.start(), "arena", 4096);
    filled(&place.start(), "arena", 4096);
    let said = format!(
        "2 files of 8192 bytes in length stand in {} from an earlier start, and stay while the pool stays \
         mounted and the files are left",
        place.owner_dir().display()
    );
    assert_eq!(place.lock.held_note(&place.pool), Some(said));
    fs::write(place.owner_dir().join("stray"), b"").unwrap();
    let unread = place.lock.held_note(&place.pool).unwrap();
    let opens = format!(
        "what stands of this owner's memory under {} did not read: ",
        place.pool.display()
    );
    assert!(unread.starts_with(&opens), "{unread}");
}

#[test]
fn a_clean_up_unlinks_behind_an_entry_whose_length_does_not_read() {
    let place = Place::new();
    let start = place.start();
    filled(&start, "arena", 4096);
    std::os::unix::fs::symlink("/nowhere/else", start.path().join("dangling")).unwrap();
    let removed = start.clear_released().unwrap();
    assert_eq!(removed.files, 2, "the link and the file are both unlinked");
    assert!(!start.path().exists());
}

#[test]
fn a_short_pool_s_line_tells_this_owner_s_earlier_files_from_another_owner_s_and_names_the_reboot_for_its_own()
 {
    let (one, mut other) = (Place::new(), Place::new());
    let _ = fs::remove_dir_all(std::mem::replace(&mut other.pool, one.pool.clone()));
    let pool = one.pool.display();
    let start = one.lock.held_start(&one.pool).unwrap();
    let short = |free: &str| {
        format!(
            "the hugepage pool {pool} is short: the arena takes 64 pages of 2097152 bytes and {free} are free"
        )
    };
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(3), &[(0, 3)]),
        short("3")
    );

    filled(&other.start(), "arena", 4096);
    let others = format!(
        "; 1 file of 4096 bytes in length of another owner of this host, running or ended, under {}",
        other.owner_dir().display()
    );
    let beside = format!("{}{others}", short("3"));
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(3), &[(0, 3)]),
        beside,
        "another owner's files ask for no reboot"
    );
    const PAGE: u64 = 2 << 20;
    filled(start.directory().unwrap(), "engine", 50 * PAGE);
    let own = format!(
        "; this start itself holds 1 file of 104857600 bytes in length under {}",
        one.owner_dir().display()
    );
    let mut parts = [
        (one.owner_dir(), own.clone()),
        (other.owner_dir(), others.clone()),
    ];
    parts.sort();
    let stood: String = parts.iter().map(|(_, part)| part.as_str()).collect();
    assert_eq!(
        start.short_pool(64, PAGE, Some(3), &[(0, 3)]),
        format!("{}{stood}", short("3")),
        "a start short by what it holds itself asks for no reboot"
    );

    filled(&one.start(), "arena", PAGE);
    let earlier = format!(
        "{own}; earlier starts of this owner left 1 file of 2097152 bytes in length under {}",
        one.owner_dir().display()
    );
    let mut parts = [(one.owner_dir(), earlier), (other.owner_dir(), others)];
    parts.sort();
    let stood: String = parts.iter().map(|(_, part)| part.as_str()).collect();
    let reboot = "; this owner's earlier files keep their pages until the instance reboots by a platform \
                  reset, the reboot that step M1 of RB-hold-device asks for, and a stop and start of the \
                  instance loses a local disk";
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(63), &[(0, 63)]),
        format!("{}{stood}{reboot}", short("63"))
    );
    assert_eq!(
        start.short_pool(64, PAGE, Some(62), &[(0, 62)]),
        format!(
            "{}{stood}; the earlier files hold 1 of its pages, so a reboot alone leaves it short by 1: give \
             the pool more pages",
            short("62")
        ),
        "the one page of the earlier start does not make up two"
    );
    assert_eq!(
        start.short_pool(64, 2 << 20, None, &[]),
        format!("{}{stood}", short("an unread count of")),
        "an unread count asks for no reboot"
    );
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(64), &[(0, 64)]),
        format!(
            "the hugepage pool {pool} holds the pages and the mapping still ended for want of memory: the \
             arena takes 64 pages of 2097152 bytes and 64 are free{stood}; the mapping met a limit on this \
             start, as the hugetlb limit of its control group, and a reboot of the host lifts no such limit"
        )
    );
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(128), &[(0, 64), (1, 64)]),
        format!(
            "the hugepage pool {pool} holds the pages and the mapping still ended for want of memory: the \
             arena takes 64 pages of 2097152 bytes and 128 are free{stood}; the mapping met a limit on this \
             start, as the hugetlb limit of its control group, and a reboot of the host lifts no such limit"
        ),
        "each node holds the arena's pages"
    );
    assert_eq!(
        start.short_pool(64, 2 << 20, Some(126), &[(0, 63), (1, 63)]),
        format!(
            "the hugepage pool {pool} holds the pages and the mapping still ended for want of memory: the \
             arena takes 64 pages of 2097152 bytes and 126 are free, 63 on node 0 and 63 on node 1{stood}; \
             the mapping met a shortage on the memory nodes this start takes pages from, or a limit on \
             this start, as the hugetlb limit of its control group, and a reboot of the host lifts a \
             shortage that files keep and no limit of a control group{reboot}"
        ),
        "a line that names the control group alone beside a node that is short names the wrong cause"
    );
    let far = start.short_pool(64, PAGE, Some(64), &[(0, 3), (1, 61)]);
    assert!(
        far.ends_with("and no limit of a control group"),
        "no node holds the arena with the earlier start's one page: {far}"
    );
}

#[test]
fn a_pool_its_group_or_other_users_can_write_is_refused_unless_its_sticky_bit_stands() {
    for mode in [0o770, 0o2775, 0o707, 0o777] {
        let place = Place::new();
        fs::set_permissions(&place.pool, fs::Permissions::from_mode(mode)).unwrap();
        let refused = place.lock.held_memory(&place.pool).unwrap_err();
        let said = format!(
            "{}: the pool's group or other users can write it and its sticky bit is clear, so another user \
             can rename this owner's directory",
            place.pool.display()
        );
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{mode:o}"
        );
        assert_eq!(refused.to_string(), said, "{mode:o}");
        let start = place.lock.held_start(&place.pool).unwrap();
        assert_eq!(start.directory().unwrap_err().to_string(), said, "{mode:o}");
        assert_eq!(
            names(&place.pool),
            [""; 0],
            "{mode:o}: a refused pool gets no entry"
        );
    }
    for mode in [0o1770, 0o1777, 0o3775, 0o755, 0o700] {
        let place = Place::new();
        fs::set_permissions(&place.pool, fs::Permissions::from_mode(mode)).unwrap();
        filled(&place.start(), "arena", 4096);
        let standing = place.lock.held_standing(&place.pool).unwrap();
        assert_eq!(standing.held.files, 1, "{mode:o}");
    }
}

#[test]
fn a_pool_is_taken_where_root_or_this_user_owns_it_and_refused_where_a_third_user_does() {
    let own = fs::metadata("/proc/thread-self").unwrap().uid();
    let third = own.wrapping_add(1).max(1);
    let said = "a user other than root and this owner's owns the pool and can rename this owner's directory";
    for mode in [0o1777, 0o700] {
        assert_eq!(super::kept(mode, 0, own), Ok(()), "root, {mode:o}");
        assert_eq!(super::kept(mode, own, own), Ok(()), "this user, {mode:o}");
        assert_eq!(
            super::kept(mode, third, own),
            Err(said),
            "a third, {mode:o}"
        );
    }
    let root = super::HeldDirectory::open(Path::new("/proc")).unwrap();
    assert_eq!(
        root.metadata().unwrap().uid(),
        0,
        "premise: root owns /proc"
    );
    super::kept_pool(&root, Path::new("/proc")).expect("a pool that root owns is taken");
}

const KILLED: &str = "bind::held_memory::tests::\
                      a_child_lays_the_mark_and_fills_two_files_under_the_lock_it_is_handed";
const KILLED_STATE: &str = "KESTRIKE_HELD_KILLED_STATE";
const KILLED_POOL: &str = "KESTRIKE_HELD_KILLED_POOL";
const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

#[test]
fn a_child_lays_the_mark_and_fills_two_files_under_the_lock_it_is_handed() {
    if !exact_child::is_child(KILLED) {
        return;
    }
    exact_child::report(&exact_child::entered(KILLED));
    let handed = |name: &str| PathBuf::from(std::env::var_os(name).expect("premise: a directory"));
    let lock =
        OwnerLock::acquire(&handed(KILLED_STATE)).expect("premise: the child takes the lock");
    let _mark = lock
        .lay_boot_mark(BOOT)
        .expect("premise: the child lays the mark");
    let start = lock.held_start(&handed(KILLED_POOL)).unwrap();
    let held = start.directory().unwrap();
    filled(held, "arena", 8192);
    filled(held, "library-0", 8192);
    rendezvous("filled")
}

#[test]
fn a_child_killed_by_sigkill_leaves_its_mark_and_its_files_and_the_next_start_is_refused_or_goes_on_beside_them()
 {
    let user = fs::metadata("/proc/self").unwrap().uid();
    let state = crate::scratch::own_dir(&states(user), "held-killed", 0o700);
    let pool = crate::scratch::own_dir(&states(user), "held-killed-pool", 0o700);
    let env = [
        (KILLED_STATE, state.as_os_str()),
        (KILLED_POOL, pool.as_os_str()),
        (STRAY, OsStr::new("60000")),
    ];
    let mut child = ExactChild::spawn(KILLED, &env).expect("premise: the child starts");
    let until = Instant::now() + Duration::from_secs(60);
    let mut reached_fill = false;
    while !reached_fill {
        let Some(report) = child.next_report(until) else {
            break;
        };
        reached_fill = report == reached("filled");
    }
    let beside = OwnerLock::acquire(&state).map(drop);
    let outcome = child.kill();
    assert_eq!(
        beside.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::WouldBlock),
        "no start takes the lock, and so removes no file, beside a start that holds files"
    );
    assert!(reached_fill, "the child reports its files: {outcome:?}");
    let killed = matches!(
        outcome,
        Outcome::Crashed {
            signal: libc::SIGKILL,
            ..
        }
    );
    assert!(killed, "{outcome:?}");

    let lock = OwnerLock::acquire(&state).expect("the kill ended the child's owner lock");
    assert!(
        lock.current_boot_mark(BOOT).is_some(),
        "the child's mark stands"
    );
    let owner = owner_under(&state, &pool);
    assert_eq!(names(&owner.join("0")), ["arena", "library-0"]);
    let stand = format!(
        "2 files of 16384 bytes in length stand in {}",
        owner.display()
    );

    let shown = Some(("i-0123456789abcdef0", BOOT));
    let ahead = marked_ahead(&state, shown);
    let refused = quiet_boot(&Host::system(), &lock, shown, &ahead, &pool).unwrap_err();
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    let said = format!(
        "cell-unstopped holds this boot's id: a process may have taken this state directory's device in this \
         boot, and no proof of a quiet controller lifts the mark: the mappings: Io({absent:?}); {stand} and \
         stay while the pool stays mounted and the files are left; reboot the host before the next start"
    );
    assert_eq!(refused, said);
    assert!(
        lock.current_boot_mark(BOOT).is_some(),
        "the refusal keeps the mark"
    );

    let note = lock
        .held_note(&pool)
        .expect("a start that goes on names the files");
    let named = format!(
        "{stand} from an earlier start, and stay while the pool stays mounted and the files are left"
    );
    assert_eq!(note, named);
    let next = lock.held_start(&pool).unwrap();
    let beside = next.directory().unwrap();
    assert_eq!(beside.path(), owner.join("1"));
    filled(beside, "arena", 4096);
    let cleared = next.clear_behind(true).unwrap().map(|held| held.files);
    assert_eq!(cleared, Some(1), "the start clears its own file");
    assert_eq!(names(&owner), ["0"]);
    assert_eq!(
        names(&owner.join("0")),
        ["arena", "library-0"],
        "the killed child's files stand"
    );
    drop(lock);
    for made in [&state, &pool] {
        fs::remove_dir_all(made).unwrap();
    }
}

fn ranges(place: &Place, count: u32) -> HeldRanges {
    let count = NonZeroU32::new(count).unwrap();
    let held = place.lock.held_ranges(&place.pool, count).unwrap();
    for k in 0..count.get() {
        let range = held.range(k).unwrap();
        filled(range.directory().unwrap(), "arena", 4096);
    }
    held
}

fn unlocked(directory: &Path) -> bool {
    let beside = fs::File::open(directory).unwrap();
    crate::bind::lock::alone_on(&beside, 0).unwrap()
}

#[test]
fn a_living_start_s_directory_is_locked_and_leaves_the_native_library_s_flock_free() {
    let place = Place::new();
    let alone = place.lock.held_start(&place.pool).unwrap();
    let held = ranges(&place, 2);
    let shared = [held.start(), held.range(0).unwrap(), held.range(1).unwrap()];
    let shared = shared.map(|held| held.directory().unwrap());
    for directory in [alone.directory().unwrap()].into_iter().chain(shared) {
        let (path, at) = (directory.path(), directory.path().display());
        assert!(!unlocked(path), "{at}: a living start holds its lock");
        let library = fs::File::open(path).unwrap();
        let flocked = library.try_lock();
        assert!(
            flocked.is_ok(),
            "{at}: the library's flock waits for no one"
        );
    }
}

#[test]
fn the_native_library_s_files_stand_beside_the_ranges_and_go_back_with_them() {
    let place = Place::new();
    let held = ranges(&place, 2);
    filled(held.start().directory().unwrap(), "library-0", 4096);
    let start = place.owner_dir().join("0");
    assert_eq!(names(&start), ["library-0", "owner.0", "owner.1"]);
    assert!(
        !super::RANGE.contains(SWEPT),
        "the library's sweep passes a range over"
    );
    let standing = place.lock.held_standing(&place.pool).unwrap();
    assert_eq!((standing.held.files, standing.held.bytes), (3, 12288));
    assert_eq!(held.start().clear_behind(true).unwrap(), None);
    assert_eq!(names(&start).len(), 3, "the start gives nothing back alone");
    let gone = held.clear_behind(true).unwrap().unwrap();
    assert_eq!((gone.files, gone.bytes), (3, 12288));
    assert!(!start.exists());
}

/// The bit of the proof is a note for a later start. The proof is in hand, so what can go goes without it.
#[test]
fn a_directory_that_takes_no_record_of_the_proof_gives_its_files_back_all_the_same() {
    let place = Place::new();
    super::UNRECORDED.set(true);
    let gone = ranges(&place, 2).clear_behind(true).unwrap().unwrap();
    assert_eq!((gone.files, gone.bytes), (2, 8192));
    assert_eq!(
        names(&place.owner_dir()),
        [""; 0],
        "every directory is gone"
    );

    let stuck = ranges(&place, 2);
    let first = stuck.range(0).unwrap().made().unwrap().path().to_owned();
    fs::create_dir(first.join("no-file")).unwrap();
    let stays = stuck.clear_behind(true).unwrap_err().to_string();
    super::UNRECORDED.set(false);
    assert_eq!(names(&first), ["no-file"], "each file goes");
    let unnoted =
        "no later start tries what stays again: its directory took no record of the proof";
    assert!(
        stays.contains("Is a directory") && stays.contains(unnoted),
        "{stays}"
    );
}

/// A right of the group on the new directory is one refusal of its open. Every range laid ahead of it goes as well.
#[test]
fn a_range_s_directory_that_was_made_and_does_not_open_goes_back_with_its_start() {
    use crate::bind::replay_control::ahead_of;
    let place = Place::new();
    let start = place.owner_dir().join("0");
    let count = NonZeroU32::new(2).unwrap();
    let kept = std::rc::Rc::new(std::cell::Cell::new(None));
    let (slot, second) = (std::rc::Rc::clone(&kept), start.join("owner.1"));
    let first = ahead_of("rangeOpen", move || {
        slot.set(Some(ahead_of("rangeOpen", move || {
            fs::set_permissions(&second, fs::Permissions::from_mode(0o750)).unwrap();
        })));
    });
    let refused = place.lock.held_ranges(&place.pool, count).unwrap_err();
    drop((first, kept.take()));
    let refused = refused.to_string();
    let named = format!("{}: the directory grants ", start.join("owner.1").display());
    assert!(refused.starts_with(&named), "{refused}");
    assert_eq!(names(&place.owner_dir()), [""; 0], "no directory is left");
}

#[test]
fn each_range_has_a_directory_of_its_own_under_the_start_s_in_the_order_of_the_ranges() {
    let place = Place::new();
    let held = ranges(&place, 2);
    let start = place.owner_dir().join("0");
    assert_eq!(names(&start), ["owner.0", "owner.1"]);
    for (k, name) in ["owner.0", "owner.1"].into_iter().enumerate() {
        let range = held.range(k as u32).unwrap();
        assert_eq!(range.made().unwrap().path(), start.join(name));
        assert_eq!(names(&start.join(name)), ["arena"]);
        let mode = fs::metadata(start.join(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o1700, "{name} is locked and private");
    }
    assert!(held.range(2).is_none(), "no third range was asked for");
    let standing = place.lock.held_standing(&place.pool).unwrap();
    assert_eq!((standing.held.files, standing.held.bytes), (2, 8192));

    let own = held.range(0).unwrap();
    let line = own.short_pool(2, 4096, Some(0), &[]);
    assert!(!line.contains("earlier starts of this owner"), "{line}");
    let alone = place.lock.held_start(&place.pool).unwrap();
    let path = alone.directory().unwrap().path().to_owned();
    assert_eq!(path, place.owner_dir().join("1"), "one owner has no range");
    let line = alone.short_pool(2, 4096, Some(0), &[]);
    let earlier = "earlier starts of this owner left 2 files of 8192 bytes in length";
    assert!(line.contains(earlier), "{line}");
}

#[test]
fn a_range_s_files_go_back_behind_the_drive_s_close_alone_and_then_with_every_range_s() {
    let place = Place::new();
    let held = ranges(&place, 2);
    let start = place.owner_dir().join("0");
    let ended_well = held.range(0).unwrap();
    assert_eq!(ended_well.clear_behind(true).unwrap(), None);
    assert_eq!(
        names(&start.join("owner.0")),
        ["arena"],
        "it ended well, alone"
    );
    assert_eq!(
        held.clear_behind(false).unwrap(),
        None,
        "the close was kept"
    );
    for name in ["owner.0", "owner.1"] {
        assert_eq!(names(&start.join(name)), ["arena"], "{name} stays");
    }
    let gone = held.clear_behind(true).unwrap().unwrap();
    assert_eq!((gone.files, gone.bytes), (2, 8192));
    assert!(
        !start.exists(),
        "the start's directory goes behind its ranges'"
    );
}

#[test]
fn a_drive_whose_close_was_kept_leaves_every_range_s_files_under_their_locks() {
    let place = Place::new();
    let held = ranges(&place, 2);
    let start = place.owner_dir().join("0");
    drop(held);
    for name in ["owner.0", "owner.1"] {
        assert_eq!(names(&start.join(name)), ["arena"], "{name} stays");
        assert!(
            !unlocked(&start.join(name)),
            "{name}: the process keeps its lock"
        );
    }
}
