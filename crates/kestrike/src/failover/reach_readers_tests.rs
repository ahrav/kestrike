//! Where `Reach` is read: a non-test source under `crates/*/src` names `Reach::Shared`, `Reach::Instance`,
//! `Reach::Attached`, `device::Reach`, `records::Reach` or `failover::Reach` only under the bind, storage device,
//! failover, host and soak modules of `crates/kestrike/src`, so code differs by reach in those five modules alone.
//! The scan reads each file that a binary takes from outside the `src` trees by a followed `path` attribute
//! (`clients_closed_tests::reached`) as a source outside the five modules.

use crate::clients_closed_tests::{REACHED, reached, reached_outside, reaching};
use crate::oracle::guard_tests::{
    sources_within, test_source, tokens, workspace, workspace_within,
};

const READERS: [&str; 5] = [
    "crates/kestrike/src/bind/",
    "crates/kestrike/src/storage/device/",
    "crates/kestrike/src/failover/",
    "crates/kestrike/src/host/",
    "crates/kestrike/src/soak/",
];

const NAMES: [[&str; 3]; 6] = [
    ["Reach", "::", "Shared"],
    ["Reach", "::", "Instance"],
    ["Reach", "::", "Attached"],
    ["device", "::", "Reach"],
    ["records", "::", "Reach"],
    ["failover", "::", "Reach"],
];

fn reads_reach(text: &str) -> bool {
    text.contains("Reach")
        && tokens(text)
            .windows(3)
            .any(|window| NAMES.iter().any(|name| window == name))
}

