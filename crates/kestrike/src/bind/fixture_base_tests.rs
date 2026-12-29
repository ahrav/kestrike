//! These tests cover which scratch bases [`checked`] accepts and when
//! [`select`] uses the home fallback.

use std::cell::Cell;
use std::fs;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{euid, make_fifo, not_run};
use crate::bind::local_fs::{Magic, type_of};
use crate::bind::{Place, prepare_state_dir};
use crate::scratch::{
    HOME_BASE, OVERFLOW_UID, checked, checked_on, distinct_owner, mount_id, mount_of,
    overflow_text, own_dir, select, select_on,
};

/// `Own` attempts recursive cleanup on drop and ignores cleanup errors.
struct Own(PathBuf);

impl Drop for Own {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn dir_at(parent: &Path, name: &str, mode: u32) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    dir
}

fn read_overflow() -> Option<String> {
    fs::read_to_string(OVERFLOW_UID).ok()
}

fn listed(dir: &Path) -> Vec<std::ffi::OsString> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect()
}

/// A mode-`0o777` base permits writes by other accounts: [`checked`] refuses
/// it and [`select`] returns the home fallback that its own walk makes and
/// judges. Selection leaves the refused base empty.
#[test]
fn a_scratch_base_another_account_can_write_falls_back_before_anything_is_made_in_it() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("premise: HOME is set"));
    let private = home.join(HOME_BASE);
    distinct_owner(euid(), fs::read_to_string(OVERFLOW_UID).ok().as_deref())
        .expect("premise: the overflow user ID aliases neither root nor the effective user");
    prepare_state_dir(&private, euid()).expect("premise: the home fallback is private");
    let own = Own(own_dir(
        &checked(&private, euid()).unwrap(),
        "scratch-base",
        0o700,
    ));
    let own = &own.0;

    assert_eq!(
        checked(own, euid()),
        Ok(own.clone()),
        "a private base passes"
    );
    assert_eq!(
        select(own, None, euid()),
        Ok(own.clone()),
        "a private base is taken without a fallback"
    );
    let target = dir_at(own, "target", 0o700);
    symlink(&target, own.join("link")).unwrap();
    assert_eq!(
        checked(&own.join("link"), euid()),
        Ok(target.clone()),
        "a link to a private base gives the canonical form"
    );

    let sticky_root = ["/tmp", "/var/tmp", "/dev/shm"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| {
            fs::symlink_metadata(path).is_ok_and(|meta| {
                meta.is_dir() && meta.uid() == 0 && meta.mode() & 0o1777 == 0o1777
            }) && fs::canonicalize(path).is_ok_and(|canonical| &canonical == path)
        })
        .expect("premise: the host has a sticky directory root owns that every account can write");
    assert_eq!(
        checked(&sticky_root, euid()),
        Ok(sticky_root.clone()),
        "a sticky directory root owns passes"
    );

    let open = dir_at(own, "open", 0o777);
    let fallback = dir_at(own, "home", 0o700);
    let made = fallback.join(HOME_BASE);
    assert_eq!(
        checked(&open, euid()),
        Err(open.clone()),
        "an open base is refused"
    );
    let inner = dir_at(&open, "inner", 0o700);
    assert_eq!(
        checked(&inner, euid()),
        Err(open.clone()),
        "a private base under an open one is refused at the open one"
    );
    let below = dir_at(own, "home-below", 0o700);
    assert_eq!(
        select(&inner, Some(&below), euid()),
        Ok(below.join(HOME_BASE)),
        "a private base under an open one gives the checked home fallback"
    );
    assert!(
        listed(&inner).is_empty() && listed(&open) == ["inner"],
        "nothing was made in the private base or beside it"
    );
    fs::remove_dir(&inner).unwrap();
    let deeper = dir_at(&open, "deeper", 0o777);
    assert_eq!(
        checked(&deeper, euid()),
        Err(open.clone()),
        "of two open entries the topmost is refused first"
    );
    fs::remove_dir(&deeper).unwrap();
    assert_eq!(
        select(&open, Some(&fallback), euid()),
        Ok(made.clone()),
        "an open base gives the checked home fallback"
    );
    let meta = fs::symlink_metadata(&made).unwrap();
    assert_eq!(
        (meta.uid(), meta.mode() & 0o7777),
        (euid(), 0o700),
        "the walk made the fallback private"
    );
    assert!(
        listed(&open).is_empty(),
        "nothing was made in the open base"
    );

    let sticky_own = dir_at(own, "sticky-own", 0o1777);
    if euid() == 0 {
        assert_eq!(checked(&sticky_own, euid()), Ok(sticky_own.clone()));
    } else {
        assert_eq!(
            checked(&sticky_own, euid()),
            Err(sticky_own.clone()),
            "a sticky directory another account can write passes only where root owns it"
        );
    }

    let open_home = dir_at(own, "open-home", 0o777);
    for home in [Some(open_home.as_path()), None, Some(Path::new("relative"))] {
        let refusal = select(&open, home, euid())
            .expect_err("an open base with no private fallback is refused");
        assert!(
            !refusal.contains('\n') && refusal.contains(&*open.to_string_lossy()),
            "one line names the refused base: {refusal}"
        );
    }
    assert!(
        listed(&open_home).is_empty() && listed(&open).is_empty(),
        "a refusal makes nothing in either base"
    );
}

