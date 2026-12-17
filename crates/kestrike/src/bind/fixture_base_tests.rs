//! These tests cover which scratch bases [`checked`] accepts and when
//! [`select`] uses the home fallback.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::euid;
use crate::bind::prepare_state_dir;
use crate::scratch::{HOME_BASE, OVERFLOW_UID, checked, distinct_owner, own_dir, select};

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
