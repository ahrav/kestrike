//! An ordinary scratch pool yields `None` from `HeldMemory::page_bytes()`.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::super::authority_tests::states;
use super::super::{HeldMemory, OwnerLock};
use super::SWEPT;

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
        let state = fs::metadata(&self.state).unwrap();
        let name = format!("kestrike-held-{:x}-{:x}", state.dev(), state.ino());
        self.pool.join(name)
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
    for dir in [place.owner_dir(), first.path().to_owned()] {
        let mode = fs::metadata(dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o700);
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
            "2 files of 12288 bytes stand in {}",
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
    assert!(open.to_string().ends_with("mode exceeds 0700"), "{open}");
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