#[test]
fn a_scratch_owner_that_the_overflow_id_aliases_is_refused_before_any_base_is_read() {
    for (owner, overflow, accepted) in [
        (1001, Some("65534\n"), true),
        (65534, Some("65534\n"), false),
        (1001, Some("0\n"), false),
        (0, Some("0\n"), false),
        (1001, None, false),
        (1001, Some("65534"), false),
        (1001, Some(" 65534\n"), false),
        (1001, Some("\n"), false),
        (1001, Some("65534\n\n"), false),
        (1001, Some("4294967296\n"), false),
    ] {
        assert_eq!(
            distinct_owner(owner, overflow).is_ok(),
            accepted,
            "owner {owner}, overflow {overflow:?}"
        );
    }
    let overflow: u32 = fs::read_to_string(OVERFLOW_UID)
        .expect("premise: the kernel's overflow user ID reads")
        .trim_end()
        .parse()
        .expect("premise: the overflow user ID is a number");
    assert_eq!(
        checked(Path::new("/"), euid()),
        Ok(PathBuf::from("/")),
        "premise: / passes for the effective user"
    );
    assert_eq!(
        checked(Path::new("/"), overflow),
        Err(PathBuf::from(OVERFLOW_UID)),
        "an owner that the overflow ID aliases is refused"
    );
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .expect("premise: HOME is set");
    let private = home.join(HOME_BASE);
    distinct_owner(euid(), fs::read_to_string(OVERFLOW_UID).ok().as_deref())
        .expect("premise: the overflow user ID aliases neither root nor the effective user");
    prepare_state_dir(&private, euid()).expect("premise: the home fallback is private");
    let own = Own(own_dir(
        &checked(&private, euid()).unwrap(),
        "scratch-overflow",
        0o700,
    ));
    let stand_in = dir_at(&own.0, "home", 0o700);
    let refusal = select(&own.0, Some(&stand_in), overflow)
        .expect_err("an owner that the overflow ID aliases is refused");
    assert!(refusal.contains(OVERFLOW_UID), "{refusal}");
    assert!(listed(&stand_in).is_empty(), "the refusal prepared nothing");
}

#[test]
fn the_overflow_reading_is_the_text_of_a_regular_file_of_at_most_eleven_bytes() {
    use std::io::Write;
    let base = crate::scratch::temp_base(euid());
    let own = Own(own_dir(&base, "scratch-overflow", 0o700));
    let file = |name: &str, text: &str| {
        let path = own.0.join(name);
        fs::write(&path, text).unwrap();
        path
    };
    let longest = file("longest", "4294967295\n");
    assert_eq!(
        overflow_text(&longest).as_deref(),
        Some("4294967295\n"),
        "the eleven bytes of the largest user ID"
    );
    let padded = file("padded", "04294967295\n");
    assert_eq!(overflow_text(&padded), None, "twelve bytes");
    assert_eq!(overflow_text(&own.0), None, "a directory");
    assert_eq!(overflow_text(&own.0.join("absent")), None, "no entry");
    let fifo = own.0.join("fifo");
    make_fifo(&fifo);
    let nonblocking =
        |options: &mut fs::OpenOptions| options.custom_flags(libc::O_NONBLOCK).open(&fifo).unwrap();
    let reader = nonblocking(fs::OpenOptions::new().read(true));
    let mut writer = nonblocking(fs::OpenOptions::new().write(true));
    writer.write_all(b"65534\n").unwrap();
    drop(writer);
    assert_eq!(
        overflow_text(&fifo),
        None,
        "a FIFO whose queued bytes are a valid text that ends at end of file"
    );
    drop(reader);
}

/// [`select_on`] judges the owner by the one overflow reading it is given. An owner equal to the kernel's own
/// overflow user ID passes [`select_on`]'s owner check when the reading names another ID.
/// With no home given, the walk rejects the mode-`0o777` base.
/// When the reading aliases the owner, [`select_on`] rejects the selection at the owner check, before the type
/// reader runs. Both calls preserve the existing directory tree.
#[test]
fn the_selection_judges_the_owner_by_one_overflow_reading_and_reads_no_type_behind_an_owner_refusal()
 {
    let kernel: u32 = read_overflow()
        .expect("premise: the kernel's overflow user ID reads")
        .trim_end()
        .parse()
        .expect("premise: the overflow user ID is a number");
    let own = Own(own_dir(&private_home_base(), "scratch-one-read", 0o700));
    let open = dir_at(&own.0, "open", 0o777);
    let stand_in = dir_at(&own.0, "home", 0o700);
    let other = kernel.wrapping_add(1).max(1);
    let walked = select_on(
        &open,
        None,
        kernel,
        Some(&format!("{other}\n")),
        &type_of,
        &mount_of,
    )
    .expect_err("a base that others can write refuses every owner");
    assert!(
        walked.starts_with("scratch base ") && !walked.contains(OVERFLOW_UID),
        "the temporary base's walk refuses at one of its levels: {walked}"
    );
    let never = |_: BorrowedFd<'_>| -> std::io::Result<Magic> {
        panic!("the type reader ran behind an owner refusal")
    };
    let aliased = select_on(
        &open,
        Some(&stand_in),
        euid(),
        Some(&format!("{}\n", euid())),
        &never,
        &mount_of,
    )
    .expect_err("an owner that the reading aliases is refused");
    assert!(
        aliased.starts_with("scratch owner ") && aliased.contains(OVERFLOW_UID),
        "the owner refusal itself: {aliased}"
    );
    assert!(
        listed(&stand_in).is_empty() && listed(&open).is_empty(),
        "neither selection makes anything"
    );
}

