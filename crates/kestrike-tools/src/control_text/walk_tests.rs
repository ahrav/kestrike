//! Package discovery distinguishes directory enumeration order from returned scope order.

use std::fs::{self, File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;

use crate::paths::tests::Scratch;

use super::module_scopes;

#[test]
fn selectors_distinguish_invalid_names_from_absent_packages() {
    let scratch = Scratch::new("selectors");
    let top = &scratch.0;
    let crates = top.join("crates");
    let lookup = |name: &str| module_scopes(top, "test", name.as_ref());
    assert!(lookup("*").unwrap().is_empty());
    let nested = crates.join("parent/child/src");
    fs::create_dir_all(&nested).unwrap();
    File::create_new(nested.join("main.rs")).unwrap();
    for name in ["", ".", "..", "/", "parent/child", "parent/"] {
        let error = lookup(name).unwrap_err();
        assert_eq!(error.path(), crates);
        assert_eq!(error.error().kind(), ErrorKind::InvalidInput);
    }
    for name in ["parent", "missing", "none\0"] {
        assert!(lookup(name).unwrap().is_empty());
    }
    let src = crates.join("parent/src");
    fs::create_dir(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    assert_eq!(lookup("parent").unwrap().len(), 1);
    let missing = top.join("absent-top");
    assert!(
        module_scopes(&missing, "test", "parent/child".as_ref())
            .unwrap()
            .is_empty()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn discovery_classifies_before_sorting_and_stops_at_a_denied_package() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::walk::select_packages;

    let scratch = Scratch::new("discovery-order");
    let crates = scratch.0.join("crates");
    fs::create_dir(&crates).unwrap();
    let ordered = [
        OsStr::new("😀"),
        OsStr::new("b"),
        OsStr::from_bytes(b"\xff"),
        OsStr::new("a"),
    ];
    for name in ordered {
        let package = scratch.0.join(name).join("pkg");
        fs::create_dir_all(package.join("src")).unwrap();
        symlink(package, crates.join(name)).unwrap();
    }
    let select = || select_packages(&crates, ordered.map(|name| (name.to_owned(), None))).unwrap();
    let full = [ordered[3], ordered[1], ordered[2], ordered[0]].map(|name| crates.join(name));
    assert_eq!(select(), full);
    let parent = scratch.0.join("b");
    let denied = |path: &Path| match fs::metadata(path) {
        Ok(_) => false,
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            true
        }
    };
    for (restricted, probe, expected) in [
        (
            parent.clone(),
            crates.join("b"),
            vec![crates.join(ordered[0])],
        ),
        (
            parent.join("pkg"),
            crates.join("b/src"),
            vec![full[0].clone(), full[2].clone(), full[3].clone()],
        ),
    ] {
        fs::set_permissions(&restricted, Permissions::from_mode(0o000)).unwrap();
        let inaccessible = denied(&probe);
        let found = select();
        fs::set_permissions(&restricted, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            found,
            if inaccessible {
                expected
            } else {
                full.to_vec()
            }
        );
        assert_eq!(select(), full);
    }
}

#[test]
fn a_denied_package_listing_contributes_no_scopes() {
    let scratch = Scratch::new("denied-listing");
    let top = &scratch.0;
    let crates = top.join("crates");
    let src = crates.join("ok/src");
    fs::create_dir_all(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    let all = || module_scopes(top, "test", "*".as_ref()).unwrap();
    let full = all();
    assert_eq!(full.len(), 1);
    fs::set_permissions(&crates, Permissions::from_mode(0o000)).unwrap();
    let probe = fs::read_dir(&crates);
    let seen = all();
    fs::set_permissions(&crates, Permissions::from_mode(0o700)).unwrap();
    match probe {
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert!(seen.is_empty());
        }
        Ok(_) => assert_eq!(seen, full),
    }
    assert_eq!(all(), full);
}

#[test]
fn a_listed_regular_entry_needs_no_path_status_to_skip_it() {
    let scratch = Scratch::new("entry-kind");
    let top = scratch.0.join("checkout");
    let crates = top.join("crates");
    let valid = crates.join("ok/src");
    fs::create_dir_all(&valid).unwrap();
    File::create_new(valid.join("lib.rs")).unwrap();
    let long = "z".repeat(240);
    File::create_new(crates.join(&long)).unwrap();
    let padding = (libc::PATH_MAX as usize - top.as_os_str().len() - 100) / 2;
    let top = scratch.0.join(format!("{}checkout", "./".repeat(padding)));
    let long = top.join("crates").join(long);
    assert_eq!(
        fs::metadata(long).unwrap_err().raw_os_error(),
        Some(libc::ENAMETOOLONG)
    );
    let scopes = module_scopes(&top, "test", "*".as_ref()).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].crate_name, "ok");
}
