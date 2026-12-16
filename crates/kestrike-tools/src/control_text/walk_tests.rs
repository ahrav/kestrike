//! Package discovery distinguishes directory enumeration order from returned scope order.

use std::fs::{self, File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::paths::tests::Scratch;

use super::module_scopes;
use super::recorded_tests::padded;
use super::walk::{Declared, Input, walk, walk_with};

fn replaced(path: &Path, text: &str) {
    let other = path.with_extension("other");
    fs::write(&other, text).unwrap();
    fs::rename(&other, path).unwrap();
}

#[test]
fn a_module_file_swapped_behind_its_open_gives_the_text_of_the_file_the_open_found() {
    let scratch = Scratch::new("module-swap");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let conventional = || Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let walked = |input: Input, step: &mut dyn FnMut(&Path)| {
        walk_with(input, &[], &mut Declared::default(), step).unwrap()
    };
    let plain = |input: Input| walk(input, &[], &mut Declared::default()).unwrap();

    fs::write(&flat, "flat").unwrap();
    let swap = &mut |path: &Path| replaced(path, "later");
    assert_eq!(walked(conventional(), swap), ["flat"]);
    assert_eq!(plain(conventional()), ["later"]);

    fs::write(&flat, "flat").unwrap();
    let gone = &mut |path: &Path| fs::remove_file(path).unwrap();
    assert_eq!(walked(conventional(), gone), ["flat"]);
    assert!(plain(conventional()).is_empty());

    fs::write(&nested, "nested").unwrap();
    assert_eq!(walked(conventional(), swap), ["nested"]);
    assert_eq!(plain(conventional()), ["later"]);

    fs::write(&flat, "flat").unwrap();
    assert_eq!(walked(Input::Override(flat.clone()), swap), ["flat"]);
    assert_eq!(plain(Input::Override(flat.clone())), ["later"]);
}

#[test]
fn a_module_file_over_the_source_limit_is_a_fault_that_names_it() {
    let scratch = Scratch::new("module-limit");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let limit: u64 = 8 << 20;
    let over = |path: &Path, input: Input| {
        let file = File::create_new(path).unwrap();
        file.set_len(limit).unwrap();
        let found = walk(input, &[], &mut Declared::default()).unwrap();
        assert_eq!(found[0].len() as u64, limit);
        file.set_len(limit + 1).unwrap();
        let conventional = Input::Conventional {
            flat: flat.clone(),
            directory: directory.clone(),
        };
        for input in [conventional, Input::Override(path.to_owned())] {
            let error = walk(input, &[], &mut Declared::default()).unwrap_err();
            assert_eq!(error.path(), path);
            assert_eq!(error.error().kind(), ErrorKind::FileTooLarge);
        }
        fs::remove_file(path).unwrap();
    };
    over(&flat, Input::Override(flat.clone()));
    over(&nested, Input::Override(nested.clone()));
}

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
fn a_literal_package_under_an_unsearchable_top_contributes_no_scopes() {
    let scratch = Scratch::new("denied-crates");
    let top = scratch.0.join("top");
    let src = top.join("crates/ok/src");
    fs::create_dir_all(&src).unwrap();
    File::create_new(src.join("lib.rs")).unwrap();
    let named = || module_scopes(&top, "test", "ok".as_ref());
    let full = named().unwrap();
    assert_eq!(full.len(), 1);
    fs::set_permissions(&top, Permissions::from_mode(0o000)).unwrap();
    let probe = fs::metadata(top.join("crates"));
    let seen = named();
    fs::set_permissions(&top, Permissions::from_mode(0o700)).unwrap();
    match probe {
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert!(seen.unwrap().is_empty());
        }
        Ok(_) => assert_eq!(seen.unwrap(), full),
    }
}

#[test]
fn a_listed_entry_is_asked_by_name_once_its_joined_path_passes_the_longest_path() {
    let scratch = Scratch::new("entry-kind");
    let long = "z".repeat(240);
    let joined = |top: &Path| top.join("crates").join(&long);
    let limit = libc::PATH_MAX as usize - 1;
    let (real, at) = padded(&scratch.0, limit - "/crates/".len() - long.len());
    let valid = real.join("crates/ok/src");
    fs::create_dir_all(&valid).unwrap();
    File::create_new(valid.join("lib.rs")).unwrap();
    File::create_new(joined(&real)).unwrap();
    assert_eq!(joined(&at).as_os_str().len(), limit);
    let scopes = module_scopes(&at, "test", "*".as_ref()).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].crate_name, "ok");
    let past = PathBuf::from(at.to_str().unwrap().replacen("/./", "//./", 1));
    assert_eq!(joined(&past).as_os_str().len(), limit + 1);
    let error = module_scopes(&past, "test", "*".as_ref()).unwrap_err();
    assert_eq!(error.path().as_os_str(), joined(&past).as_os_str());
    assert_eq!(error.error().raw_os_error(), Some(libc::ENAMETOOLONG));
}