/// The fallback rejects sticky directories with group or other write permission.
#[test]
fn the_fallback_walk_refuses_a_sticky_level_others_can_write() {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let own = Own(own_dir(&private_home_base(), "scratch-private-walk", 0o700));
    let open = dir_at(&own.0, "open", 0o777);
    let below_sticky = Own(own_dir(sticky, "scratch-sticky-home", 0o700));
    let refusal = select_on(
        &open,
        Some(&below_sticky.0),
        euid(),
        read_overflow().as_deref(),
        &type_of,
        &mount_of,
    )
    .expect_err("a fallback below a sticky directory that others can write is refused");
    assert!(
        refusal.ends_with(&format!(" refused at {}", sticky.display())),
        "the refusal names the sticky directory: {refusal}"
    );
    assert!(
        listed(&below_sticky.0).is_empty(),
        "nothing is made below the sticky directory"
    );
}

#[test]
fn the_fallback_walk_refuses_a_link_whose_own_descriptor_reads_a_served_type_and_leaves_its_target_empty()
 {
    let own = Own(own_dir(&private_home_base(), "scratch-private-link", 0o700));
    let open = dir_at(&own.0, "open", 0o777);
    let target = dir_at(&own.0, "target", 0o700);
    let link = own.0.join("link");
    symlink(&target, &link).unwrap();
    let refusal = select_on(
        &open,
        Some(&link),
        euid(),
        read_overflow().as_deref(),
        &reports_at(&link, libc::FUSE_SUPER_MAGIC),
        &mount_of,
    )
    .expect_err("a link whose own descriptor reads as FUSE is refused");
    assert!(
        refusal.ends_with(&format!(" refused at {}", link.display())),
        "the refusal names the link: {refusal}"
    );
    assert!(
        listed(&target).is_empty() && listed(&open).is_empty(),
        "nothing is made in the link's target or the refused base"
    );
    assert_eq!(
        select_on(
            &open,
            Some(&link),
            euid(),
            read_overflow().as_deref(),
            &type_of,
            &mount_of
        ),
        Ok(target.join(HOME_BASE)),
        "the control: a private link of the effective user's leads the walk to its target"
    );
}

pub(in crate::bind) fn private_home_base() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").expect("premise: HOME is set"));
    let private = home.join(HOME_BASE);
    prepare_state_dir(&private, euid()).expect("premise: the home fallback is private");
    checked(&private, euid()).expect("premise: the home fallback passes the base rule")
}

const NO_SHARED_STICKY: &str =
    "this host has no sticky, world-writable directory that root owns and checked accepts";

/// The first of the host's usual sticky directories that root owns, that every account can write and that
/// [`checked`] accepts for the effective user.
fn shared_sticky() -> Option<&'static Path> {
    ["/tmp", "/var/tmp", "/dev/shm"]
        .into_iter()
        .map(Path::new)
        .find(|dir| {
            fs::symlink_metadata(dir).is_ok_and(|meta| {
                meta.is_dir() && meta.uid() == 0 && meta.mode() & 0o1002 == 0o1002
            }) && checked(dir, euid()).as_deref() == Ok(*dir)
        })
}

fn identity(file: BorrowedFd<'_>) -> (u64, u64) {
    let meta = fs::File::from(file.try_clone_to_owned().unwrap())
        .metadata()
        .unwrap();
    (meta.dev(), meta.ino())
}

fn identity_of(path: &Path) -> (u64, u64) {
    let meta = fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

fn reports_at(at: &Path, kind: Magic) -> impl Fn(BorrowedFd<'_>) -> std::io::Result<Magic> {
    let at = identity_of(at);
    move |file| {
        if identity(file) == at {
            Ok(kind)
        } else {
            type_of(file)
        }
    }
}

fn unchanged(path: &Path) -> (u32, u32, i64, i64, u64) {
    let meta = fs::symlink_metadata(path).unwrap();
    (
        meta.uid(),
        meta.mode(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ino(),
    )
}

/// A FUSE or network server answers each entry's owner and mode itself.
/// When one level on the path has a refused file system type,
/// [`checked_on`] returns that level's path in `Err`.
#[test]
fn a_scratch_base_on_a_served_file_system_type_is_refused_with_its_metadata_unchanged() {
    let private = private_home_base();
    let own = Own(own_dir(&private, "scratch-served", 0o700));
    let own = &own.0;
    let base = dir_at(own, "base", 0o700);
    let beside = dir_at(&base, "beside", 0o700);
    assert_eq!(
        checked_on(
            &base,
            euid(),
            &reports_at(&beside, libc::FUSE_SUPER_MAGIC),
            &mount_of
        ),
        Ok(base.clone()),
        "a FUSE type below the base leaves the base's own levels as they are"
    );
    fs::remove_dir(&beside).unwrap();
    let before = [own, &base].map(|level| unchanged(level));
    for kind in [
        libc::FUSE_SUPER_MAGIC,
        libc::NFS_SUPER_MAGIC,
        libc::SMB_SUPER_MAGIC,
        libc::CODA_SUPER_MAGIC,
        libc::AFS_SUPER_MAGIC,
        libc::AUTOFS_SUPER_MAGIC,
        libc::PROC_SUPER_MAGIC,
        0,
    ] {
        assert_eq!(
            checked_on(&base, euid(), &reports_at(&base, kind), &mount_of),
            Err(base.clone()),
            "type {kind:#x} at the base"
        );
        assert_eq!(
            checked_on(&base, euid(), &reports_at(own, kind), &mount_of),
            Err(own.clone()),
            "type {kind:#x} above the base is refused at that level"
        );
    }
    for kind in [
        libc::TMPFS_MAGIC,
        libc::EXT4_SUPER_MAGIC,
        libc::XFS_SUPER_MAGIC,
        libc::BTRFS_SUPER_MAGIC,
        libc::F2FS_SUPER_MAGIC,
        libc::BCACHEFS_SUPER_MAGIC,
        libc::OVERLAYFS_SUPER_MAGIC,
    ] {
        assert_eq!(
            checked_on(&base, euid(), &reports_at(&base, kind), &mount_of),
            Ok(base.clone()),
            "type {kind:#x} at the base passes"
        );
    }
    assert_eq!(
        [own, &base].map(|level| unchanged(level)),
        before,
        "the refusals change no level's owner, mode, modification time or inode"
    );
    assert!(
        listed(&base).is_empty(),
        "the refusals make nothing in the base"
    );
}

#[test]
fn a_failed_fstatfs_refuses_the_base_at_the_level_whose_read_failed() {
    let private = private_home_base();
    let own = Own(own_dir(&private, "scratch-unread", 0o700));
    let own = &own.0;
    let base = dir_at(own, "base", 0o700);
    let failing = |file: BorrowedFd<'_>| -> std::io::Result<Magic> {
        let _ = identity(file);
        Err(std::io::Error::from_raw_os_error(libc::EIO))
    };
    assert_eq!(
        checked_on(&base, euid(), &failing, &mount_of),
        Err(PathBuf::from("/")),
        "a reader that fails at every level refuses the base at /"
    );
    let at = identity_of(own);
    let reads = Cell::new(Vec::new());
    let fails_at_own = |file: BorrowedFd<'_>| {
        let seen = identity(file);
        let mut all = reads.take();
        all.push(seen);
        reads.set(all);
        if seen == at {
            Err(std::io::Error::from_raw_os_error(libc::EACCES))
        } else {
            type_of(file)
        }
    };
    assert_eq!(
        checked_on(&base, euid(), &fails_at_own, &mount_of),
        Err(own.clone()),
        "a read that fails at one level refuses the base at that level"
    );
    let reads = reads.take();
    assert_eq!(
        reads.last(),
        Some(&at),
        "no level below the refused one is read"
    );
    assert_eq!(
        reads.len(),
        own.components().count(),
        "each level from / down to the refused one is read once"
    );
    assert_eq!(
        checked_on(&base, euid(), &type_of, &mount_of),
        Ok(base.clone()),
        "premise: the kernel's own reading passes the base"
    );
}

