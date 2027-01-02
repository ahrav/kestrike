//! The run's own node: what it is made of, each refusal of it, and its removal. No process but root makes a device node, so a case hands in the making, and the one case of the kernel's own says where it did not run.

use std::fs::Permissions;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::Path;

use super::super::cell::binding::OwnerLock;
use super::super::cell::commands::own_euid;
use super::super::io2::tenure_tests::{Dir, names};
use super::own_node::{Make, OWN_NODE, OwnNode, Standing, made};

/// A state directory of mode 0700 in a scratch directory of its own.
fn state() -> (Dir, std::path::PathBuf) {
    let dir = Dir::new();
    let state = dir.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    (dir, state)
}

/// A making that leaves a file at the name and reads it back as `standing`.
fn reading(standing: Standing) -> impl Fn(&Path, u64) -> Result<Standing, String> {
    move |at, _| {
        std::fs::write(at, "").unwrap();
        Ok(standing)
    }
}

/// A making that no case here may reach.
fn unasked(at: &Path, _: u64) -> Result<Standing, String> {
    panic!("a node is made at {}", at.display())
}

/// A whole node of the number 259:1 that the user of the case owns.
fn whole() -> Standing {
    Standing {
        mode: libc::S_IFBLK | 0o600,
        rdev: 66_305,
        owner: own_euid(),
    }
}

/// The writer is handed the node's name below the state path, and the node stands until its value goes, by the call that removes it or by a drop. What was made is taken only as a block node of mode 0600 with the number that was asked for and the directory's owner. Anything else is refused by the state's variable, and so is a making that fails. No refusal leaves an entry.
#[test]
fn a_node_is_taken_as_it_was_asked_for_and_leaves_with_its_value() {
    let (_dir, state) = state();
    let lock = OwnerLock::acquire(&state).unwrap();
    let asked = |make: Make<'_>| OwnNode::made_by(make, (&state, Some(&lock)), own_euid(), 66_305);
    let taken = || asked(&reading(whole())).unwrap_or_else(|refused| panic!("{refused}"));
    let node = taken();
    assert_eq!(node.handed(), state.join("cell-raw-node"));
    assert_eq!(names(&state), ["bind.lock", "cell-raw-node"]);
    assert_eq!(node.removed(), Ok(()));
    assert_eq!(names(&state), ["bind.lock"], "behind the removal");
    drop(taken());
    assert_eq!(names(&state), ["bind.lock"], "behind a drop");
    let other = "KESTRIKE_CELL_STATE: cell-raw-node: what was made reads as no block node of mode 0600 with the held device's number and the owner of the state directory";
    for standing in [
        Standing {
            rdev: 66_306,
            ..whole()
        },
        Standing {
            owner: own_euid() + 1,
            ..whole()
        },
        Standing {
            mode: libc::S_IFCHR | 0o600,
            ..whole()
        },
        Standing {
            mode: libc::S_IFLNK | 0o777,
            ..whole()
        },
        Standing {
            mode: libc::S_IFBLK | 0o660,
            ..whole()
        },
    ] {
        let refused = asked(&reading(standing)).map(drop);
        assert_eq!(refused, Err(other.to_owned()), "{standing:?}");
        assert_eq!(names(&state), ["bind.lock"], "{standing:?}");
    }
    let refused = asked(&|_, _| Err("no node".to_owned())).map(drop);
    let failed = "KESTRIKE_CELL_STATE: cell-raw-node: no node";
    assert_eq!(refused, Err(failed.to_owned()));
}

/// The node is made only in a directory of mode 0700 that the named owner owns, whose owner lock the run holds and which the state path names, and only where nothing stands at its name. Each of these is refused by the state's variable with no node made, and the entry that stands at the name stays as it was.
#[test]
fn a_directory_that_is_not_the_run_s_own_or_holds_the_name_gets_no_node() {
    let (dir, state) = state();
    let lock = OwnerLock::acquire(&state).unwrap();
    let asked = |lock, owner| {
        let refused = OwnNode::made_by(&unasked, (&state, lock), owner, 66_305).map(drop);
        refused.expect_err("a refusal")
    };
    let own = own_euid();
    let rule = "KESTRIKE_CELL_STATE: a directory of mode 0700 that the command's user owns";
    assert_eq!(asked(Some(&lock), own + 1), rule, "another owner");
    std::fs::set_permissions(&state, Permissions::from_mode(0o755)).unwrap();
    assert_eq!(asked(Some(&lock), own), rule, "a mode of 0755");
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let unlocked = "KESTRIKE_CELL_STATE: cell-raw-node: no owner lock holds the directory";
    assert_eq!(asked(None, own), unlocked);
    let node = state.join(OWN_NODE);
    std::fs::write(&node, "another's").unwrap();
    let stands = "KESTRIKE_CELL_STATE: cell-raw-node: it stands in the state directory, where a run that was killed can have left it, and this entry takes away no node that it did not make";
    assert_eq!(asked(Some(&lock), own), stands);
    assert_eq!(std::fs::read_to_string(&node).unwrap(), "another's");
    std::fs::rename(&state, dir.path().join("moved")).unwrap();
    std::fs::create_dir(&state).unwrap();
    let elsewhere = "KESTRIKE_CELL_STATE: the state directory's path names another directory than the locked one";
    assert_eq!(asked(Some(&lock), own), elsewhere);
}

