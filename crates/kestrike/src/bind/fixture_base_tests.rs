//! These tests cover which scratch bases [`checked`] accepts and when
//! [`select`] uses the home fallback.

use std::cell::Cell;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::euid;
use crate::bind::prepare_state_dir;
use crate::scratch::{
    HOME_BASE, MOUNT_INFO, OVERFLOW_UID, checked, checked_on, distinct_owner, own_dir, select,
    select_on, trusted_mounts,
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

fn unreached_prepare(dir: &Path, _: u32) -> std::io::Result<()> {
    panic!("select prepared {} for an owner it refuses", dir.display())
}

fn listed(dir: &Path) -> Vec<std::ffi::OsString> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect()
}

/// A mode-`0o777` base permits writes by other accounts: [`checked`] refuses
/// it and [`select`] returns the home fallback that `prepare_state_dir`
/// checks. Selection leaves the refused base empty.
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
        select(own, None, euid(), prepare_state_dir),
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
    fs::remove_dir(&inner).unwrap();
    let deeper = dir_at(&open, "deeper", 0o777);
    assert_eq!(
        checked(&deeper, euid()),
        Err(open.clone()),
        "of two open entries the topmost is refused first"
    );
    fs::remove_dir(&deeper).unwrap();
    assert_eq!(
        select(&open, Some(&fallback), euid(), prepare_state_dir),
        Ok(made.clone()),
        "an open base gives the checked home fallback"
    );
    let meta = fs::symlink_metadata(&made).unwrap();
    assert_eq!(
        (meta.uid(), meta.mode() & 0o7777),
        (euid(), 0o700),
        "prepare_state_dir made the fallback private"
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
        let refusal = select(&open, home, euid(), prepare_state_dir)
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
    let refusal = select(&own.0, Some(&stand_in), overflow, unreached_prepare)
        .expect_err("an owner that the overflow ID aliases is refused");
    assert!(refusal.contains(OVERFLOW_UID), "{refusal}");
    assert!(listed(&stand_in).is_empty(), "the refusal prepared nothing");
}

fn fuse_line(point: &Path, options: &str) -> String {
    mount_line(point, "fuse.sshfs", options)
}

fn mount_line(point: &Path, kind: &str, options: &str) -> String {
    format!(
        "36 35 0:50 / {} rw,nosuid,nodev - {kind} server:/ {options}\n",
        point.display()
    )
}

/// Models a mount table with identical contents across reads.
fn reads_as(text: impl AsRef<[u8]>) -> impl Fn() -> Option<Vec<u8>> {
    let bytes = text.as_ref().to_vec();
    move || Some(bytes.clone())
}

fn private_home_base() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").expect("premise: HOME is set"));
    let private = home.join(HOME_BASE);
    prepare_state_dir(&private, euid()).expect("premise: the home fallback is private");
    checked(&private, euid()).expect("premise: the home fallback passes the base rule")
}

