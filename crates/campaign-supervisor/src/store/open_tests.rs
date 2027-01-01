//! Startup: the lock, the startup barrier, the staging sweep and the state
//! marker, against real state directories on the Cargo target directory's
//! filesystem.

use std::fs::{self, DirBuilder, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::fixture::{
    Case, Snapshot, name, observed, recovered, replace, scripted, snapshot, traced,
};
use super::{Error, Refusal, Store, Unreadable, view};
use crate::exit::{Exit, Supervisor};
use crate::step::{Outcome, Step};
use crate::sys;

/// A second controller on a locked state directory gets `Busy`, which
/// exits 3, leaves the holder's staged file and every other entry
/// unchanged, and opens once the first controller is gone. The lock is
/// taken on the state directory's own handle, so this holds on whatever
/// filesystem holds the target directory.
#[test]
fn a_second_controller_exits_3_while_the_first_holds_the_lock() {
    let case = Case::new();
    let first = Store::open(&case.state).expect("the first controller opens");
    fs::write(
        case.state.join(".staging/00000000000000ff.record"),
        b"staged",
    )
    .expect("a staged file is planted");
    let before = snapshot(&case.state);
    let second = Store::open(&case.state);
    assert!(matches!(second, Err(Error::Busy)));
    assert_eq!(Exit::Supervisor(second.unwrap_err().exit()).code(), 3);
    assert_eq!(snapshot(&case.state), before);
    drop(first);
    Store::open(&case.state).expect("the lock is free once the holder closes");
}

/// Startup syncs the state directory and its parent before its first
/// mutation, on a fresh directory and on a marked one holding a record, so
/// no record is acknowledged in a directory entry a crash or VM reset can
/// drop.
#[test]
fn startup_syncs_the_directory_and_its_parent_before_any_mutation() {
    for marked in [false, true] {
        let case = Case::new();
        if marked {
            let store = Store::open(&case.state).expect("the store initializes");
            store
                .create_once(store.root(), &name("record"), b"record")
                .expect("the record is created");
        }
        let (opened, reached) = scripted(None, || Store::open(&case.state));
        opened.expect("the open ran").expect("the store opens");
        let mutates = |step: &Step| {
            matches!(
                step,
                Step::Mkdir | Step::Unlink | Step::Write | Step::Rename
            )
        };
        let first = reached
            .iter()
            .position(mutates)
            .expect("startup mutates the directory");
        let syncs = reached[..first]
            .iter()
            .filter(|&&step| step == Step::Sync)
            .count();
        assert_eq!(syncs, 2, "marked {marked}: {reached:?}");
    }
}

/// A state directory that holds entries but no marker, such as a `jobs`
/// directory, is refused before the store writes anything into it. So is
/// an unmarked directory whose only entry is a `.staging` directory
/// holding a file an interrupted startup never leaves.
#[test]
fn a_directory_with_jobs_and_no_marker_is_refused_unchanged() {
    let case = Case::new();
    fs::create_dir(case.state.join("jobs")).expect("the jobs directory is made");
    let before = snapshot(&case.state);
    let refused = Store::open(&case.state);
    assert!(
        matches!(refused, Err(Error::Refused(Refusal::Unmarked))),
        "{refused:?}"
    );
    assert_eq!(snapshot(&case.state), before);
}

/// An unmarked directory whose only entry is a `.staging` directory is
/// refused unchanged when that directory holds a name an interrupted
/// startup never leaves: a foreign file, or a name that only resembles the
/// marker's staged file of this root, with another inode's prefix, a
/// non-hex prefix, or this root's prefix and another suffix.
#[test]
fn a_foreign_staged_name_is_refused_unchanged() {
    let ino = |case: &Case| fs::metadata(&case.state).expect("the state stats").ino();
    let names: [fn(u64) -> String; 4] = [
        |_| "report.json".into(),
        |ino| format!("{:016x}..state", ino + 1),
        |_| "abcdefghijklmnopq..state".into(),
        |ino| format!("{ino:016x}..stat"),
    ];
    for staged in names {
        let case = Case::new();
        let staged = staged(ino(&case));
        fs::create_dir(case.state.join(".staging")).expect("the staging directory is made");
        fs::write(case.state.join(".staging").join(&staged), b"x").expect("a file is planted");
        let before = snapshot(&case.state);
        let refused = Store::open(&case.state);
        assert!(
            matches!(refused, Err(Error::Refused(Refusal::Unmarked))),
            "{staged}: {refused:?}"
        );
        assert_eq!(snapshot(&case.state), before, "{staged}");
    }
}

/// A `.state` directory or a `.staging` symlink is an unreadable store
/// entry: the open exits 4 and leaves the directory, the symlink and its
/// target unchanged.
#[test]
fn a_store_entry_of_the_wrong_kind_is_unreadable() {
    let case = Case::new();
    fs::create_dir(case.state.join(".state")).expect("the directory is made");
    let before = snapshot(&case.state);
    let refused = Store::open(&case.state);
    assert!(
        matches!(&refused, Err(Error::Unreadable(Unreadable::NotRegular))),
        "{refused:?}"
    );
    assert_eq!(refused.unwrap_err().exit(), Supervisor::Held);
    assert_eq!(snapshot(&case.state), before);
    let case = Case::new();
    let elsewhere = case.root.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the directory is made");
    symlink(&elsewhere, case.state.join(".staging")).expect("the link is made");
    let refused = Store::open(&case.state);
    assert!(
        matches!(&refused, Err(Error::Unreadable(Unreadable::Symlink))),
        "{refused:?}"
    );
    assert_eq!(refused.unwrap_err().exit(), Supervisor::Held);
    let link = fs::read_link(case.state.join(".staging")).expect("the symlink stays");
    assert_eq!(link, elsewhere);
    assert!(snapshot(&elsewhere).is_empty());
    assert_eq!(
        fs::read_dir(&case.state).expect("the state lists").count(),
        1
    );
}

/// A state directory replaced during startup fails the open with
/// `Replaced`, exit 4, and the replacement stays empty.
#[test]
fn a_state_directory_replaced_during_startup_fails_the_open() {
    let case = Case::new();
    let (state, old) = (case.state.clone(), case.root.join("old"));
    let mut moved = false;
    let observe = move |at| {
        if at == Step::Rename && !moved {
            moved = true;
            replace(&state, &old);
        }
    };
    let opened = observed(observe, || Store::open(&case.state));
    assert!(matches!(&opened, Err(Error::Replaced)), "{opened:?}");
    assert_eq!(opened.unwrap_err().exit(), Supervisor::Held);
    assert!(snapshot(&case.state).is_empty());
}

/// On a marked directory, a probe destination already present when the
/// startup probe renames fails the no-replace rename with `EEXIST` and
/// keeps its bytes, so the probe distinguishes no-replace rename from a
/// plain one.
#[test]
fn the_startup_probe_renames_without_replacing() {
    let case = Case::new();
    drop(Store::open(&case.state).expect("the store initializes"));
    let probed = case.state.join(".staging/probed");
    let planted = probed.clone();
    let observe = move |at| {
        if at == Step::Rename {
            fs::write(&planted, b"planted").expect("the destination is planted");
        }
    };
    let opened = observed(observe, || Store::open(&case.state));
    let exists = std::io::ErrorKind::AlreadyExists;
    assert!(
        matches!(&opened, Err(Error::Io(error)) if error.kind() == exists),
        "{opened:?}"
    );
    assert_eq!(
        fs::read(&probed).expect("the destination stays"),
        b"planted"
    );
}

/// A store opened through a relative path keeps checking the directory it
/// locked after the working directory changes, because it holds the
/// absolute path.
#[test]
fn a_relative_path_names_the_same_directory_after_a_directory_change() {
    let case = Case::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            sys::private_fs(0o077).expect("the thread gets its own working directory");
            std::env::set_current_dir(&case.root).expect("the working directory changes");
            let store = Store::open("state".as_ref()).expect("the relative path opens");
            std::env::set_current_dir(&case.state).expect("the working directory changes");
            store
                .create_once(store.root(), &name("record"), b"record")
                .expect("the publication is acknowledged");
        });
    });
    assert_eq!(
        fs::read(case.state.join("record")).expect("it reads"),
        b"record"
    );
}

