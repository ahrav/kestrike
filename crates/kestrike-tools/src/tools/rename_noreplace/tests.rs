use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::run;
use crate::paths::tests::Scratch;

fn renamed(from: &Path, to: &Path) -> u8 {
    run(Path::new("."), &[OsString::from(from), OsString::from(to)])
}

#[test]
fn a_vacant_name_takes_the_file_and_the_source_name_is_gone() {
    let scratch = Scratch::new("rename-noreplace-vacant");
    let (from, to) = (scratch.0.join("staged"), scratch.0.join("copy"));
    std::fs::write(&from, "staged").unwrap();
    let inode = std::fs::metadata(&from).unwrap().ino();
    assert_eq!(renamed(&from, &to), 0);
    assert!(!from.exists() && !from.is_symlink());
    assert_eq!(std::fs::metadata(&to).unwrap().ino(), inode);
}

#[test]
fn an_entry_at_the_name_stands_and_the_source_stays() {
    let scratch = Scratch::new("rename-noreplace-occupied");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let file = scratch.0.join("file");
    std::fs::write(&file, "other").unwrap();
    let dangling = scratch.0.join("dangling");
    std::os::unix::fs::symlink("nowhere", &dangling).unwrap();
    let linked = scratch.0.join("linked");
    std::fs::hard_link(&from, &linked).unwrap();
    assert_eq!(renamed(&from, &file), 1, "another file");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "other");
    assert_eq!(renamed(&from, &dangling), 1, "a dangling link");
    assert_eq!(std::fs::read_link(&dangling).unwrap(), Path::new("nowhere"));
    assert_eq!(renamed(&from, &linked), 1, "a second name of the same file");
    for name in [&from, &linked] {
        assert_eq!(std::fs::read_to_string(name).unwrap(), "staged", "{name:?}");
    }
}

#[test]
fn a_rename_the_kernel_refuses_moves_nothing() {
    let scratch = Scratch::new("rename-noreplace-refused");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let other = Path::new("/dev/shm");
    let device = |path: &Path| std::fs::metadata(path).unwrap().dev();
    assert_ne!(device(other), device(&scratch.0), "a second file system");
    let to = other.join(format!("rename-noreplace-{}", std::process::id()));
    assert_eq!(renamed(&from, &to), 2, "a rename across file systems");
    assert!(
        !to.exists() && !to.is_symlink(),
        "no copy stands at the name"
    );
    assert_eq!(std::fs::read_to_string(&from).unwrap(), "staged");
    assert_eq!(renamed(&scratch.0.join("absent"), &to), 2);
    assert_eq!(run(Path::new("."), &[OsString::from("one")]), 2, "usage");
}

#[test]
fn the_rename_is_one_system_call_by_number_with_six_words_behind_it() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/rename_noreplace/mod.rs");
    let text = std::fs::read_to_string(&source).expect("the module's source reads");
    let wrapper = ["libc::", "renameat2("].concat();
    assert_eq!(text.matches(&wrapper).count(), 0, "{wrapper}");
    let call = "libc::syscall(\n            libc::SYS_renameat2,\n            cwd,\n            \
                source.as_ptr() as Word,\n            cwd,\n            target.as_ptr() as Word,\n            \
                flags,\n            unused,\n        )";
    assert_eq!(text.matches(call).count(), 1, "the call's seven operands");
    assert!(text.contains("let (cwd, flags, unused): (Word, Word, Word) = ("));
    assert!(text.contains("type Word = libc::c_long;"));
}

#[test]
fn a_relative_name_is_renamed_from_the_working_directory() {
    let scratch = Scratch::new("rename-noreplace-relative");
    std::fs::write(scratch.0.join("staged"), "staged").unwrap();
    let moved = std::thread::scope(|scope| {
        let moving = scope.spawn(|| {
            // SAFETY: `unshare` takes `CLONE_FS` by value; on success the calling thread holds
            // its own working directory.
            assert_eq!(unsafe { libc::unshare(libc::CLONE_FS) }, 0);
            std::env::set_current_dir(&scratch.0).expect("the thread enters the directory");
            renamed(Path::new("staged"), Path::new("copy"))
        });
        moving.join().expect("the rename returns")
    });
    assert_eq!(moved, 0);
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("copy")).unwrap(),
        "staged"
    );
    assert!(!scratch.0.join("staged").exists());
}