#[test]
fn a_home_fallback_on_a_fuse_type_is_refused() {
    let own = Own(own_dir(&private_home_base(), "scratch-fallback", 0o700));
    let own = &own.0;
    let open = dir_at(own, "open", 0o777);
    let stand_in = dir_at(own, "home", 0o700);
    let refusal = select_on(
        &open,
        Some(&stand_in),
        euid(),
        read_overflow().as_deref(),
        &reports_at(&stand_in, libc::FUSE_SUPER_MAGIC),
        &mount_of,
    )
    .expect_err("a fallback on a FUSE type is refused before anything is made in it");
    assert!(
        !refusal.contains('\n') && refusal.contains(&*stand_in.to_string_lossy()),
        "one line names the refused level: {refusal}"
    );
    assert!(
        listed(&stand_in).is_empty() && listed(&open).is_empty(),
        "the refusal makes nothing in either base"
    );
    let made = stand_in.join(HOME_BASE);
    let fuse_once_made = |file: BorrowedFd<'_>| {
        if made.exists() && identity(file) == identity_of(&made) {
            Ok(libc::FUSE_SUPER_MAGIC)
        } else {
            type_of(file)
        }
    };
    let refusal = select_on(
        &open,
        Some(&stand_in),
        euid(),
        read_overflow().as_deref(),
        &fuse_once_made,
        &mount_of,
    )
    .expect_err("a FUSE type at the prepared fallback is refused");
    assert!(
        !refusal.contains('\n') && refusal.ends_with(&*made.to_string_lossy()),
        "one line names the prepared fallback: {refusal}"
    );
    assert!(
        listed(&open).is_empty(),
        "nothing is made in the refused base"
    );
}

/// Path resolution must traverse `missing` before `..` can leave it. The
/// walk refuses the fallback at `start/missing`.
#[test]
fn a_fallback_with_a_missing_level_before_a_parent_step_is_refused_before_anything_is_made() {
    let own = Own(own_dir(&private_home_base(), "scratch-detour", 0o700));
    let own = &own.0;
    let open = dir_at(own, "open", 0o777);
    let start = dir_at(own, "start", 0o700);
    let served = dir_at(own, "served", 0o700);
    let home = start.join("missing/../../served");
    let refusal = select_on(
        &open,
        Some(&home),
        euid(),
        read_overflow().as_deref(),
        &reports_at(&served, libc::FUSE_SUPER_MAGIC),
        &mount_of,
    )
    .expect_err("a fallback through a missing level and `..` is refused");
    let missing = start.join("missing");
    assert!(
        !refusal.contains('\n') && refusal.ends_with(&format!(" refused at {}", missing.display())),
        "one line names the missing level: {refusal}"
    );
    assert!(
        listed(&start).is_empty() && listed(&served).is_empty() && listed(&open).is_empty(),
        "the refusal makes nothing at the missing level, under the served directory or in the base"
    );
}

/// The first target remains the fallback location after the link changes
/// during the walk.
#[test]
fn a_fallback_link_retargeted_during_the_walk_leaves_the_new_target_untouched() {
    let own = Own(own_dir(&private_home_base(), "scratch-retarget", 0o700));
    let own = &own.0;
    let open = dir_at(own, "open", 0o777);
    let first = dir_at(own, "first", 0o700);
    let second = dir_at(own, "second", 0o700);
    let link = own.join("home");
    symlink(&first, &link).unwrap();
    let (first_at, second_at) = (identity_of(&first), identity_of(&second));
    let retargets = |file: BorrowedFd<'_>| {
        let seen = identity(file);
        if seen == first_at && fs::read_link(&link).is_ok_and(|target| target == first) {
            fs::remove_file(&link).unwrap();
            symlink(&second, &link).unwrap();
        }
        if seen == second_at {
            Ok(libc::FUSE_SUPER_MAGIC)
        } else {
            type_of(file)
        }
    };
    assert_eq!(
        select_on(
            &open,
            Some(&link),
            euid(),
            read_overflow().as_deref(),
            &retargets,
            &mount_of
        ),
        Ok(first.join(HOME_BASE)),
        "the walk makes the fallback in the target it read"
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        second,
        "premise: the link was retargeted during the walk"
    );
    assert!(
        listed(&second).is_empty() && listed(&open).is_empty(),
        "nothing is made in the link's new target or in the base"
    );
}