/// An empty directory gains the marker, a marker of other bytes is
/// refused, and a marked directory opens unchanged.
#[test]
fn the_marker_is_written_once_and_checked_on_every_open() {
    let case = Case::new();
    drop(Store::open(&case.state).expect("an empty directory initializes"));
    assert_eq!(
        fs::read(case.state.join(".state")).expect("the marker exists"),
        super::MARKER_BYTES
    );
    let marked = snapshot(&case.state);
    drop(Store::open(&case.state).expect("a marked directory opens"));
    assert_eq!(snapshot(&case.state), marked);
    fs::write(case.state.join(".state"), b"other\n").expect("the marker is overwritten");
    assert!(matches!(
        Store::open(&case.state),
        Err(Error::Refused(Refusal::Marker))
    ));
}

/// Staged files a crash left are removed at startup and never listed; a
/// staging directory past its sweep bound holds the state with exit 4.
#[test]
fn startup_sweeps_staged_files_within_its_bound() {
    let case = Case::new();
    drop(Store::open(&case.state).expect("the store initializes"));
    let staging = case.state.join(".staging");
    fs::write(staging.join("00000000000000ff.record"), b"partial")
        .expect("a staged file is planted");
    let store = Store::open(&case.state).expect("the store reopens");
    assert_eq!(
        fs::read_dir(&staging)
            .expect("the staging directory lists")
            .count(),
        0
    );
    // The marker and the staging directory are dot-named, so the root
    // lists no entry.
    assert_eq!(store.list(store.root(), 8).expect("the root lists"), []);
    drop(store);
    for index in 0..=super::SWEEP_BOUND {
        fs::write(staging.join(format!("{index:016x}.record")), b"")
            .expect("a staged file is planted");
    }
    let refused = Store::open(&case.state);
    assert!(matches!(refused, Err(Error::ScanBound)), "{refused:?}");
    assert_eq!(refused.unwrap_err().exit(), Supervisor::Held);
}