/// A FUSE server reports each entry's owner and mode. [`checked_on`] refuses
/// a private base under another account's FUSE mount while each entry's
/// metadata stays unchanged.
#[test]
fn a_scratch_base_under_another_accounts_fuse_mount_is_refused_with_its_metadata_unchanged() {
    // The table rows use the fallback's canonical path, so their mount points match the canonical
    // base when `HOME` crosses a link.
    let private = private_home_base();
    let own = Own(own_dir(&private, "scratch-fuse", 0o700));
    let own = &own.0;
    assert!(
        !own.to_string_lossy().contains([' ', '\t', '\\']),
        "premise: the base needs no mountinfo escape"
    );
    let other = if euid() == 1 { 2 } else { 1 };
    let ext4 = "22 1 259:1 / / rw,relatime - ext4 /dev/root rw\n".to_owned();

    let trusted = ext4.clone() + &fuse_line(own, &format!("rw,user_id={},group_id=0", euid()));
    assert_eq!(
        checked_on(own, euid(), &reads_as(&trusted)),
        Ok(own.clone()),
        "a FUSE mount of the effective user's own passes"
    );
    for options in [
        format!("rw,user_id={other},group_id=0"),
        "rw,group_id=0".to_owned(),
        "rw,user_id=x1,group_id=0".to_owned(),
        format!("rw,user_id={},user_id={other}", euid()),
    ] {
        let foreign = ext4.clone() + &fuse_line(own, &options);
        assert_eq!(
            checked_on(own, euid(), &reads_as(&foreign)),
            Err(own.clone()),
            "a FUSE mount with {options} is refused at its mount point"
        );
    }
    // The kernel reports a server-backed FUSE mount as `fuse` or `fuseblk`, optionally followed
    // by a dot and a subtype. `fusectl` exposes the kernel's FUSE control interface.
    for (kind, served) in [
        ("fuse", true),
        ("fuseblk", true),
        ("fuse.sshfs", true),
        ("fuseblk.ntfs", true),
        ("fusectl", false),
        ("fusex", false),
        ("fuseblkx", false),
        ("xfuse", false),
        ("tmpfs", false),
    ] {
        let table = ext4.clone() + &mount_line(own, kind, &format!("rw,user_id={other}"));
        let expected = if served {
            Err(own.clone())
        } else {
            Ok(own.clone())
        };
        assert_eq!(
            checked_on(own, euid(), &reads_as(&table)),
            expected,
            "another account's mount of type {kind} at the base"
        );
    }
    let above = ext4.clone() + &fuse_line(&private, &format!("rw,user_id={other}"));
    assert_eq!(
        checked_on(own, euid(), &reads_as(&above)),
        Err(private.clone()),
        "a FUSE mount above the base is refused at its mount point"
    );
    let beside = ext4.clone() + &fuse_line(&own.join("beside"), &format!("rw,user_id={other}"));
    assert_eq!(
        checked_on(own, euid(), &reads_as(&beside)),
        Ok(own.clone()),
        "a FUSE mount below the base leaves the base's own chain as it is"
    );
    let escaped = format!(
        "{ext4}36 35 0:50 / {}/a\\040b rw - fuse.sshfs s:/ rw,user_id={other}\n",
        own.display()
    );
    dir_at(own, "a b", 0o700);
    assert_eq!(
        checked_on(&own.join("a b"), euid(), &reads_as(&escaped)),
        Err(own.join("a b")),
        "an escaped mount point decodes to the entry it names"
    );
    fs::remove_dir(own.join("a b")).unwrap();
    for broken in [
        None,
        Some("22 1 259:1 / / rw\n"),
        Some("1 2 3 4\n - fuse x rw\n"),
    ] {
        assert_eq!(
            checked_on(own, euid(), &|| broken.map(|text| text.as_bytes().to_vec())),
            Err(PathBuf::from(MOUNT_INFO)),
            "an absent or malformed mount table {broken:?} is refused"
        );
    }

    let open = dir_at(own, "open", 0o777);
    let stand_in = dir_at(own, "home", 0o700);
    let foreign = ext4 + &fuse_line(&stand_in, &format!("rw,user_id={other}"));
    let refusal = select_on(
        &open,
        Some(&stand_in),
        euid(),
        unreached_prepare,
        &reads_as(&foreign),
    )
    .expect_err("a fallback under another account's FUSE mount is refused");
    assert!(
        !refusal.contains('\n') && refusal.contains(&*stand_in.to_string_lossy()),
        "one line names the refused mount point: {refusal}"
    );
    assert!(
        listed(&stand_in).is_empty() && listed(&open).is_empty(),
        "the refusal makes nothing in either base"
    );
}