/// For a non-root caller, mode `0o600` on `shut` prevents lookup of
/// `shut/home`, so the refusal names `shut/home`.
#[test]
fn a_fallback_level_whose_open_fails_is_refused_at_that_level() {
    if euid() == 0 {
        return not_run("root searches a directory whatever its mode");
    }
    let own = Own(own_dir(&private_home_base(), "scratch-shut", 0o700));
    let own = &own.0;
    let open = dir_at(own, "open", 0o777);
    let shut = dir_at(own, "shut", 0o600);
    let home = shut.join("home");
    let refusal = select(&open, Some(&home), euid())
        .expect_err("a fallback below an unsearchable level is refused");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        !refusal.contains('\n') && refusal.ends_with(&format!(" refused at {}", home.display())),
        "one line names the level whose open failed: {refusal}"
    );
    assert!(
        listed(&shut).is_empty() && listed(&open).is_empty(),
        "the refusal makes nothing below the unsearchable level or in the base"
    );
}

/// A mount reader that answers `id` for the descriptor of `at`, or fails there where `id` is `None`, and gives
/// every other descriptor the kernel's reading.
fn mount_at(at: &Path, id: Option<u64>) -> impl Fn(BorrowedFd<'_>) -> std::io::Result<u64> {
    let at = identity_of(at);
    move |file| {
        if identity(file) == at {
            id.ok_or_else(|| std::io::ErrorKind::Unsupported.into())
        } else {
            mount_of(file)
        }
    }
}

/// The mount ID the kernel reads for `dir`.
fn kernel_mount(dir: &Path) -> u64 {
    let held = fs::File::open(dir).unwrap();
    mount_of(held.as_fd()).unwrap()
}

/// A mount ID other than the one the kernel reads for `dir`.
fn another_mount(dir: &Path) -> u64 {
    kernel_mount(dir).wrapping_add(1)
}

/// The mount reader on a kernel whose `statx` reports no mount ID: it fails for every descriptor.
fn unreported(_: BorrowedFd<'_>) -> std::io::Result<u64> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// The rule of a mount crossing admits a private level on the mount of the sticky directory directly above
/// it, admits that sticky directory on a mount of its own below a private directory, as a temporary
/// directory with its own file system stands below `/`, and admits a level on a mount of its own below a
/// private level that itself stands below the sticky directory.
#[test]
fn a_sticky_directory_on_a_mount_of_its_own_and_a_level_on_that_mount_are_admitted() {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let own = Own(own_dir(sticky, "scratch-one-mount", 0o700));
    assert_eq!(
        checked_on(&own.0, euid(), &type_of, &mount_of),
        Ok(own.0.clone()),
        "the kernel's readings admit a private level on the sticky directory's mount"
    );
    let above = sticky.parent().expect("a sticky directory below `/`");
    assert_eq!(
        checked_on(
            sticky,
            euid(),
            &type_of,
            &mount_at(sticky, Some(another_mount(above)))
        ),
        Ok(sticky.to_owned()),
        "a sticky directory on another mount than the private directory above it passes"
    );
    let below = dir_at(&own.0, "below", 0o700);
    assert_eq!(
        checked_on(
            &below,
            euid(),
            &type_of,
            &mount_at(&below, Some(another_mount(&own.0)))
        ),
        Ok(below.clone()),
        "below the sticky directory too, a level on another mount than the private level above it passes"
    );
}

/// Where a mount covers an entry directly below a sticky directory that others can write, the walk's
/// descriptor names the mount's root, and nothing reads the covered entry, which another account can own.
/// The walk refuses a level whose mount ID differs from that sticky directory's, in its low bits or in its
/// top bit alone, where the level is the base and where the base stands below it.
#[test]
fn a_level_on_another_mount_than_the_sticky_directory_directly_above_it_is_refused() {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let own = Own(own_dir(sticky, "scratch-other-mount", 0o700));
    let level = &own.0;
    assert_eq!(
        checked_on(level, euid(), &type_of, &mount_of),
        Ok(level.clone()),
        "the control: the kernel's readings admit the level"
    );
    let other = another_mount(sticky);
    for at in [level.as_path(), sticky] {
        assert_eq!(
            checked_on(level, euid(), &type_of, &mount_at(at, Some(other))),
            Err(level.clone()),
            "another mount ID at {} than at the other end of the edge refuses the level",
            at.display()
        );
    }
    assert_eq!(
        checked_on(
            level,
            euid(),
            &type_of,
            &mount_at(level, Some(kernel_mount(sticky) ^ (1 << 63)))
        ),
        Err(level.clone()),
        "an ID that differs from the sticky directory's in its top bit alone refuses the level"
    );
    let below = dir_at(level, "below", 0o700);
    assert_eq!(
        checked_on(&below, euid(), &type_of, &mount_of),
        Ok(below.clone()),
        "the control: the kernel's readings admit a base below the level"
    );
    assert_eq!(
        checked_on(&below, euid(), &type_of, &mount_at(level, Some(other))),
        Err(level.clone()),
        "another mount ID at the level refuses a base below it, at the level that crosses"
    );
}

/// Directly below a sticky directory that others can write, two mount IDs that the walk read are its one
/// ground for ruling a crossing out, so an ID that fails to read, the level's or that directory's, refuses
/// the level.
#[test]
fn a_level_directly_below_a_sticky_directory_is_refused_where_either_mount_id_is_unread() {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let own = Own(own_dir(sticky, "scratch-unread-mount", 0o700));
    let level = &own.0;
    assert_eq!(
        checked_on(level, euid(), &type_of, &mount_of),
        Ok(level.clone()),
        "the control: the kernel's readings admit the level"
    );
    for unread in [level.as_path(), sticky] {
        assert_eq!(
            checked_on(level, euid(), &type_of, &mount_at(unread, None)),
            Err(level.clone()),
            "an unread mount ID at {} refuses the level",
            unread.display()
        );
    }
    assert_eq!(
        checked_on(level, euid(), &type_of, &unreported),
        Err(level.clone()),
        "two unread mount IDs are no equal pair: a kernel whose `statx` reports none refuses the level"
    );
}

/// The walk reads both mount IDs of an edge from the descriptors it holds, the ones the type reader judged.
/// While the walk holds the two, a second open of either directory stands on another descriptor number, so
/// a walk that looked a name up again for its mount ID would hand the mount reader a descriptor that this
/// case tells from the held one.
#[test]
fn the_walk_reads_the_mount_ids_of_the_two_descriptors_it_holds() {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let own = Own(own_dir(sticky, "scratch-held-mount", 0o700));
    let (judged, read) = (Cell::new(Vec::new()), Cell::new(Vec::new()));
    let noted = |seen: &Cell<Vec<((u64, u64), i32)>>, file: BorrowedFd<'_>| {
        let mut all = seen.take();
        all.push((identity(file), file.as_raw_fd()));
        seen.set(all);
    };
    let read_type = |file: BorrowedFd<'_>| {
        noted(&judged, file);
        type_of(file)
    };
    let read_mount = |file: BorrowedFd<'_>| {
        noted(&read, file);
        mount_of(file)
    };
    assert_eq!(
        checked_on(&own.0, euid(), &read_type, &read_mount),
        Ok(own.0.clone()),
        "premise: the kernel's readings admit a private level on the sticky directory's mount"
    );
    let judged = judged.take();
    let mut held = judged[judged.len() - 2..].to_vec();
    let mut read = read.take();
    held.sort_unstable();
    read.sort_unstable();
    assert_eq!(
        read, held,
        "the mount reader is handed the sticky directory's descriptor and the level's as the type reader \
         judged them, each by its inode and its descriptor number"
    );
}

