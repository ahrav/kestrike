//! These tests cover which scratch bases [`checked`] accepts and when
//! [`select`] uses the home fallback.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::bind::prepare_state_dir;
use crate::scratch::{HOME_BASE, checked, own_dir, select};

/// `Own` attempts recursive cleanup on drop and ignores cleanup errors.
struct Own(PathBuf);

impl Drop for Own {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn euid() -> u32 {
    super::euid()
}

fn dir_at(parent: &Path, name: &str, mode: u32) -> PathBuf {
    let dir = parent.join(name);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    dir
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