fn readers(sources: &[(String, String)]) -> Vec<String> {
    let outside = |path: &str| !READERS.iter().any(|dir| path.starts_with(dir));
    sources
        .iter()
        .filter(|(path, text)| !test_source(path) && outside(path) && reads_reach(text))
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn reach_tokens_appear_only_under_the_five_reader_modules() {
    let _memory = crate::host::plan::tests::holding_mib(350);
    let sources = workspace();
    let records = "crates/kestrike/src/failover/records.rs";
    assert!(
        sources
            .iter()
            .any(|(path, text)| path == records && reads_reach(text))
    );
    assert!(
        sources
            .iter()
            .any(|(path, text)| path == "crates/kestrike/src/soak/store.rs" && reads_reach(text))
    );
    // The readers among the workspace's sources and `outside`, the files that a binary takes from outside the
    // `src` trees.
    let scan = |outside: &[(String, String)]| [readers(sources), readers(outside)].concat();
    assert_eq!(scan(reached()), Vec::<String>::new());
    let taken = reaching("fn f(r: &ShardRecord) -> bool { r.reach == Reach::Instance }");
    assert_eq!(
        scan(&reached_outside(&taken)),
        [REACHED],
        "a file that a binary takes from outside `src`, which a scan of the `src` trees alone passes"
    );
    let planted = "crates/kestrike/src/index/planted.rs";
    let plant = |text: &str| [(planted.to_owned(), text.to_owned())];
    for read in [
        "fn f(r: &ShardRecord) -> bool { r.reach == Reach::Instance }",
        "fn f(r: &ShardRecord) -> bool { r.reach == Reach::Attached }",
        "fn f(r: &ShardRecord) -> bool { r.reach != Reach::Shared }",
        "use crate::storage::device::Reach;",
        "use crate::failover::records::Reach;",
        "fn shared() -> crate::failover::Reach { todo!() }",
    ] {
        assert_eq!(readers(&plant(read)), [planted], "{read}");
    }
    let grouped = "use crate::failover::records::{Reach, ShardRecord}; fn f(r: &ShardRecord) -> Reach { r.reach }";
    assert_eq!(
        readers(&plant(grouped)),
        Vec::<String>::new(),
        "a grouped import names no token the rule reads"
    );
    for unread in [
        "// Reach::Shared in prose",
        "fn f() -> &'static str { \"Reach::Attached\" }",
        "struct Reach; fn f() -> Reach { Reach }",
    ] {
        assert_eq!(readers(&plant(unread)), Vec::<String>::new(), "{unread}");
    }
    let test = (
        "crates/kestrike/src/index/planted_tests.rs".to_owned(),
        "fn f() { Reach::Shared; }".to_owned(),
    );
    assert_eq!(readers(&[test]), Vec::<String>::new());
}

#[test]
fn the_source_scan_reads_a_file_at_its_limit_and_refuses_one_byte_more() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "source-limit", 0o700);
    std::fs::create_dir(dir.join("inner")).unwrap();
    std::fs::write(dir.join("inner/fits.rs"), "fn a(){}").unwrap();
    let mut found = Vec::new();
    sources_within(&dir, &dir, 8, &mut found);
    assert_eq!(found, [("inner/fits.rs".to_owned(), "fn a(){}".to_owned())]);
    std::fs::write(dir.join("inner/over.rs"), "fn a(){} ").unwrap();
    let refused =
        std::panic::catch_unwind(|| sources_within(&dir, &dir, 8, &mut Vec::new())).unwrap_err();
    let message = refused.downcast_ref::<String>().unwrap();
    assert!(
        message.starts_with("inner/over.rs: 9 bytes, above 8"),
        "{message}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A FIFO or a symbolic link named like a source ends the scan with the entry's name, and the scan opens neither:
/// an open of the FIFO for reading would wait for a writer.
#[test]
fn the_source_scan_ends_at_a_fifo_or_a_link_named_like_a_source_and_opens_neither() {
    use std::os::unix::ffi::OsStrExt;
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "source-kinds", 0o700);
    std::fs::write(dir.join("kept.rs"), "fn a(){}").unwrap();
    let refused = |name: &str, why: &str| {
        let scanned = std::panic::catch_unwind(|| sources_within(&dir, &dir, 64, &mut Vec::new()));
        let message = scanned.unwrap_err();
        let message = message.downcast_ref::<String>().unwrap();
        assert_eq!(message, &format!("{name}: {why}"));
        std::fs::remove_file(dir.join(name)).unwrap();
    };
    let fifo = std::ffi::CString::new(dir.join("pipe.rs").as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    refused("pipe.rs", "no regular file");
    std::os::unix::fs::symlink("kept.rs", dir.join("link.rs")).unwrap();
    refused("link.rs", "a symbolic link");
    std::os::unix::fs::symlink(".", dir.join("loop")).unwrap();
    refused("loop", "a symbolic link");
    let mut found = Vec::new();
    sources_within(&dir, &dir, 64, &mut found);
    assert_eq!(found, [("kept.rs".to_owned(), "fn a(){}".to_owned())]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An entry replaced between the scan's read of its type and the scan's open of it ends the scan with the entry's
/// name: a FIFO at a source's name is opened without a wait for a writer and refused, and a link at a source's or
/// a directory's name is refused by the device and inode of what the scan then reaches.
#[test]
fn the_source_scan_ends_at_an_entry_replaced_behind_the_read_of_its_type() {
    use crate::oracle::guard_tests::TYPED;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "source-swaps", 0o700);
    let aside = crate::scratch::own_dir(&std::env::temp_dir(), "source-swaps-aside", 0o700);
    std::fs::write(aside.join("other.rs"), "fn b(){}").unwrap();
    let scan = |why: &str| {
        let scanned = std::panic::catch_unwind(|| sources_within(&dir, &dir, 64, &mut Vec::new()));
        assert!(TYPED.take().is_none(), "{why}: the entry was replaced");
        let message = scanned.unwrap_err();
        assert_eq!(message.downcast_ref::<String>().unwrap(), why);
    };
    let source = dir.join("kept.rs");
    std::fs::write(&source, "fn a(){}").unwrap();
    TYPED.set(Some(Box::new(|path: &Path| {
        std::fs::remove_file(path).unwrap();
        let fifo = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    })));
    scan("kept.rs: no regular file");
    std::fs::remove_file(&source).unwrap();
    std::fs::write(&source, "fn a(){}").unwrap();
    let other = aside.join("other.rs");
    TYPED.set(Some(Box::new(move |path: &Path| {
        std::fs::remove_file(path).unwrap();
        std::os::unix::fs::symlink(&other, path).unwrap();
    })));
    scan("kept.rs: replaced behind its type");
    std::fs::remove_file(&source).unwrap();
    std::fs::create_dir(dir.join("inner")).unwrap();
    let target = aside.clone();
    TYPED.set(Some(Box::new(move |path: &Path| {
        std::fs::remove_dir(path).unwrap();
        std::os::unix::fs::symlink(&target, path).unwrap();
    })));
    scan("inner: replaced behind its type");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&aside).unwrap();
}

/// `workspace_within` panics at a symbolic link in `crates` and at one named `src` in a crate's directory, so no file
/// outside the workspace is read as a source of it. A directory of `crates` with neither a manifest nor `src`, and
/// a file in `crates`, are passed over.
#[test]
fn the_workspace_scan_ends_at_a_linked_crate_or_a_linked_src() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "workspace-links", 0o700);
    let aside = crate::scratch::own_dir(&std::env::temp_dir(), "workspace-links-aside", 0o700);
    std::fs::write(aside.join("other.rs"), "fn b(){}").unwrap();
    std::fs::create_dir_all(root.join("crates/kept/src")).unwrap();
    std::fs::write(root.join("crates/kept/src/lib.rs"), "fn a(){}").unwrap();
    std::fs::create_dir(root.join("crates/bare")).unwrap();
    std::fs::write(root.join("crates/bare/src.rs"), "fn c(){}").unwrap();
    std::fs::write(root.join("crates/note"), "").unwrap();
    let refused = |link: &str| {
        let scanned = std::panic::catch_unwind(|| workspace_within(&root));
        let message = scanned.expect_err(link);
        let message = message.downcast_ref::<String>().unwrap();
        assert_eq!(message, &format!("{link}: a symbolic link"));
        std::fs::remove_file(root.join(link)).unwrap();
    };
    std::fs::create_dir(root.join("crates/linked")).unwrap();
    std::os::unix::fs::symlink(&aside, root.join("crates/linked/src")).unwrap();
    refused("crates/linked/src");
    std::os::unix::fs::symlink("kept", root.join("crates/alias")).unwrap();
    refused("crates/alias");
    let kept = ("crates/kept/src/lib.rs".to_owned(), "fn a(){}".to_owned());
    assert_eq!(workspace_within(&root), [kept]);
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&aside).unwrap();
}