/// Where the walk refuses a temporary directory for its mount, the selection returns the fallback under an
/// absolute home that the fallback's walk admits, and makes nothing in the refused directory.
#[test]
fn the_selection_takes_the_home_fallback_for_a_temporary_directory_on_another_mount_than_its_sticky_parent()
 {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let temp = Own(own_dir(sticky, "scratch-mount-temp", 0o700));
    let temp = &temp.0;
    let home = Own(own_dir(&private_home_base(), "scratch-mount-home", 0o700));
    let home = &home.0;
    let overflow = read_overflow();
    assert_eq!(
        select_on(
            temp,
            Some(home),
            euid(),
            overflow.as_deref(),
            &type_of,
            &mount_of
        ),
        Ok(temp.clone()),
        "the control: the kernel's readings select the temporary directory"
    );
    assert!(listed(home).is_empty(), "the control makes no fallback");
    for id in [Some(another_mount(sticky)), None] {
        assert_eq!(
            select_on(
                temp,
                Some(home),
                euid(),
                overflow.as_deref(),
                &type_of,
                &mount_at(temp, id)
            ),
            Ok(home.join(HOME_BASE)),
            "mount reading {id:?} at the temporary directory gives the home fallback"
        );
    }
    assert!(
        listed(temp).is_empty(),
        "the selection makes nothing in the refused directory"
    );
}

/// Only root and the owner make or rename an entry of a private directory, so no other account can make or
/// rename the name a mount covers there, whoever owns the covered entry. The walk judges no mount ID on such
/// an edge: another ID passes, and so does a kernel whose `statx` reports none.
#[test]
fn a_level_below_a_private_directory_is_admitted_whatever_its_mount_id_reads() {
    let own = Own(own_dir(
        &private_home_base(),
        "scratch-private-mount",
        0o700,
    ));
    let own = &own.0;
    let base = dir_at(own, "base", 0o700);
    for id in [Some(another_mount(own)), None] {
        assert_eq!(
            checked_on(&base, euid(), &type_of, &mount_at(&base, id)),
            Ok(base.clone()),
            "mount reading {id:?} at a level below a private directory"
        );
    }
    assert_eq!(
        checked_on(&base, euid(), &type_of, &unreported),
        Ok(base.clone()),
        "a base of private levels alone passes where no mount ID reads"
    );
}

/// [`mount_of`] and [`Place::of`] each ask `statx` for the mount ID of a held descriptor. The two agree on
/// directories of more than one mount, each held as the walk holds a level.
#[test]
fn the_mount_reader_reads_the_mount_id_that_a_held_directory_s_place_holds() {
    let read = ["/", "/proc"].map(|dir| {
        let held = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(dir)
            .unwrap();
        let id = mount_of(held.as_fd()).unwrap();
        assert_eq!(id, Place::of(&held).unwrap().mount, "{dir}");
        id
    });
    assert_ne!(
        read[0], read[1],
        "premise: `/` and `/proc` stand on two mounts"
    );
}