/// A missing state directory, a directory of another mode, a symlink at
/// the state path and a directory on another filesystem type are refused,
/// and the missing one is never created.
#[test]
fn missing_paths_wrong_modes_symlinks_and_filesystems_are_refused() {
    let case = Case::new();
    let missing = Store::open(&case.root.join("missing"));
    assert!(
        matches!(&missing, Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound),
        "{missing:?}"
    );
    assert!(!case.root.join("missing").exists());
    fs::set_permissions(&case.state, fs::Permissions::from_mode(0o750)).expect("the mode changes");
    assert!(matches!(
        Store::open(&case.state),
        Err(Error::Refused(Refusal::Mode(0o750)))
    ));
    let real = case.root.join("real");
    DirBuilder::new()
        .mode(0o700)
        .create(&real)
        .expect("the directory is made");
    symlink(&real, case.root.join("link")).expect("the symlink is made");
    // `O_NOFOLLOW` with `O_DIRECTORY` refuses a symlink with `ENOTDIR`,
    // and a trailing separator or `.` still names the symlink itself.
    for spelling in ["link", "link/", "link/."] {
        let linked = Store::open(&case.root.join(spelling));
        assert!(
            matches!(&linked, Err(Error::Io(error)) if error.raw_os_error() == Some(libc::ENOTDIR)),
            "{spelling}: {linked:?}"
        );
    }
    assert_eq!(fs::read_dir(&real).expect("the target lists").count(), 0);
    let proc = Store::open("/proc".as_ref());
    assert!(
        matches!(proc, Err(Error::Refused(Refusal::Filesystem(ref fstype))) if fstype == "proc"),
        "{proc:?}"
    );
}

