//! The FUSE server resolves all ASCII case variants of `record.tmp` to one empty regular file and lists that
//! file under one name.

use std::fs::{self, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::configfs_pin_tests::{in_a_copy, own_user_namespace};
use super::fixture::{not_run, run_body, temp_base};
use super::fuse_base_tests::{
    BATCH_FORGET, FORGET, GETATTR, INIT, INTERRUPT, LOOKUP, NO_FUSE, NO_NAMESPACE, SERVERS, STATFS,
    init_out, long, mount_fuse, serve, statfs_out,
};
use super::mappings::Mappings;
use crate::scratch::own_dir;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const KEPT: i32 = 0;
const UNLINKED: i32 = 20;
const UNJUDGED: i32 = 21;
const NO_PREMISE: i32 = 22;

const UNLINK: u32 = 10;
const READDIR: u32 = 28;

const STAGE: u64 = 2;
const STAGING: &[u8] = b"record.tmp";
const SPELLING: &str = "another spelling of a record's staging name";

fn attr(node: u64) -> Vec<u8> {
    let (mode, links) = match node {
        STAGE => (libc::S_IFREG | 0o600, 1),
        _ => (libc::S_IFDIR | 0o700, 2),
    };
    let mut out = Vec::with_capacity(88);
    for value in [node, 0, 0, 0, 0, 0] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    for value in [0, 0, 0, mode, links, 0, 0, 0, 4096, 0] {
        out.extend_from_slice(&u32::to_ne_bytes(value));
    }
    out
}

fn entry_out(node: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    for value in [node, 1, 0, 0] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&attr(node));
    out
}

fn attr_out(node: u64) -> Vec<u8> {
    let mut out = vec![0; 16];
    out.extend_from_slice(&attr(node));
    out
}

fn dirent(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + name.len() + 8);
    for value in [STAGE, 1] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    for value in [u32::try_from(name.len()).unwrap(), u32::from(libc::DT_REG)] {
        out.extend_from_slice(&value.to_ne_bytes());
    }
    out.extend_from_slice(name);
    out.resize(out.len().next_multiple_of(8), 0);
    out
}

fn answer(
    opcode: u32,
    node: u64,
    body: &[u8],
    listed: &[u8],
    gone: &mut bool,
) -> Option<Result<Vec<u8>, i32>> {
    match opcode {
        INIT => Some(Ok(init_out())),
        LOOKUP => {
            let name = body.split(|byte| *byte == 0).next().unwrap_or_default();
            let reached = node == 1 && !*gone && name.eq_ignore_ascii_case(STAGING);
            Some(reached.then(|| entry_out(STAGE)).ok_or(libc::ENOENT))
        }
        GETATTR => Some(Ok(attr_out(node))),
        STATFS => Some(Ok(statfs_out())),
        READDIR if node == 1 && !*gone && long(body, 8) == 0 => Some(Ok(dirent(listed))),
        READDIR => Some(Ok(Vec::new())),
        UNLINK => {
            *gone = true;
            Some(Ok(Vec::new()))
        }
        FORGET | BATCH_FORGET | INTERRUPT => None,
        _ => Some(Err(libc::ENOSYS)),
    }
}

fn written_over(root: &Path, listed: &'static [u8]) -> i32 {
    if own_user_namespace(libc::CLONE_NEWNS).is_err() {
        return NO_NAMESPACE;
    }
    let Ok(device) = OpenOptions::new().read(true).write(true).open("/dev/fuse") else {
        return NO_FUSE;
    };
    if !mount_fuse(root, &device) {
        return NO_FUSE;
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let served = Arc::clone(&seen);
    SERVERS.keep([std::thread::spawn(move || {
        let mut gone = false;
        serve(device, &served, |opcode, node, body| {
            answer(opcode, node, body, listed, &mut gone)
        });
    })]);
    let reached = fs::symlink_metadata(root.join("record.tmp"))
        .is_ok_and(|entry| entry.is_file() && entry.len() == 0);
    let names: Option<Vec<_>> = fs::read_dir(root).ok().and_then(|entries| {
        entries
            .map(|entry| entry.ok().map(|entry| entry.file_name()))
            .collect()
    });
    let lists = names.is_some_and(|names| names == [std::ffi::OsStr::from_bytes(listed)]);
    if !reached || !lists {
        return NO_PREMISE;
    }
    let written = Mappings::write_kept(&root.join("record"), b"the next record").map(drop);
    let unlinked = seen.lock().unwrap().contains(&UNLINK);
    let spelled = written.is_err_and(|refused| {
        refused.kind() == std::io::ErrorKind::AlreadyExists
            && refused.to_string().contains(SPELLING)
    });
    match (unlinked, spelled) {
        (false, true) => KEPT,
        (true, false) => UNLINKED,
        _ => UNJUDGED,
    }
}

fn outcome_of(listed: &'static [u8]) -> i32 {
    let dir = own_dir(&temp_base(), "bind-equated", 0o700);
    let root = dir.join("root");
    fs::create_dir(&root).unwrap();
    let outcome = in_a_copy(|| written_over(&root, listed));
    fs::remove_dir_all(&dir).unwrap();
    outcome
}

#[test]
fn a_path_write_unlinks_an_empty_stage_only_where_the_listing_shows_its_exact_name() {
    run_body(
        "bind::equated_names_tests::a_path_write_unlinks_an_empty_stage_only_where_the_listing_shows_its_exact_name",
        CHILD_DEADLINE,
        || {
            let outcomes = [&b"record.TMP"[..], STAGING].map(outcome_of);
            if outcomes
                .iter()
                .any(|outcome| [NO_NAMESPACE, NO_FUSE].contains(outcome))
            {
                return not_run("this host refuses a FUSE mount in a user and mount namespace");
            }
            assert_eq!(
                outcomes,
                [KEPT, UNLINKED],
                "(the write over a stage listed as record.TMP, the write over a stage listed as record.tmp)"
            );
        },
    );
}
