use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

use super::super::hosted::{WALKED, admitted_on};
use super::*;
use crate::bind::Alias;
use crate::bind::configfs_pin_tests::{
    NO_CHROOT, NO_ID_MAP, NO_MOUNT, NO_USER_NAMESPACE, in_a_copy_by, mount_code, own_user_namespace,
};
use crate::bind::fixture::{not_run, run_body};

const DEADLINE: Duration = Duration::from_secs(60);
const TRIES: Duration = Duration::from_millis(50);
const ID: &str =
    "native::hosted_tests::two_mounts::a_start_takes_one_inode_on_two_mounts_for_two_directories";

fn mount_of(path: &Path) -> u64 {
    HeldDirectory::open(path).unwrap().place().unwrap().mount
}

fn start(state: &str, mappings: &str) -> Start {
    start_with(
        "serve",
        Path::new(state),
        ROUTED,
        &[("--mappings", mappings)],
    )
    .1
}

/// Inside the chroot, `/state` and `/view` reach the same directory through distinct mounts.
fn entered(root: &Path) -> Result<(), i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let binds = libc::MS_BIND | libc::MS_REC;
    mount_code(Path::new("/proc"), &root.join("proc"), c"", binds)?;
    mount_code(&root.join("state"), &root.join("view"), c"", libc::MS_BIND)?;
    let path = CString::new(root.as_os_str().as_bytes()).map_err(|_| NO_CHROOT)?;
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    if unsafe { libc::chroot(path.as_ptr()) } != 0 || std::env::set_current_dir("/").is_err() {
        return Err(NO_CHROOT);
    }
    Ok(())
}

fn judged_on_two_mounts(root: &Path) -> i32 {
    if let Err(refused) = entered(root) {
        return refused;
    }
    let (state, view) = (Path::new("/state"), Path::new("/view"));
    let held = |path: &Path| HeldDirectory::open(path).unwrap();
    let (first, second) = (mount_of(state), mount_of(view));
    assert_ne!(first, second, "premise: the bind is a mount of its own");
    let aliased = held(view).alias_of(&held(state)).unwrap();
    assert_eq!(aliased, Alias::Mounts(second, first));
    let linked = held(Path::new("/alias")).alias_of(&held(state)).unwrap();
    assert_eq!(linked, Alias::Same, "a link's spelling on one mount");

    let stood = files(state);
    let host = Host::system();
    for (state, bound, mounts) in [
        ("/state", "/view", (first, second)),
        ("/view", "/state", (second, first)),
    ] {
        let words = start(state, &format!("{bound}/mappings"));
        let refused = admitted_on(&host, &words, TRIES, &mut Vec::new()).map(drop);
        let line = format!(
            "the state directory {state:?} and the mappings' directory {bound:?} are one directory on two mounts, mount {} and mount {}: a start shares one lock between the two paths only where both reach the directory through one mount",
            mounts.0, mounts.1
        );
        assert_eq!(refused, Err(line));
        assert_eq!(
            files(Path::new("/state")),
            stood,
            "no lock, and the records stand"
        );
    }

    // A record's name, or the socket's, that is a mount of its own refuses the start ahead of each removal.
    drop(std::os::unix::net::UnixListener::bind("/state/requests").unwrap());
    let earlier = kept_files(state);
    for name in ["end", "ready", "requests"] {
        let entry = state.join(name);
        if let Err(refused) = mount_code(&entry, &entry, c"", libc::MS_BIND) {
            return refused;
        }
        let words = start("/state", "/state/mappings");
        let refused = admitted_on(&host, &words, TRIES, &mut Vec::new()).map(drop);
        let refused = refused.expect_err("an entry that is a mount of its own");
        assert!(
            refused.contains(name) && refused.contains("another mount"),
            "{name}: {refused}"
        );
        assert_eq!(kept_files(state), earlier, "{name}: nothing was removed");
        let path = CString::new(entry.as_os_str().as_bytes()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::umount2(path.as_ptr(), libc::MNT_DETACH) }, 0);
    }
    std::fs::remove_file("/state/requests").unwrap();

    let moved = std::cell::Cell::new(0);
    WALKED.set(Some(Box::new(move |walked: &Path| {
        moved.set(moved.get() + u32::from(walked == Path::new("/state")));
        if moved.get() == 2 {
            let over = mount_code(Path::new("/state"), Path::new("/state"), c"", libc::MS_BIND);
            over.expect("a bind of the directory on its own path");
        }
    })));
    let refused = admitted_on(
        &host,
        &start("/state", "/state/mappings"),
        TRIES,
        &mut Vec::new(),
    )
    .map(drop);
    WALKED.set(None);
    let found = std::fs::metadata("/state").unwrap();
    let line = format!(
        "the mappings' directory: \"/state\" came to lead to another directory between this step's walk of the path and its lock: the walk judged inode {} of device {:#x} on mount {first}, and the path leads to that inode on mount {}",
        found.ino(),
        found.dev(),
        mount_of(state)
    );
    assert_eq!(refused, Err(line));
    assert_ne!(mount_of(state), first, "premise: the path's mount changed");

    let words = start("/alias", "/state/mappings");
    let (_locks, given, _) =
        admitted_on(&host, &words, TRIES, &mut Vec::new()).expect("two spellings, one mount");
    assert_eq!(given, mappings(false), "the control shares one lock");
    0
}

#[test]
fn a_start_takes_one_inode_on_two_mounts_for_two_directories() {
    run_body(ID, DEADLINE, || {
        let root = private_scratch("two-mounts");
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700);
        for directory in ["proc", "state", "view"] {
            private.create(root.join(directory)).unwrap();
        }
        symlink("state", root.join("alias")).unwrap();
        mappings(false).write(&root.join("state/mappings")).unwrap();
        for name in ["end", "ready"] {
            let record = format!("format=1\nword=serve\nrun=earlier-{name}\n");
            std::fs::write(root.join("state").join(name), record).unwrap();
        }
        let until = Instant::now() + DEADLINE / 2;
        let outcome = in_a_copy_by(until, || judged_on_two_mounts(&root));
        let _ = std::fs::remove_dir_all(&root);
        match outcome {
            0 => {}
            NO_USER_NAMESPACE | NO_ID_MAP | NO_MOUNT | NO_CHROOT => not_run(
                "this host refuses a user namespace, a mount namespace, a bind mount or a chroot in them",
            ),
            code => panic!("the copy on two mounts ended with {code}"),
        }
    });
}