/// The store checks a directory against its contract before it takes the
/// directory's lock, so a contract refusal is the same while another open
/// holds that lock. The admitted open is the positive control for
/// `Step::Lock` in the trace. Concurrent test processes resolve
/// `/proc/self` to distinct lock targets.
#[test]
fn a_directory_the_contract_refuses_is_refused_under_a_held_lock_before_the_lock_step() {
    type Open = fn(&Path) -> Result<Store, Error>;
    fn refused(dir: &Path, expected: &Refusal) {
        let held = File::open(dir).expect("the directory opens a second time");
        held.try_lock().expect("the second open takes the lock");
        let opens: [Open; 2] = [Store::open, Store::for_collection];
        for open in opens {
            let (opened, reached) = scripted(None, || open(dir));
            let opened = opened.expect("the open ran");
            assert!(
                matches!(&opened, Err(Error::Refused(refusal)) if refusal == expected),
                "{}: {opened:?}",
                dir.display()
            );
            assert!(
                !reached.contains(&Step::Lock),
                "{}: {reached:?}",
                dir.display()
            );
        }
    }
    let case = Case::new();
    let (opened, reached) = scripted(None, || Store::open(&case.state));
    opened
        .expect("the open ran")
        .expect("an admitted directory opens");
    let locks = reached.iter().filter(|&&step| step == Step::Lock).count();
    assert_eq!(locks, 1, "{reached:?}");

    let own = Path::new("/proc/self")
        .canonicalize()
        .expect("this process has a directory under /proc");
    refused(&own, &Refusal::Filesystem("proc".into()));

    fs::set_permissions(&case.state, fs::Permissions::from_mode(0o750)).expect("the mode changes");
    refused(&case.state, &Refusal::Mode(0o750));
    fs::set_permissions(&case.state, fs::Permissions::from_mode(0o700)).expect("the mode changes");

    std::thread::scope(|scope| {
        scope.spawn(|| {
            sys::private_fs(0o477).expect("the thread gets its own umask");
            refused(&case.state, &Refusal::Umask(Some(0o477)));
        });
    });

    fs::set_permissions(&case.root, fs::Permissions::from_mode(0o770)).expect("the mode changes");
    refused(
        &case.state,
        &Refusal::Ancestor(case.root.display().to_string()),
    );
}

