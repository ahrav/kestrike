//! These tests execute RB-bind-volume's kept-staging-entry listing verbatim.
//!
//! Each runbook command must occupy a single-line code span.

use std::ffi::{OsStr, OsString};
use std::fs::{self, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::read;
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";

/// `LIMIT` applies to the entire listing shell.
const LIMIT: Duration = Duration::from_secs(120);

/// `commands` returns the item's code spans that open with `mapfile ` and with `printf '%s %s`.
/// It panics unless each occurs once in the item and on one line.
fn commands() -> (String, String) {
    let runbook = read(RUNBOOK);
    let (_, step) = runbook
        .split_once("### Step 3: Bind")
        .expect("the runbook holds step 3");
    let opening = "  - A line\n    `kestrike-bind: owner lock: kept the staging entry";
    let start = step.find(opening).expect("step 3 holds the item");
    let (item, _) = step[start..]
        .split_once("\n  - Any other refusal, or a failed driver step")
        .expect("an item follows the kept entry's item");
    let parts: Vec<&str> = item.split('`').collect();
    assert_eq!(parts.len() % 2, 1, "the item's code spans are closed");
    let span = |first: &str| {
        let found: Vec<&str> = parts
            .iter()
            .skip(1)
            .step_by(2)
            .copied()
            .filter(|span| span.starts_with(first))
            .collect();
        let [one] = found[..] else {
            panic!("{} code spans of the item open with {first:?}", found.len());
        };
        assert!(!one.contains('\n'), "{one:?} stands on more than one line");
        one.to_owned()
    };
    (span("mapfile "), span("printf '%s %s"))
}

/// `line` contains the listing status and count; `names` preserves the raw bytes of each
/// basename in `found`.
struct Listed {
    line: String,
    names: Vec<Vec<u8>>,
    err: String,
}

fn listed(dir: &Path, pattern: &str, path: &OsStr) -> Listed {
    let (listing, count) = commands();
    let script = format!(
        "dir=$1\npattern=$2\n{listing}\n{count}\nfor each in \"${{found[@]}}\"; do printf '%s\\0' \
         \"${{each##*/}}\"; done\n"
    );
    let mut command = Command::new("/bin/bash");
    command
        .args(["-c", &script, "bash"])
        .arg(dir)
        .arg(pattern)
        .env_clear()
        .env("PATH", path);
    let run = crate::restart::bounded(command, LIMIT);
    let at = run
        .stdout
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("the listing prints its status and its count on one line");
    let names = run.stdout[at + 1..]
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    Listed {
        line: String::from_utf8(run.stdout[..at].to_vec()).expect("the line is text"),
        names,
        err: String::from_utf8(run.stderr).expect("standard error is text"),
    }
}

fn host_path() -> OsString {
    std::env::var_os("PATH").expect("the test process has a PATH")
}

fn empty(path: &Path) {
    fs::write(path, b"").expect("the entry is written");
}

#[test]
fn the_runbook_s_listing_names_the_entry_of_a_whole_name_and_none_that_opens_with_it() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-whole");
    let dir = scratch.0.join("state");
    fs::create_dir(&dir).expect("the directory is made");
    for name in [
        OsStr::new("mappings.tmp"),
        OsStr::from_bytes(b"mappings.tmp\xff"),
        OsStr::new("mappings.tmpx"),
        OsStr::new("mappings.tmp.legacy"),
    ] {
        empty(&dir.join(name));
    }
    fs::create_dir(dir.join("below")).expect("the directory is made");
    empty(&dir.join("below/mappings.tmp"));
    let found = listed(&dir, "mappings.tmp", &host_path());
    assert_eq!((found.line.as_str(), found.err.as_str()), ("0 1", ""));
    assert_eq!(found.names, [b"mappings.tmp".to_vec()]);
    fs::remove_file(dir.join("mappings.tmp")).expect("the entry is removed");
    let found = listed(&dir, "mappings.tmp", &host_path());
    assert_eq!((found.line.as_str(), found.err.as_str()), ("0 0", ""));
    assert_eq!(found.names, Vec::<Vec<u8>>::new());
}

#[test]
fn the_runbook_s_listing_keeps_each_byte_of_the_names_a_pattern_takes() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-bytes");
    let dir = scratch.0.join("state");
    fs::create_dir(&dir).expect("the directory is made");
    let names: [&[u8]; 3] = [b"record.tmp\xff", b"record.tmp\n", b"record.tmp "];
    for name in names {
        empty(&dir.join(OsStr::from_bytes(name)));
    }
    let mut found = listed(&dir, "record.tmp?", &host_path());
    assert_eq!((found.line.as_str(), found.err.as_str()), ("0 3", ""));
    found.names.sort();
    let mut expected: Vec<Vec<u8>> = names.iter().map(|name| name.to_vec()).collect();
    expected.sort();
    assert_eq!(found.names, expected);
}

#[test]
fn the_runbook_s_listing_reads_another_status_than_0_where_its_word_names_no_directory() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-none");
    let dangling = scratch.0.join("dangling");
    symlink(scratch.0.join("absent"), &dangling).expect("the link is made");
    let regular = scratch.0.join("regular");
    empty(&regular);
    for (word, ending) in [
        (&dangling, "No such file or directory\n"),
        (&regular, "Not a directory\n"),
    ] {
        let found = listed(word, "mappings.tmp", &host_path());
        assert_eq!(found.line, "1 0", "{}", word.display());
        assert!(found.err.starts_with("find: "), "{}", found.err);
        assert!(found.err.ends_with(ending), "{}", found.err);
        assert_eq!(found.names, Vec::<Vec<u8>>::new());
    }
}

#[test]
fn the_runbook_s_listing_ends_a_find_that_sleeps_600_seconds_at_30_and_reads_status_124() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-limit");
    let dir = scratch.0.join("state");
    fs::create_dir(&dir).expect("the directory is made");
    empty(&dir.join("mappings.tmp"));
    let stand_in = scratch.0.join("bin");
    fs::create_dir(&stand_in).expect("the directory is made");
    let find = stand_in.join("find");
    fs::write(&find, "#!/bin/sh\nexec sleep 600\n").expect("the stand-in is written");
    fs::set_permissions(&find, Permissions::from_mode(0o700)).expect("the mode is set");
    let path =
        std::env::join_paths(std::iter::once(stand_in).chain(std::env::split_paths(&host_path())))
            .expect("the path joins");
    let began = Instant::now();
    let found = listed(&dir, "mappings.tmp", &path);
    let took = began.elapsed();
    assert_eq!((found.line.as_str(), found.err.as_str()), ("124 0", ""));
    assert_eq!(found.names, Vec::<Vec<u8>>::new());
    assert!(
        took >= Duration::from_secs(30),
        "the listing ended in {took:?}"
    );
}
