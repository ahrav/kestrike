//! These tests execute RB-bind-volume's kept-staging-entry listing verbatim.
//!
//! Each runbook command must occupy a single-line code span.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use super::read;
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;
use crate::stand_in::executable_private;

pub(super) const RUNBOOK: &str = "docs/runbooks/failover/RB-bind-volume.md";

/// `LIMIT` applies to the entire listing shell.
pub(super) const LIMIT: Duration = Duration::from_secs(120);

pub(super) fn item() -> String {
    let runbook = read(RUNBOOK);
    let (_, step) = runbook
        .split_once("### Step 3: Bind")
        .expect("the runbook holds step 3");
    let opening = "  - A line\n    `kestrike-bind: owner lock: kept the staging entry";
    let start = step.find(opening).expect("step 3 holds the item");
    let (item, _) = step[start..]
        .split_once("\n  - Any other refusal, or a failed driver step")
        .expect("an item follows the kept entry's item");
    item.to_owned()
}

pub(super) fn entry_conditions() -> String {
    let runbook = read(RUNBOOK);
    let rows: Vec<&str> = runbook
        .lines()
        .filter(|line| line.starts_with("| Entry conditions |"))
        .collect();
    let [row] = rows[..] else {
        panic!("{} rows open with the Entry conditions", rows.len());
    };
    row.to_owned()
}

fn span(text: &str, first: &str) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    assert_eq!(parts.len() % 2, 1, "the text's code spans are closed");
    let found: Vec<&str> = parts
        .iter()
        .skip(1)
        .step_by(2)
        .copied()
        .filter(|span| span.starts_with(first))
        .collect();
    let [one] = found[..] else {
        panic!("{} code spans open with {first:?}", found.len());
    };
    assert!(!one.contains('\n'), "{one:?} stands on more than one line");
    one.to_owned()
}

/// `commands` returns the item's code spans that open with `mapfile ` and with `printf '%s %s`.
/// It panics unless each occurs once in the item and on one line.
pub(super) fn commands() -> (String, String) {
    let item = item();
    (span(&item, "mapfile "), span(&item, "printf '%s %s"))
}

pub(super) fn bash(script: &str, words: &[&OsStr], path: &OsStr) -> Output {
    let mut command = Command::new("/bin/bash");
    command
        .args(["-c", script, "bash"])
        .args(words)
        .env_clear()
        .env("PATH", path);
    crate::restart::bounded(command, LIMIT)
}

/// `line` contains the listing status and count; `names` preserves the raw bytes of each
/// basename in `found`.
struct Listed {
    line: String,
    names: Vec<Vec<u8>>,
    err: String,
}

const NAMES: &str = "for each in \"${found[@]}\"; do printf '%s\\0' \"${each##*/}\"; done";

fn listed(dir: &Path, pattern: &str, path: &OsStr) -> Listed {
    let (listing, count) = commands();
    let script = format!("dir=$1\npattern=$2\n{listing}\n{count}\n{NAMES}\n");
    let run = bash(&script, &[dir.as_os_str(), OsStr::new(pattern)], path);
    let err = String::from_utf8_lossy(&run.stderr).into_owned();
    let Some(at) = run.stdout.iter().position(|&byte| byte == b'\n') else {
        panic!("the listing printed no line: {:?}: {err}", run.status);
    };
    let names = run.stdout[at + 1..]
        .split(|&byte| byte == 0)
        .filter(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    Listed {
        line: String::from_utf8(run.stdout[..at].to_vec()).expect("the line is text"),
        names,
        err,
    }
}

pub(super) fn host_path() -> OsString {
    std::env::var_os("PATH").expect("the test process has a PATH")
}

fn before_host_path(directory: &Path) -> OsString {
    let host = host_path();
    std::env::join_paths(
        std::iter::once(directory.to_path_buf()).chain(std::env::split_paths(&host)),
    )
    .expect("the path joins")
}

pub(super) fn empty(path: &Path) {
    fs::write(path, b"").expect("the entry is written");
}

pub(super) fn state(scratch: &Scratch) -> std::path::PathBuf {
    let dir = scratch.0.join("state");
    fs::create_dir(&dir).expect("the directory is made");
    dir
}

#[test]
fn the_runbook_s_listing_names_the_entry_of_a_whole_name_and_none_that_opens_with_it() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-whole");
    let dir = state(&scratch);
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
    let dir = state(&scratch);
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

fn stand_in_find(scratch: &Scratch, text: &str) -> OsString {
    let directory = scratch.0.join("bin");
    fs::create_dir(&directory).expect("the directory is made");
    executable_private(&directory.join("find"), text);
    before_host_path(&directory)
}

#[test]
fn the_runbook_s_listing_ends_a_find_that_sleeps_60_seconds_at_30_and_reads_status_124() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-limit");
    let dir = state(&scratch);
    empty(&dir.join("mappings.tmp"));
    let path = stand_in_find(&scratch, "#!/bin/sh\nexec sleep 60\n");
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

#[test]
fn the_runbook_s_listing_reads_the_status_of_a_find_that_fails_behind_a_name_it_printed() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-partial");
    let dir = state(&scratch);
    let text = "#!/bin/sh\nprintf '%s/mappings.tmp\\0' \"$1\"\nexit 2\n";
    let path = stand_in_find(&scratch, text);
    let found = listed(&dir, "mappings.tmp", &path);
    assert_eq!((found.line.as_str(), found.err.as_str()), ("2 1", ""));
    assert_eq!(found.names, [b"mappings.tmp".to_vec()]);
}