/// A mount directly below a sticky directory that others can write covers
/// an entry that another account can own. The reader plants the mount IDs of
/// the sticky directory and of the entries below it, and a third ID above
/// them, as where the sticky directory is itself a mount. The modes of the
/// sticky directory take the sticky bit, the group's write bit and the
/// others' one each on its own. The judged entry, `level`, is the path's last
/// one or a directory on the way, and for the walk of a path as given it has
/// absent components below it as well.
///
/// With either write bit and no sticky bit the walks by names and the one by
/// handles refuse the sticky directory. With either write bit and the sticky
/// bit they refuse `level` unless the two IDs are read and are one. With no
/// write bit but the owner's they pass. A `..` out of the sticky directory is
/// held to no ID, and the name behind it is. Rejects a walk that compares for
/// one of the two write bits alone.
///
/// The walks by names refuse `level` too where an error is scripted at a step
/// that reads an ID, and pass an absent path. No walk makes an entry.
#[test]
fn an_entry_below_a_sticky_directory_is_refused_unless_both_read_one_mount_id() {
    let case = Case::new();
    let sticky = case.root.join("sticky");
    let level = sticky.join("level");
    fs::create_dir_all(level.join("state")).expect("the directories are created");
    fs::set_permissions(&level, fs::Permissions::from_mode(0o700)).expect("the mode changes");
    let crossed = |level: &Path, sticky: &Path| {
        format!(
            "the mount ID of {} is unread or is not that of {}, the sticky directory above it \
             that its group or others can write",
            level.display(),
            sticky.display()
        )
    };
    let sentence = crossed(&level, &sticky);
    let refused = |walked: Result<(), Error>, at: &str| match walked {
        Err(Error::Refused(refusal)) => assert_eq!(refusal.to_string(), sentence, "{at}"),
        walked => panic!("{at}: {walked:?}"),
    };
    let told = |walked: Result<(), Error>| match walked {
        Ok(()) => None,
        Err(Error::Refused(Refusal::Ancestor(told))) => Some(told),
        Err(error) => panic!("{error:?}"),
    };
    let planted = |above: Option<u64>, below: Option<u64>| {
        let (sticky, level) = (&sticky, &level);
        move |path: &Path| {
            let id = match path.canonicalize()? {
                path if path.starts_with(level) => below,
                path if path == *sticky => above,
                _ => Some(5),
            };
            id.ok_or_else(|| std::io::Error::from_raw_os_error(libc::ENOSYS))
        }
    };
    let inner = level.join("state");
    let below_absent = level.join("absent/state");
    let named = |handle: &File| fs::read_link(format!("/proc/self/fd/{}", handle.as_raw_fd()));
    for mode in [0o755, 0o775, 0o757, 0o777, 0o1755, 0o1775, 0o1757, 0o1777] {
        fs::set_permissions(&sticky, fs::Permissions::from_mode(mode)).expect("the mode changes");
        for (above, below, one) in [
            (Some(7), Some(7), true),
            (Some(7), Some(8), false),
            (None, Some(7), false),
            (Some(7), None, false),
            (None, None, false),
        ] {
            let planted = planted(above, below);
            let expected = match mode {
                0o755 | 0o1755 => None,
                0o775 | 0o757 | 0o777 => Some(sticky.display().to_string()),
                _ => (!one).then(|| sentence.clone()),
            };
            let held = |walked: Result<(), Error>, walk: &str, path: &Path| {
                let row = format!("{walk} {mode:o} {above:?} {below:?} {}", path.display());
                assert_eq!(told(walked), expected, "{row}");
            };
            for path in [&level, &inner] {
                held(view::ancestors_by(path, planted), "ancestors", path);
                let dir = File::open(path).expect("the directory opens");
                let by_handle = |handle: &File| planted(&named(handle)?);
                let walked = view::ancestors_of_by(path, &dir, by_handle);
                held(walked, "ancestors_of", path);
            }
            for path in [&level, &inner, &below_absent] {
                held(
                    view::given_ancestors_by(path, planted),
                    "given_ancestors",
                    path,
                );
            }
        }
    }
    assert!(!level.join("absent").exists());
    let again = sticky.join("../sticky");
    let spelled = again.join("level");
    for (below, expected) in [(7, None), (8, Some(crossed(&spelled, &again)))] {
        let planted = planted(Some(7), Some(below));
        assert_eq!(told(view::ancestors_by(&spelled, planted)), expected);
        assert_eq!(told(view::given_ancestors_by(&spelled, planted)), expected);
    }
    let absent = sticky.join("absent");
    let found = |path: &Path| match path == absent {
        true => Err(std::io::ErrorKind::NotFound.into()),
        false => Ok(7),
    };
    view::ancestors_by(&absent, found).expect("an absent path is no entry");
    view::given_ancestors_by(&absent, found).expect("an absent component passes");

    type Walk = fn(&Path) -> Result<(), Error>;
    let walks: [Walk; 2] = [super::ancestors, super::given_ancestors];
    for walk in walks {
        let (passed, reached) = scripted(None, || walk(&inner));
        passed.expect("the walk ran").expect("one mount passes");
        let pairs = reached.windows(2).enumerate().skip(1);
        let reads: Vec<usize> = pairs
            .filter(|(_, pair)| *pair == [Step::Open, Step::Stat])
            .flat_map(|(at, _)| [at, at + 1])
            .take(4)
            .collect();
        assert_eq!(reads.len(), 4, "an open and a read an entry: {reached:?}");
        for at in reads {
            let unread = [(at, Outcome::Errno(libc::EACCES))];
            let (walked, _) = scripted(unread, || walk(&inner));
            refused(walked.expect("the walk ran"), &format!("step {at}"));
        }
    }
}