#[test]
fn the_workspace_scan_ends_at_a_package_with_a_manifest_until_its_src_directory_holds_a_source() {
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "workspace-manifest", 0o700);
    std::fs::create_dir_all(root.join("crates/kept/src")).unwrap();
    std::fs::write(root.join("crates/kept/src/lib.rs"), "fn a(){}").unwrap();
    std::fs::create_dir(root.join("crates/pack")).unwrap();
    std::fs::write(root.join("crates/pack/Cargo.toml"), "[package]").unwrap();
    let ends = |why: &str| {
        let scanned = std::panic::catch_unwind(|| workspace_within(&root));
        let message = scanned.expect_err(why);
        assert_eq!(message.downcast_ref::<String>().unwrap(), why);
    };
    ends("crates/pack: a manifest and no src directory");
    std::fs::write(root.join("crates/pack/src"), "fn b(){}").unwrap();
    ends("crates/pack: a manifest and no src directory");
    std::fs::remove_file(root.join("crates/pack/src")).unwrap();
    std::fs::create_dir(root.join("crates/pack/src")).unwrap();
    ends("crates/pack: a src directory with no Rust source");
    std::fs::create_dir(root.join("crates/pack/src/inner")).unwrap();
    std::fs::write(root.join("crates/pack/src/inner/notes.txt"), "fn b(){}").unwrap();
    ends("crates/pack: a src directory with no Rust source");
    std::fs::write(root.join("crates/pack/src/lib.rs"), "fn b(){}").unwrap();
    let kept = ("crates/kept/src/lib.rs".to_owned(), "fn a(){}".to_owned());
    let pack = ("crates/pack/src/lib.rs".to_owned(), "fn b(){}".to_owned());
    assert_eq!(workspace_within(&root), [kept, pack]);
    std::fs::remove_dir_all(&root).unwrap();
}
