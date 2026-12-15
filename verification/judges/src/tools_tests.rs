use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::phase::tests::fresh;

fn tool(path: &Path, mode: u32) {
    fs::write(path, "").expect("a tool");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("its mode");
}

#[test]
fn a_bare_name_is_the_first_fitting_entry_on_path() {
    let scratch = fresh();
    let (first, second) = (scratch.path().join("first"), scratch.path().join("second"));
    for dir in [&first, &second] {
        fs::create_dir(dir).expect("a directory");
    }
    tool(&first.join("node"), 0o644);
    tool(&second.join("node"), 0o755);
    fs::create_dir(first.join("quint")).expect("a directory of the name");
    tool(&second.join("quint"), 0o755);
    let path = std::env::join_paths([&first, &second]).expect("a PATH");
    let path = Some(path.as_os_str());
    assert_eq!(
        located("node", path, true).expect("the tool"),
        second.join("node")
    );
    assert_eq!(
        located("node", path, false).expect("the file"),
        first.join("node")
    );
    assert_eq!(
        located("quint", path, true).expect("the tool"),
        second.join("quint")
    );
    let missing = located("java", path, true).expect_err("no java").detail;
    assert_eq!(missing, "no java on PATH");
    let unset = located("java", None, true).expect_err("no PATH").detail;
    assert_eq!(unset, "no java on PATH");
}

#[test]
fn a_name_with_a_slash_is_taken_as_its_path() {
    let scratch = fresh();
    let (plain, runnable) = (
        scratch.path().join("plain"),
        scratch.path().join("runnable"),
    );
    tool(&plain, 0o644);
    tool(&runnable, 0o755);
    let shown = |path: &Path| path.to_str().expect("a UTF-8 path").to_owned();
    let empty = Some(OsStr::new(""));
    assert_eq!(
        located(&shown(&runnable), empty, true).expect("the tool"),
        runnable
    );
    assert_eq!(
        located(&shown(&plain), empty, false).expect("the file"),
        plain
    );
    let detail = located(&shown(&plain), empty, true)
        .expect_err("no mode")
        .detail;
    assert!(
        detail.ends_with("is no executable regular file"),
        "{detail}"
    );
    let dir = shown(scratch.path());
    let detail = located(&dir, empty, false).expect_err("a directory").detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
}

#[test]
fn a_digest_is_the_sha256_of_a_regular_file_alone() {
    let scratch = fresh();
    let file = scratch.path().join("tool");
    fs::write(&file, "abc").expect("a file");
    assert_eq!(
        digest(&file).expect("its digest"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let large = scratch.path().join("large");
    fs::write(&large, vec![b'a'; (1 << 16) + 3]).expect("a file of two reads");
    assert_eq!(
        digest(&large).expect("its digest"),
        crate::tree::sha256(&vec![b'a'; (1 << 16) + 3])
    );
    let detail = digest(scratch.path()).expect_err("a directory").detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
    let fifo = scratch.path().join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).expect("a C path");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let detail = digest(&fifo).expect_err("a FIFO").detail;
    assert!(detail.ends_with("is no regular file"), "{detail}");
}

#[test]
fn a_package_tree_is_the_digest_of_its_sorted_listing_and_refuses_links_and_control_characters() {
    let scratch = fresh();
    let root = scratch.path().join("package");
    fs::create_dir_all(root.join("dist/src")).expect("a package");
    fs::write(root.join("package.json"), "{}\n").expect("its manifest");
    fs::write(root.join("dist/src/cli.js"), "cli\n").expect("a file");
    let listing = format!(
        "{}  dist/src/cli.js\n{}  package.json\n",
        crate::tree::sha256(b"cli\n"),
        crate::tree::sha256(b"{}\n")
    );
    assert_eq!(
        tree(&root).expect("the tree"),
        crate::tree::sha256(listing.as_bytes())
    );
    assert_eq!(
        package(&root.join("dist/src/cli.js")).expect("the package"),
        root.canonicalize().expect("its canonical path")
    );
    fs::write(root.join("dist/a\nb"), "").expect("a file whose name holds a line feed");
    let detail = tree(&root).expect_err("a control character").detail;
    assert!(
        detail.ends_with("holds a path that is not UTF-8 or holds a control character"),
        "{detail}"
    );
    fs::remove_file(root.join("dist/a\nb")).expect("removed");
    std::os::unix::fs::symlink("cli.js", root.join("dist/src/linked.js")).expect("a link");
    let detail = tree(&root).expect_err("a link").detail;
    assert!(
        detail.ends_with("holds dist/src/linked.js, a link or no regular file"),
        "{detail}"
    );
}
