use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use crate::custody_tests::Scratch;
use crate::tree::{Sha1, hex, tree_id};

fn sha1(bytes: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(bytes);
    hex(&hash.finish())
}

#[test]
fn sha1_gives_the_digests_of_its_standard_vectors() {
    assert_eq!(sha1(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(sha1(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    let two_blocks = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(sha1(two_blocks), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    let mut pieces = Sha1::new();
    for piece in two_blocks.chunks(7) {
        pieces.update(piece);
    }
    assert_eq!(hex(&pieces.finish()), sha1(two_blocks));
    let million = vec![b'a'; 1_000_000];
    assert_eq!(sha1(&million), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
}

fn git(dir: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(arguments)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "check")
        .env("GIT_AUTHOR_EMAIL", "check@example.invalid")
        .env("GIT_COMMITTER_NAME", "check")
        .env("GIT_COMMITTER_EMAIL", "check@example.invalid")
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("made");
    fs::write(path, bytes).expect("written");
}

/// A tree of names that Git orders with a directory's name read as if it ended in `/`.
fn laid(top: &Path) {
    write(&top.join("a.b"), b"dot\n");
    write(&top.join("a/inner"), b"inner\n");
    write(&top.join("a-b"), b"hyphen\n");
    write(&top.join("ab"), b"");
    write(&top.join("deep/er/still/file.rs"), b"fn main() {}\n");
    write(&top.join("run.sh"), b"#!/bin/sh\n");
    fs::set_permissions(top.join("run.sh"), fs::Permissions::from_mode(0o755)).expect("mode");
    std::os::unix::fs::symlink("a/inner", top.join("linked")).expect("linked");
    write(&top.join("nested/target/kept.rs"), b"pub fn kept() {}\n");
    write(&top.join("tagged/CACHEDIR.TAG"), b"Signature: none\n");
    write(&top.join("tagged/kept"), b"kept\n");
    write(&top.join("large.bin"), &vec![b'k'; 200_000]);
}

#[test]
fn the_tree_id_of_a_clean_checkout_is_the_tree_of_its_head() {
    let scratch = Scratch::new("tree-id");
    let top = scratch.0.join("top");
    laid(&top);
    git(&top, &["init", "--quiet"]);
    git(&top, &["add", "--all"]);
    git(&top, &["commit", "--quiet", "-m", "laid"]);
    let wanted = git(&top, &["rev-parse", "HEAD^{tree}"]);
    assert_eq!(tree_id(&top), Ok(wanted.clone()));
    write(&top.join("target/release/check"), b"built");
    write(
        &top.join("crates/x/target/CACHEDIR.TAG"),
        b"Signature: 8a477f597d28d172789f06886806bc55\n",
    );
    write(&top.join("crates/x/target/debug/out"), b"built");
    fs::create_dir_all(top.join("empty/nested")).expect("made");
    assert_eq!(tree_id(&top), Ok(wanted.clone()));
    write(&top.join("crates/x/lib.rs"), b"pub fn f() {}\n");
    assert_ne!(tree_id(&top), Ok(wanted));
}

#[test]
fn an_empty_checkout_has_the_empty_tree_and_a_fifo_is_refused() {
    let scratch = Scratch::new("tree-empty");
    assert_eq!(
        tree_id(&scratch.0),
        Ok("4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_owned())
    );
    let made = Command::new("mkfifo")
        .arg(scratch.0.join("fifo"))
        .status()
        .expect("mkfifo starts");
    assert!(made.success());
    assert!(tree_id(&scratch.0).is_err_and(|refusal| refusal.contains("fifo")));
}