#[test]
fn the_runbook_s_resolution_keeps_a_line_feed_at_the_end_of_a_directory_s_name() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-resolved");
    let ending = scratch.0.join(OsStr::from_bytes(b"trail\n"));
    for directory in [&ending, &scratch.0.join("trail")] {
        fs::create_dir(directory).expect("the directory is made");
        empty(&directory.join("mappings.tmp"));
    }
    let through = scratch.0.join("through");
    symlink(&ending, &through).expect("the link is made");
    let dangling = scratch.0.join("dangling");
    symlink(scratch.0.join("absent"), &dangling).expect("the link is made");
    let resolve = span(&item(), "real=$(");
    let script = format!("dir=$1\n{resolve}\nprintf '%s\\0' \"$dir\"\n");
    let run = bash(&script, &[through.as_os_str()], &host_path());
    let shown = format!("$'{}/trail\\n'\n", scratch.0.display());
    let mut expected = shown.into_bytes();
    expected.extend(ending.clone().into_os_string().into_vec());
    expected.push(0);
    assert_eq!(run.stdout, expected);
    assert_eq!(run.stderr, b"");
    let run = bash(&script, &[dangling.as_os_str()], &host_path());
    let mut expected = dangling.clone().into_os_string().into_vec();
    expected.push(0);
    assert_eq!(run.stdout, expected);
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(err.ends_with("No such file or directory\n"), "{err}");
}

#[test]
fn the_runbook_s_upgrade_patterns_take_a_name_of_64_lowercase_hexadecimal_digits_alone() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-families");
    let dir = state(&scratch);
    let digest = "0123456789abcdef".repeat(4);
    let families = ["authority-refused-", "authority-unconfirmed-"];
    for family in families {
        for digits in [
            digest.clone(),
            digest[..63].to_owned(),
            format!("{digest}0"),
            digest.replacen('a', "A", 1),
            digest.replacen('f', "g", 1),
        ] {
            empty(&dir.join(format!("{family}{digits}.tmp")));
        }
        empty(&dir.join(format!("{family}{digest}.tmp.legacy")));
    }
    let conditions = entry_conditions();
    let builder = span(&conditions, "digits=");
    let (listing, count) = commands();
    let mut script = format!("IFS=\ndir=$1\n{builder}\n");
    let mut expected = b"512\n".to_vec();
    for family in families {
        let pattern = span(&conditions, &format!("pattern=\"{family}"));
        script.push_str(&format!("{pattern}\n{listing}\n{count}\n{NAMES}\n"));
        expected.extend(format!("0 1\n{family}{digest}.tmp\0").into_bytes());
    }
    let run = bash(&script, &[dir.as_os_str()], &host_path());
    assert_eq!(run.stderr, b"");
    assert_eq!(run.stdout, expected);
}

#[test]
fn the_runbook_s_upgrade_names_each_entry_of_a_listing_by_its_place_behind_the_pattern_s_builder() {
    let scratch = Scratch::within(scratch_root(), "kept-listing-places");
    let dir = state(&scratch);
    let refused: Vec<String> = ["0123456789abcdef", "fedcba9876543210"]
        .iter()
        .map(|digits| format!("authority-refused-{}.tmp", digits.repeat(4)))
        .collect();
    for name in refused
        .iter()
        .map(String::as_str)
        .chain(["mappings.tmp", "authority.tmp"])
    {
        empty(&dir.join(name));
    }
    let conditions = entry_conditions();
    let (listing, count) = commands();
    let named = |pattern: &str, place: &str| {
        let script = [
            "dir=$1",
            span(&conditions, "digits=").as_str(),
            "printf '%s\\n' \"${n-unset}\"",
            span(&conditions, pattern).as_str(),
            listing.as_str(),
            count.as_str(),
            place,
            span(&conditions, "name=${found[n]").as_str(),
            span(&conditions, "kept=\"$dir/$name.legacy\"").as_str(),
            span(&conditions, "printf '%s\\n' \"$name\"").as_str(),
            "printf '%s\\n' \"$kept\"",
        ]
        .join("\n");
        let run = bash(&script, &[dir.as_os_str()], &host_path());
        assert_eq!(run.stderr, b"", "{pattern}");
        let text = String::from_utf8(run.stdout).expect("the output is text");
        let lines: Vec<&str> = text.lines().collect();
        let [length, n, counted, name, kept] = lines[..] else {
            panic!(
                "{pattern}: the script printed {} lines: {text}",
                lines.len()
            );
        };
        assert_eq!((length, n), ("512", "unset"), "{pattern}");
        assert_eq!(
            kept,
            format!("{}/{name}.legacy", dir.display()),
            "{pattern}"
        );
        (counted.to_owned(), name.to_owned())
    };
    let first = span(&conditions, "n=0");
    for plain in ["mappings.tmp", "authority.tmp"] {
        let found = named(&format!("pattern='{plain}'"), &first);
        assert_eq!(found, ("0 1".to_owned(), plain.to_owned()));
        assert_eq!(named(&format!("pattern='{plain}'"), "n=1").1, "");
    }
    let family = "pattern=\"authority-refused-";
    let mut places = vec![named(family, &first), named(family, "n=1")];
    places.sort();
    let expected: Vec<(String, String)> = refused
        .iter()
        .map(|name| ("0 2".to_owned(), name.clone()))
        .collect();
    assert_eq!(places, expected);
    assert_eq!(named(family, "n=2").1, "");
    let unconfirmed = named("pattern=\"authority-unconfirmed-", &first);
    assert_eq!(unconfirmed, ("0 0".to_owned(), String::new()));
}