/// A kernel whose `statx` reports no mount ID leaves the field zero, and two such answers would read as one
/// mount. [`mount_id`] takes the field only from an answer whose mask reports it.
#[test]
fn a_statx_answer_whose_mask_reports_no_mount_id_is_unread() {
    let answer = |mask: u32| {
        // SAFETY: `statx` is a record of plain integers, for which zero is a valid value.
        let mut found: libc::statx = unsafe { std::mem::zeroed() };
        (found.stx_mask, found.stx_mnt_id) = (mask, 7);
        mount_id(&found).map_err(|error| error.kind())
    };
    let refused = Err(std::io::ErrorKind::Unsupported);
    assert_eq!(
        [0, libc::STATX_BASIC_STATS, libc::STATX_MNT_ID].map(answer),
        [refused, refused, Ok(7)],
        "the mount ID read from an answer whose mask holds (nothing, the basic fields, which hold no \
         mount ID, the mount ID)"
    );
}

/// Answers each later `statx` system call of this thread that asks for the mount ID alone, as [`mount_of`]
/// asks, with `errno`, where 0 makes the call return 0 and leaves its record unwritten. Every other call
/// reaches the kernel, the standard library's `statx` for a level's metadata among them, which asks for
/// other fields.
fn refuse_mount_reads(errno: libc::c_int) {
    let statement = |code: u32, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf,
        k,
    };
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let unless = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    // The system call's number is the first word of `seccomp_data`. `statx` takes its mask as the fourth
    // argument, the 64-bit field at byte 40, and a load reads the 32 bits at its offset in native order.
    let mask = if cfg!(target_endian = "big") { 44 } else { 40 };
    let statx = u32::try_from(libc::SYS_statx).expect("a system call number");
    let refused = crate::bind::tool_tests::errno_action(errno);
    crate::seccomp::install(
        &[
            statement(load, 0, 0),
            statement(unless, 3, statx),
            statement(load, 0, mask),
            statement(unless, 1, libc::STATX_MNT_ID),
            statement(libc::BPF_RET, 0, refused),
            statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        ],
        0,
    );
}

/// [`checked`] and [`select`] hand the walk the kernel's own mount reader, so where `statx` gives that
/// reader no mount ID they refuse a level directly below the sticky directory, the selection returns the
/// home fallback, and a base of private levels passes. A filter answers the reader's `statx` in three rows.
/// `ENOSYS`, the answer of a kernel that has no `statx`, and `EPERM`, the answer of a sandbox's filter,
/// reach the reader as a failed call: the GNU C library's fallback for `ENOSYS` refuses the reader's flag
/// `AT_STATX_DONT_SYNC`. Errno 0 makes the call return 0 with nothing written, so the reader holds its
/// zeroed record: a call that succeeds with no mount ID in its mask, as a kernel whose `statx` reports no
/// mount ID answers. A fresh child isolates the filters from the test runner.
#[test]
fn checked_and_select_refuse_a_level_directly_below_a_sticky_directory_where_statx_reads_no_mount_id()
 {
    let Some(sticky) = shared_sticky() else {
        return not_run(NO_SHARED_STICKY);
    };
    let id = "bind::fixture::base_tests::checked_and_select_refuse_a_level_directly_below_a_sticky_directory_where_statx_reads_no_mount_id";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        let temp = Own(own_dir(sticky, "scratch-no-mount-id", 0o700));
        let temp = &temp.0;
        let home = Own(own_dir(
            &private_home_base(),
            "scratch-no-mount-home",
            0o700,
        ));
        let home = &home.0;
        assert_eq!(
            (checked(temp, euid()), select(temp, Some(home), euid())),
            (Ok(temp.clone()), Ok(temp.clone())),
            "the control: with the kernel's own answers the level passes and is selected"
        );
        for (errno, call) in [
            (libc::ENOSYS, "fails"),
            (libc::EPERM, "fails"),
            (0, "succeeds with no mount ID in its mask"),
        ] {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    refuse_mount_reads(errno);
                    assert_eq!(
                        (
                            checked(temp, euid()),
                            select(temp, Some(home), euid()),
                            checked(home, euid())
                        ),
                        (Err(temp.clone()), Ok(home.join(HOME_BASE)), Ok(home.clone())),
                        "errno {errno} for the mount reader's `statx`, whose call {call}: (the level is \
                         refused, the selection returns the home fallback, a base of private levels passes)"
                    );
                });
            });
        }
    });
}

fn reports_tmpfs(_: &std::ffi::CStr, found: &mut libc::statfs) -> libc::c_int {
    found.f_type = libc::TMPFS_MAGIC;
    0
}

fn reports_success_alone(_: &std::ffi::CStr, _: &mut libc::statfs) -> libc::c_int {
    0
}

fn granted(_: &std::ffi::CStr) -> bool {
    true
}

fn refused(_: &std::ffi::CStr) -> bool {
    false
}

/// `asked` preserves the host's result for the same access check as `effective_access`. `Err`
/// holds the error number, or `None` for a return other than `0` and `-1`.
fn asked(path: &std::ffi::CStr) -> Result<(), Option<i32>> {
    use crate::bind::tool::{Word, raw};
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
    match answered {
        0 => Ok(()),
        -1 => Err(std::io::Error::last_os_error().raw_os_error()),
        _ => Err(None),
    }
}