/// The walk by handles takes a directory only where its handles come to the
/// root directory at the level where the path ends. It refuses a path of
/// fewer levels than the directory has above it and one of more, the root's
/// own path for another directory and another path for the root. A root that
/// the reader gives another mount ID at each read is no root, as where a bind
/// mount of it shares its device and inode, and one whose ID is unread fails
/// the walk. Rejects a walk that looks at the last level alone, and one that
/// tells the root by device and inode.
#[test]
fn a_directory_at_another_depth_than_its_path_is_refused_by_the_walk_by_handles() {
    let case = Case::new();
    let stands = case.root.canonicalize().expect("the directory resolves");
    let root = Path::new("/");
    let names = stands.strip_prefix(root).expect("the path is absolute");
    let shorter: PathBuf = root.join(names.components().skip(1).collect::<PathBuf>());
    let longer = Path::new("/more").join(names);
    let walked = |path: &Path, dir: &Path, mount: &dyn Fn(&Path) -> std::io::Result<u64>| {
        let dir = File::open(dir).expect("the directory opens");
        view::ancestors_of_by(path, &dir, |handle| {
            let level = fs::read_link(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
            mount(&level)
        })
    };
    for (path, dir, passes) in [
        (&*stands, &*stands, true),
        (root, root, true),
        (&*shorter, &*stands, false),
        (&*longer, &*stands, false),
        (root, &*stands, false),
        (Path::new("/more"), root, false),
    ] {
        let found = walked(path, dir, &|_| Ok(7));
        let held = match passes {
            true => found.is_ok(),
            false => matches!(found, Err(Error::Replaced)),
        };
        assert!(held, "{} as {}: {found:?}", dir.display(), path.display());
    }
    for path in [&*stands, root] {
        let reads = std::cell::Cell::new(7);
        let apart = walked(path, path, &|level| {
            reads.set(reads.get() + u64::from(level == root));
            Ok(reads.get())
        });
        assert!(matches!(apart, Err(Error::Replaced)), "{apart:?}");
        let unread = walked(path, path, &|level| match level == root {
            true => Err(std::io::Error::from_raw_os_error(libc::ENOSYS)),
            false => Ok(7),
        });
        assert!(
            matches!(&unread, Err(Error::Io(error)) if error.raw_os_error() == Some(libc::ENOSYS)),
            "{unread:?}"
        );
    }
}

/// Each open takes the private `state` of a directory of mode 1777. By the
/// time it reads the two mount IDs of that edge the directory has left its
/// name, which then leads to nothing, and it takes the name again at the first
/// step behind the walk. The open passes, so it read both IDs through the
/// handles that it holds. Where either of the two reads fails instead, the
/// open is refused for the edge. Rejects an open that reads the mode through
/// a handle and a mount ID through a name.
#[test]
fn an_open_reads_both_mount_ids_of_a_sticky_edge_through_its_handles() {
    /// The open, its name, and whether the steps reached end behind the
    /// last one that looks the directory up by its name.
    type Row = (
        &'static str,
        fn(&Path) -> Result<(), Error>,
        fn(&[Step]) -> bool,
    );
    let opened = |reached: &[Step]| reached.ends_with(&[Step::Open, Step::Open, Step::Open]);
    let rows: [Row; 3] = [
        (
            "View::open",
            |path| view::View::open(path).map(drop),
            opened,
        ),
        (
            "View::open_no_symlinks",
            |path| view::View::open_no_symlinks(path).map(drop),
            opened,
        ),
        (
            "Store::open",
            |path| Store::open(path).map(drop),
            |reached| reached.ends_with(&[Step::Check, Step::Open]),
        ),
    ];
    for (open, call, due) in rows {
        let case = Case::new();
        let [at, aside] = ["at", "aside"].map(|name| case.root.join(name));
        let state = at.join("state");
        fs::create_dir_all(&state).expect("the directories are created");
        for (dir, mode) in [(&state, 0o700), (&at, 0o1777)] {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).expect("the mode changes");
        }
        let (name, left, mut reached) = (at.clone(), aside, Vec::new());
        let mut away = None;
        let leave = move |step| {
            reached.push(step);
            if away.is_none() && due(&reached) {
                fs::rename(&name, &left).expect("the directory leaves its name");
                away = Some(true);
            } else if away == Some(true) && !matches!(step, Step::Open | Step::Stat) {
                fs::rename(&left, &name).expect("the directory takes its name again");
                away = Some(false);
            }
        };
        let (passed, reached) = traced(leave, || call(&state));
        passed.unwrap_or_else(|error| panic!("{open}: {error:?} {reached:?}"));
        let behind = (1..=reached.len()).find(|&at| due(&reached[..at]));
        let behind = behind.unwrap_or_else(|| panic!("{open}: no step is due: {reached:?}"));
        let edge = [Step::Open, Step::Stat, Step::Stat, Step::Stat];
        let first = reached[behind..].windows(4).position(|steps| steps == edge);
        let first = behind + first.expect("the walk reads two IDs at the edge");
        for read in [first + 2, first + 3] {
            let (walked, _) = scripted([(read, Outcome::Errno(libc::EACCES))], || call(&state));
            let told = match walked.expect("the open ran") {
                Err(Error::Refused(Refusal::Ancestor(told))) => told,
                walked => panic!("{open} {read}: {walked:?}"),
            };
            assert_eq!(
                told,
                format!(
                    "the mount ID of {} is unread or is not that of {}, the sticky directory \
                     above it that its group or others can write",
                    state.display(),
                    at.display()
                ),
                "{open} {read}"
            );
        }
    }
}