/// The kernel writes a mount point's bytes into the table and escapes only space, tab, line feed
/// and backslash, so a line can contain invalid UTF-8. [`trusted_mounts`] compares a mount point
/// with the base byte for byte.
#[test]
fn a_mount_table_with_invalid_utf8_is_judged_by_its_bytes() {
    let other = if euid() == 1 { 2 } else { 1 };
    let beside =
        b"22 1 259:1 / / rw - ext4 /dev/root rw\n30 22 0:30 / /mnt/q\xff rw - tmpfs tmpfs rw\n";
    assert_eq!(
        checked_on(Path::new("/"), euid(), &reads_as(beside)),
        Ok(PathBuf::from("/")),
        "another mount's name with invalid UTF-8 leaves the base as the walk judged it"
    );
    let point = Path::new(std::ffi::OsStr::from_bytes(b"/mnt/p\xff"));
    let served_by = |user: u32| {
        [
            beside.as_slice(),
            b"36 22 0:50 / /mnt/p\xff rw - fuse.sshfs s:/ rw,user_id=",
            user.to_string().as_bytes(),
            b"\n",
        ]
        .concat()
    };
    assert_eq!(
        trusted_mounts(&point.join("base"), euid(), Some(&served_by(euid()))),
        Ok(()),
        "the effective user's own FUSE mount at such a name passes"
    );
    assert_eq!(
        trusted_mounts(&point.join("base"), euid(), Some(&served_by(other))),
        Err(point.to_owned()),
        "another account's FUSE mount at such a name is refused at its mount point"
    );
    assert_eq!(
        trusted_mounts(
            Path::new("/mnt/p\u{fffd}/base"),
            euid(),
            Some(&served_by(other))
        ),
        Ok(()),
        "the mount point is no prefix of a base that spells the byte as a replacement character"
    );
}

fn unread_table() -> Option<Vec<u8>> {
    panic!("the mount table was read for a base that the walk refuses")
}

/// Reading the mount table after the walk lets [`checked_on`] observe a mount that resolving the
/// base triggered.
#[test]
fn the_mount_table_is_read_once_and_only_after_the_walk_accepts_the_base() {
    let own = Own(own_dir(&private_home_base(), "scratch-order", 0o700));
    let own = &own.0;
    let open = dir_at(own, "open", 0o777);
    assert_eq!(
        checked_on(&open, euid(), &unread_table),
        Err(open.clone()),
        "a base that the walk refuses is refused with the table unread"
    );
    let reads = Cell::new(0);
    let counted = || {
        reads.set(reads.get() + 1);
        Some(b"22 1 259:1 / / rw,relatime - ext4 /dev/root rw\n".to_vec())
    };
    assert_eq!(checked_on(own, euid(), &counted), Ok(own.clone()));
    assert_eq!(reads.get(), 1, "an accepted base reads the table once");
}

#[test]
fn a_fuse_mount_that_appears_while_the_fallback_is_prepared_is_refused() {
    let own = Own(own_dir(&private_home_base(), "scratch-fresh", 0o700));
    let own = &own.0;
    let other = if euid() == 1 { 2 } else { 1 };
    let ext4 = "22 1 259:1 / / rw,relatime - ext4 /dev/root rw\n";
    let open = dir_at(own, "open", 0o777);
    // The fixture models another account's FUSE mount appearing during fallback preparation.
    let stand_in = dir_at(own, "home", 0o700);
    let made = stand_in.join(HOME_BASE);
    let mounted = ext4.to_owned() + &fuse_line(&made, &format!("rw,user_id={other}"));
    let mounted_once_made = || {
        Some(if made.exists() {
            mounted.clone().into_bytes()
        } else {
            ext4.as_bytes().to_vec()
        })
    };
    let refusal = select_on(
        &open,
        Some(&stand_in),
        euid(),
        prepare_state_dir,
        &mounted_once_made,
    )
    .expect_err("a FUSE mount that appears at the prepared fallback is refused");
    assert!(
        !refusal.contains('\n') && refusal.contains(&*made.to_string_lossy()),
        "one line names the refused mount point: {refusal}"
    );
    assert!(made.is_dir(), "premise: the fallback was prepared");
    assert!(
        listed(&open).is_empty(),
        "the refusal makes nothing in the refused base"
    );
}

unsafe extern "C" fn reports_tmpfs(
    _: *const libc::c_char,
    found: *mut libc::statfs,
) -> libc::c_int {
    // SAFETY: `tmpfs_probe` passes a record writable for one `statfs`.
    unsafe { (*found).f_type = libc::TMPFS_MAGIC };
    0
}

unsafe extern "C" fn reports_success_alone(
    _: *const libc::c_char,
    _: *mut libc::statfs,
) -> libc::c_int {
    0
}

fn granted(_: &std::ffi::CStr) -> bool {
    true
}

fn refused(_: &std::ffi::CStr) -> bool {
    false
}

#[test]
fn the_tmpfs_probe_takes_a_directory_only_on_a_written_tmpfs_type_and_granted_access() {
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
    assert!(
        super::effective_access(&name),
        "faccessat2 grants the owner's private directory"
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