/// `effective_access` treats `ENOSYS` and `EPERM` as access denials. When [`asked`] returns
/// `Ok(())`, `effective_access` grants access to the effective user's `0o700` directory.
fn tmpfs_probe_rows() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("premise: HOME is set"));
    let private = home.join(HOME_BASE);
    prepare_state_dir(&private, euid()).expect("premise: the home fallback is private");
    let own = Own(own_dir(
        &checked(&private, euid()).unwrap(),
        "scratch-probe",
        0o700,
    ));
    let own = &own.0;

    assert!(
        super::tmpfs_probe(own, reports_tmpfs, granted),
        "a written tmpfs type with granted access passes"
    );
    assert!(
        !super::tmpfs_probe(own, reports_success_alone, granted),
        "a statfs that returns 0 and leaves the record reports type 0"
    );
    assert!(
        !super::tmpfs_probe(own, reports_tmpfs, refused),
        "a refused or unavailable faccessat2 refuses the directory"
    );

    let name = std::ffi::CString::new(own.as_os_str().as_encoded_bytes()).unwrap();
    let host = asked(&name);
    if matches!(host, Err(Some(libc::ENOSYS | libc::EPERM))) {
        assert!(
            !super::effective_access(&name),
            "the host answers faccessat2 with {host:?}, which effective_access reads as no access"
        );
        return;
    }
    assert_eq!(
        host,
        Ok(()),
        "premise: the host's faccessat2 grants the owner's private directory"
    );
    assert!(
        super::effective_access(&name),
        "effective_access grants the directory the host's faccessat2 grants"
    );
    if euid() != 0 {
        for mode in [0o500, 0o600] {
            fs::set_permissions(own, fs::Permissions::from_mode(mode)).unwrap();
            let answer = super::effective_access(&name);
            fs::set_permissions(own, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(!answer, "faccessat2 refuses the directory at mode {mode:o}");
        }
    }
}

#[test]
fn the_tmpfs_probe_takes_a_directory_only_on_a_written_tmpfs_type_and_granted_access() {
    tmpfs_probe_rows();
}

/// A filter answers `faccessat2` with `ENOSYS` on one thread and `EPERM` on another. A fresh
/// child isolates the filters from the test runner.
#[test]
fn the_tmpfs_probe_rows_hold_where_faccessat2_answers_enosys_or_eperm() {
    let id = "bind::fixture::base_tests::the_tmpfs_probe_rows_hold_where_faccessat2_answers_enosys_or_eperm";
    crate::exact_child::run(id, Duration::from_secs(60), || {
        for errno in [libc::ENOSYS, libc::EPERM] {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    crate::bind::tool_tests::refuse(libc::SYS_faccessat2, errno);
                    assert_eq!(
                        asked(c"/"),
                        Err(Some(errno)),
                        "premise: the filter answers this thread's faccessat2"
                    );
                    tmpfs_probe_rows();
                });
            });
        }
    });
}

fn reads_tmpfs_at(at: &Path) -> impl Fn(BorrowedFd<'_>) -> std::io::Result<Magic> {
    let at = identity_of(at);
    move |file| match identity(file) == at {
        true => Ok(libc::TMPFS_MAGIC),
        false => Ok(libc::XFS_SUPER_MAGIC),
    }
}

#[test]
fn the_disk_base_gives_the_fallback_s_canonical_path_under_a_home_that_is_a_link() {
    let own = Own(own_dir(&private_home_base(), "disk-base-link", 0o700));
    let (base, real) = (dir_at(&own.0, "base", 0o700), dir_at(&own.0, "real", 0o700));
    let home = own.0.join("home");
    symlink(&real, &home).unwrap();
    let fallback = ".tmp/kestrike-disk-scratch";
    assert_eq!(
        [
            super::disk_base_on(base.clone(), Some(&home), &reads_tmpfs_at(&base)),
            super::disk_base_on(base.clone(), Some(&home), &reads_tmpfs_at(&real)),
        ],
        [Ok(real.join(fallback)), Ok(base.clone())],
        "(a base read as tmpfs under a home that is a link, then the control with the base read as XFS): the \
         first is the fallback under the link's target, where a path as `HOME` spells it holds the link's name"
    );
    assert!(
        !home.join(fallback).starts_with(&real),
        "premise: the fallback as the home spells it is another text than its canonical path"
    );
}

#[test]
fn the_disk_base_takes_a_base_and_a_fallback_only_on_a_type_read_that_succeeds() {
    let own = Own(own_dir(&private_home_base(), "disk-base-unread", 0o700));
    let (base, home) = (dir_at(&own.0, "base", 0o700), dir_at(&own.0, "home", 0o700));
    let fallback = home.join(".tmp/kestrike-disk-scratch");
    let unread_at = |at: PathBuf| {
        move |file: BorrowedFd<'_>| match fs::symlink_metadata(&at)
            .is_ok_and(|meta| (meta.dev(), meta.ino()) == identity(file))
        {
            true => Err(std::io::Error::from_raw_os_error(libc::EIO)),
            false => Ok(libc::XFS_SUPER_MAGIC),
        }
    };
    assert_eq!(
        super::disk_base_on(base.clone(), Some(&home), &unread_at(base.clone())),
        Ok(fallback.clone()),
        "a base whose type read fails gives the fallback, where a failed read counted as a disk gives the base"
    );
    let both = |file: BorrowedFd<'_>| match identity(file) == identity_of(&base) {
        true => Ok(libc::TMPFS_MAGIC),
        false => unread_at(fallback.clone())(file),
    };
    assert_eq!(
        [
            super::disk_base_on(base.clone(), Some(&home), &both),
            super::disk_base_on(base.clone(), None, &reads_tmpfs_at(&base)),
        ],
        [
            Err((base.clone(), Some(fallback.clone()))),
            Err((base.clone(), None))
        ],
        "(a base read as tmpfs beside a fallback whose type read fails, then beside no home): each gives back the \
         base and the fallback it had"
    );
}
