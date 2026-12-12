//! These tests exercise the source hasher's fallible reservations under the per-thread request limit of
//! `crate::heap`. Under Python 3.9.25, when `chaos/judges/core/validity.py`
//! encounters a memory refusal while listing paths, reading a file, or storing a judge-map name and digest,
//! the script prints a traceback ending in `MemoryError` and exits with status 1
//! (`tests/chaos_recorded/judges_hasher_rows.json`); the judge tool gives that result for a
//! [`TreeError::Io`] of kind `OutOfMemory` without a system error number.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{NAMES, TreeError, digest, files, tree_digest, tree_digest_reserving};
use crate::heap::{asked, limited};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn refusal(result: Result<String, TreeError>) -> Result<PathBuf, String> {
    match result {
        Err(TreeError::Io { path, error })
            if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none() =>
        {
            Ok(path)
        }
        other => Err(format!("{other:?}")),
    }
}

#[test]
fn the_digest_s_text_is_reserved_first_and_its_refusal_names_no_file() {
    let (result, bytes) = limited(63, || {
        asked(|| tree_digest("selector", Path::new("/absent")))
    });
    assert_eq!(refusal(result), Ok(PathBuf::new()));
    assert_eq!(bytes, 64, "the one request is the digest's 64 bytes");
}

#[test]
fn each_limit_gives_the_build_s_digest_or_a_refused_reservation() {
    let top = top();
    let judge = "chaos_judges";
    let compiled = digest(judge).expect("the build's digest").to_owned();
    let hashed = files(judge).expect("the judge's files");
    assert!(
        hashed.len() > 64,
        "the list of hashed paths grows past 2048 bytes"
    );
    let first = top.join(super::below_top(hashed[0]));
    let lock = top.join("Cargo.lock");
    let whole = fs::read(&lock).expect("the lock file").len() + 1;
    assert!(
        whole > 1 << 16,
        "the lock file's read buffer is the largest request"
    );
    let read = |limit: usize, reserving: bool| {
        limited(limit, || match reserving {
            true => tree_digest_reserving(judge, &top),
            false => tree_digest(judge, &top),
        })
    };
    for reserving in [false, true] {
        let least = if reserving { (1 << 22) + 1 } else { whole };
        assert_eq!(
            refusal(read(2048, reserving)),
            Ok(PathBuf::new()),
            "the list's growth"
        );
        let small = if reserving { least - 1 } else { (1 << 16) - 1 };
        for limit in [8192, 1 << 15, small] {
            assert_eq!(
                refusal(read(limit, reserving)),
                Ok(first.clone()),
                "{limit}: a read buffer"
            );
        }
        if !reserving {
            for limit in [1 << 16, whole - 1] {
                assert_eq!(
                    refusal(read(limit, reserving)),
                    Ok(lock.clone()),
                    "{limit}: the lock file's length and one byte"
                );
            }
        }
        for limit in [least, 1 << 23, usize::MAX] {
            assert_eq!(
                read(limit, reserving).ok(),
                Some(compiled.clone()),
                "{limit}"
            );
        }
    }
    for judge in NAMES {
        let compiled = digest(judge).map(str::to_owned);
        assert_eq!(tree_digest_reserving(judge, &top).ok(), compiled, "{judge}");
    }
}

#[test]
fn a_refused_name_names_no_file_and_a_held_name_reaches_the_read() {
    let scratch = Scratch::new("judges-names");
    let home = scratch.0.join("crates/kestrike-tools/src/selector");
    fs::create_dir_all(&home).expect("the judge's directory is made");
    let name = format!("{}.rs", "n".repeat(200));
    let file = home.join(&name);
    fs::write(&file, "fn held() {}\n").expect("the file is written");
    let listed = home.as_os_str().len();
    assert!(listed < 215, "the listing's own path fits under the limit");
    let read = |limit: usize| limited(limit, || tree_digest("selector", &scratch.0));
    assert_eq!(
        refusal(read(215)),
        Ok(PathBuf::new()),
        "the entry's path of 216 bytes"
    );
    assert_eq!(
        refusal(read(listed + 206)),
        Ok(file.clone()),
        "the read buffer"
    );
    let line = format!("{}  src/selector/{name}\n", hexdigest(b"fn held() {}\n"));
    assert_eq!(read(1 << 16).ok(), Some(hexdigest(line.as_bytes())));
}