#[cfg(target_os = "linux")]
#[test]
fn a_fifo_at_a_module_path_gets_no_data_open_and_the_flat_file_beside_it_gets_one() {
    use super::roots_tests::{fifo, opens, watched};

    let scratch = Scratch::new("module-opens");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    let conventional = || Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let found = |input: Input| walk(input, &[], &mut Declared::default()).unwrap();
    fs::write(&flat, "flat").unwrap();
    fifo(&nested);
    let (mut at_flat, mut at_nested) = (watched(&flat), watched(&nested));
    assert_eq!(found(conventional()), ["flat"]);
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (1, 0));
    assert!(found(Input::Override(nested.clone())).is_empty());
    assert_eq!(opens(&mut at_nested), 0);
    fs::remove_file(&flat).unwrap();
    fifo(&flat);
    let mut at_flat = watched(&flat);
    assert!(found(conventional()).is_empty());
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (0, 0));
    fs::remove_file(&nested).unwrap();
    fs::write(&nested, "nested").unwrap();
    let mut at_nested = watched(&nested);
    assert_eq!(found(conventional()), ["nested"]);
    assert_eq!((opens(&mut at_flat), opens(&mut at_nested)), (0, 1));
}

#[test]
fn a_nested_file_this_process_may_not_read_is_a_fault_ahead_of_the_flat_file_s_text() {
    let scratch = Scratch::new("module-denied");
    let directory = scratch.0.join("named");
    fs::create_dir(&directory).unwrap();
    let flat = scratch.0.join("named.rs");
    let nested = directory.join("mod.rs");
    fs::write(&flat, "flat").unwrap();
    fs::write(&nested, "nested").unwrap();
    fs::set_permissions(&nested, Permissions::from_mode(0o000)).unwrap();
    let conventional = Input::Conventional {
        flat: flat.clone(),
        directory: directory.clone(),
    };
    let found = walk(conventional, &[], &mut Declared::default());
    if File::open(&nested).is_ok() {
        assert_eq!(found.unwrap(), ["flat"]);
        return;
    }
    let fault = found.unwrap_err();
    assert_eq!(fault.path(), nested);
    assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
    let fault = walk(
        Input::Override(nested.clone()),
        &[],
        &mut Declared::default(),
    )
    .unwrap_err();
    assert_eq!(fault.path(), nested);
    assert_eq!(fault.error().kind(), ErrorKind::PermissionDenied);
}

/// Each declaration of a name is one read of its target, and a file on the way to the selected
/// scope counts as the selected files do.
#[test]
fn a_walk_whose_module_files_pass_the_source_limit_together_is_a_fault_that_names_the_file() {
    let scratch = Scratch::new("walk-sum");
    let limit: usize = 8 << 20;
    let part = scratch.0.join("part.rs");
    let declared = "#[path = \"part.rs\"]\nmod named;\n";
    let root = |count: usize| {
        let source = scratch.0.join("lib.rs");
        Input::Body(declared.repeat(count), scratch.0.clone(), source)
    };
    let lengths = |first: Input, names: &[&str]| {
        walk(first, names, &mut Declared::default())
            .map(|found| found.iter().map(String::len).collect::<Vec<_>>())
    };
    let refused = |first: Input, names: &[&str], path: &Path| {
        let error = lengths(first, names).unwrap_err();
        assert_eq!(error.path(), path);
        assert_eq!(error.error().kind(), ErrorKind::FileTooLarge);
    };

    fs::write(&part, "a".repeat(limit / 8)).unwrap();
    assert_eq!(lengths(root(8), &["named"]).unwrap(), [limit / 8; 8]);
    refused(root(9), &["named"], &part);
    fs::write(&part, "a".repeat(limit / 8 + 1)).unwrap();
    refused(root(8), &["named"], &part);

    let outer = scratch.0.join("outer.rs");
    let half = format!("{}{}", declared.repeat(4), "a".repeat(limit / 2));
    fs::write(&outer, &half[..limit / 2]).unwrap();
    let above = || {
        let source = scratch.0.join("lib.rs");
        Input::Body("mod outer;".to_owned(), scratch.0.clone(), source)
    };
    fs::write(&part, "a".repeat(limit / 8)).unwrap();
    let names = ["outer", "named"];
    assert_eq!(lengths(above(), &names).unwrap(), [limit / 8; 4]);
    fs::write(&part, "a".repeat(limit / 8 + 1)).unwrap();
    refused(above(), &names, &part);
    assert_eq!(lengths(above(), &["outer"]).unwrap(), [limit / 2]);
}