/// Two directories that hold a private `state` take turns at one name: a
/// private one, and one that its group can write with no sticky bit, whose
/// entries every walk refuses. Each open takes the `state` of the second,
/// and the name leads to the private one at some step of the call. Rejects an
/// open that judges the ancestors of a name and not those of the directory
/// that it takes.
#[test]
fn an_open_is_refused_by_the_ancestors_of_the_directory_it_takes() {
    /// The open, its name, whether the private directory has the name first,
    /// and whether the steps reached end at the one ahead of which the two
    /// take turns.
    type Row = (
        &'static str,
        fn(&Path) -> Result<(), Error>,
        bool,
        fn(&[Step]) -> bool,
    );
    let rows: [Row; 3] = [
        // Behind the resolution of the path, ahead of the open.
        (
            "View::open",
            |path| view::View::open(path).map(drop),
            true,
            |reached| reached.len() > 1 && reached.ends_with(&[Step::Open]),
        ),
        // Behind the open.
        (
            "View::open_no_symlinks",
            |path| view::View::open_no_symlinks(path).map(drop),
            false,
            |reached| reached.ends_with(&[Step::Stat]),
        ),
        // Under the lock, ahead of the resolution of the path.
        (
            "Store::open",
            |path| Store::open(path).map(drop),
            true,
            |reached| reached.contains(&Step::Lock) && reached.ends_with(&[Step::Open]),
        ),
    ];
    let mut wrong = Vec::new();
    for (open, call, private_first, due) in rows {
        let case = Case::new();
        let [at, aside, private, shared] =
            ["at", "aside", "private", "shared"].map(|name| case.root.join(name));
        for (dir, mode) in [(&private, 0o700), (&shared, 0o770)] {
            let state = dir.join("state");
            fs::create_dir_all(&state).expect("the directories are created");
            for (dir, mode) in [(&state, 0o700), (dir, mode)] {
                fs::set_permissions(dir, fs::Permissions::from_mode(mode))
                    .expect("the mode changes");
            }
        }
        let (first, second) = match private_first {
            true => (private, shared),
            false => (shared, private),
        };
        fs::rename(first, &at).expect("the first directory takes the name");
        let (name, mut reached, mut done) = (at.clone(), Vec::new(), false);
        let swap = move |step| {
            reached.push(step);
            if done || !due(&reached) {
                return;
            }
            done = true;
            if private_first {
                // The directory goes along, so its identity is that of the one locked.
                fs::rename(name.join("state"), second.join("state")).expect("it moves");
            }
            fs::rename(&name, &aside).expect("the first directory leaves the name");
            fs::rename(&second, &name).expect("the second directory takes the name");
        };
        let (opened, reached) = traced(swap, || call(&at.join("state")));
        assert!(case.root.join("aside").exists(), "{open}: {reached:?}");
        let at = at.display().to_string();
        if !matches!(&opened, Err(Error::Refused(Refusal::Ancestor(named))) if *named == at) {
            wrong.push((open, opened, reached));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Under the lock, both open paths reject a state directory whose mode
/// changed to `0o750`, whose parent directory became group-writable or
/// whose path now names a replacement, before any sync or new entry.
#[test]
fn a_change_completed_before_the_lock_call_is_refused_before_the_first_write() {
    type Open = fn(&Path) -> Result<Store, Error>;
    let opens: [Open; 2] = [Store::open, Store::for_collection];
    for open in opens {
        let case = Case::new();
        let before = snapshot(&case.state);
        let state = case.state.clone();
        let chmod = move |at| {
            if at == Step::Lock {
                fs::set_permissions(&state, fs::Permissions::from_mode(0o750))
                    .expect("the mode changes");
            }
        };
        let (opened, reached) = traced(chmod, || open(&case.state));
        assert!(
            matches!(opened, Err(Error::Refused(Refusal::Mode(0o750)))),
            "{opened:?}"
        );
        assert!(reached.contains(&Step::Lock), "{reached:?}");
        assert!(!reached.contains(&Step::Sync), "{reached:?}");
        assert_eq!(snapshot(&case.state), before);

        let case = Case::new();
        let before = snapshot(&case.state);
        let (root, parent) = (case.root.clone(), case.root.display().to_string());
        let shared = move |at| {
            if at == Step::Lock {
                fs::set_permissions(&root, fs::Permissions::from_mode(0o770))
                    .expect("the mode changes");
            }
        };
        let (opened, reached) = traced(shared, || open(&case.state));
        assert!(
            matches!(&opened, Err(Error::Refused(Refusal::Ancestor(ancestor))) if *ancestor == parent),
            "{opened:?}"
        );
        assert!(reached.contains(&Step::Lock), "{reached:?}");
        assert!(!reached.contains(&Step::Sync), "{reached:?}");
        assert_eq!(snapshot(&case.state), before);

        let case = Case::new();
        let (state, old) = (case.state.clone(), case.root.join("old"));
        let moved = move |at| {
            if at == Step::Lock {
                replace(&state, &old);
            }
        };
        let (opened, reached) = traced(moved, || open(&case.state));
        assert!(matches!(opened, Err(Error::Replaced)), "{opened:?}");
        assert!(reached.contains(&Step::Lock), "{reached:?}");
        assert!(!reached.contains(&Step::Sync), "{reached:?}");
        assert!(snapshot(&case.state).is_empty());
        assert!(snapshot(&case.root.join("old")).is_empty());
    }
}

/// A fault or a kill at every startup step leaves a directory the next
/// startup opens, two recoveries in a row reach the same state holding only
/// the marker, the staging directory and any prior record, and the marker
/// holds its bytes. An interrupted step is retried and the open succeeds,
/// except at `close`. The sweep runs on a fresh directory and on a
/// marked one that holds a record and a staged file a crash left, whose
/// record keeps its bytes and whose staged file is gone.
#[test]
fn startup_recovers_from_a_fault_at_every_step() {
    let fresh: fn(&Path) = |_| {};
    let marked: fn(&Path) = |state| {
        let store = Store::open(state).expect("the store initializes");
        store
            .create_once(store.root(), &name("record"), b"record")
            .expect("the record is created");
        drop(store);
        fs::write(state.join(".staging/00000000000000ff.record"), b"partial")
            .expect("a staged file is planted");
    };
    for prepare in [fresh, marked] {
        let steps = {
            let case = Case::new();
            prepare(&case.state);
            scripted(None, || Store::open(&case.state)).1
        };
        for (index, &at) in steps.iter().enumerate() {
            for outcome in [
                Outcome::Errno(libc::EIO),
                Outcome::Kill,
                Outcome::Errno(libc::EINTR),
            ] {
                let case = Case::new();
                prepare(&case.state);
                let record = fs::read(case.state.join("record")).ok();
                let (opened, reached) =
                    scripted(Some((index, outcome)), || Store::open(&case.state));
                assert!(
                    reached.len() > index,
                    "step {index}: the fault was never reached"
                );
                // An interrupted step is retried, except `close`, which
                // fails the open like any other error.
                let retried = outcome == Outcome::Errno(libc::EINTR) && at != Step::Close;
                let context = format!("step {index} {outcome:?}");
                if let Some(opened) = opened {
                    assert_eq!(opened.is_ok(), retried, "{context}");
                }
                let expected_steps = if retried { steps.len() + 1 } else { index + 1 };
                assert_eq!(reached.len(), expected_steps, "{context}: {reached:?}");
                let mut expected = Snapshot::from([
                    (PathBuf::from(".staging"), None),
                    (PathBuf::from(".state"), Some(super::MARKER_BYTES.to_vec())),
                ]);
                if let Some(record) = &record {
                    expected.insert(PathBuf::from("record"), Some(record.clone()));
                }
                assert_eq!(recovered(&case.state, &context), expected, "{context}");
            }
        }
    }
}

#[test]
fn a_mode_changed_store_refuses_publication_and_stays_poisoned() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("store");
    fs::set_permissions(&case.state, fs::Permissions::from_mode(0o750)).expect("changed mode");
    assert!(matches!(
        store.create_once(store.root(), &name("record"), b"data"),
        Err(Error::Refused(Refusal::Mode(0o750)))
    ));
    assert!(!case.state.join("record").exists());
    fs::set_permissions(&case.state, fs::Permissions::from_mode(0o700)).expect("private mode");
    assert!(matches!(
        store.create_once(store.root(), &name("record"), b"data"),
        Err(Error::Poisoned)
    ));
}