/// `fio-run` takes no device name that holds a semicolon, a hash sign or a control character, and its refusal lies behind the mark, where it reads as a writer whose end is not proven. So a state path that holds one is refused by the state's variable, with the character named and no node made. A colon and a space inside the path pass, as `fio-run` takes both.
#[test]
fn a_state_path_that_fio_run_takes_no_device_below_gets_no_node() {
    let dir = Dir::new();
    for (name, named) in [
        ("a;b", Some("';'")),
        ("a#b", Some("'#'")),
        ("a\tb", Some(r"'\t'")),
        ("a:b c", None),
    ] {
        let state = dir.path().join(name);
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
        let lock = OwnerLock::acquire(&state).unwrap();
        let make = |at: &Path, rdev: u64| {
            assert_eq!(named, None, "a node is made below {name:?}");
            reading(whole())(at, rdev)
        };
        let asked = OwnNode::made_by(&make, (&state, Some(&lock)), own_euid(), 66_305).map(drop);
        let expected = named.map_or(Ok(()), |one| {
            Err(format!("KESTRIKE_CELL_STATE: its path holds {one}: fio-run is handed the run's own node below it as its device, and takes no name with ';', '#' or a control character"))
        });
        assert_eq!(asked, expected, "{name:?}");
    }
}

/// A state directory on a mount that opens no device node is refused in words of its own, ahead of the node's making. The mount of the case is one of procfs or sysfs, where no account can make an entry: another mount can lie over a row of the list, and a node made there as root would stay.
#[test]
fn a_mount_that_opens_no_device_node_is_refused_ahead_of_the_making() {
    let list = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    let nodev = list.lines().find_map(|row| {
        let (row, behind) = row.split_once(" - ")?;
        let fields: Vec<&str> = row.split(' ').collect();
        let named = fields[5].split(',').any(|option| option == "nodev");
        let kernel_s = behind.starts_with("proc ") || behind.starts_with("sysfs ");
        let at = Path::new(fields[4]);
        (named && kernel_s && std::fs::read_dir(at).is_ok()).then(|| at.to_owned())
    });
    let Some(mount) = nodev else {
        eprintln!("not run: no mount of procfs or sysfs on this host is nodev");
        return;
    };
    let at = mount.join("cell-raw-node-of-a-case");
    let refused = "the state directory's mount is nodev, so no node in it opens a device";
    assert_eq!(made(&at, 66_305), Err(refused.to_owned()), "{mount:?}");
    assert!(std::fs::symlink_metadata(&at).is_err());
}

/// The kernel's own making gives a block node of mode 0600 with the number that was asked for, and refuses a name that stands. Where the host makes no device node for the account, the making says so, and the case says that it did not run.
#[test]
fn the_kernel_makes_the_node_that_is_asked_for() {
    let dir = Dir::new();
    let at = dir.path().join("node");
    let standing = match made(&at, libc::makedev(259, 1)) {
        Ok(standing) => standing,
        Err(why) => {
            let refused = "the host makes no block node there: PermissionDenied";
            let nodev = "the state directory's mount is nodev, so no node in it opens a device";
            assert!([refused, nodev].contains(&why.as_str()), "{why}");
            assert!(std::fs::symlink_metadata(&at).is_err());
            eprintln!("not run: {why}");
            return;
        }
    };
    let found = std::fs::symlink_metadata(&at).unwrap();
    assert!(found.file_type().is_block_device());
    assert_eq!((found.rdev(), found.mode() & 0o7777), (66_305, 0o600));
    assert_eq!(standing, whole());
    let again = made(&at, libc::makedev(259, 2)).expect_err("a name that stands");
    assert!(
        again.starts_with("it stands in the state directory"),
        "{again}"
    );
    assert_eq!(std::fs::symlink_metadata(&at).unwrap().rdev(), 66_305);
}
