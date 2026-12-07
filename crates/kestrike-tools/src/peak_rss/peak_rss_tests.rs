//! Fixture metadata binds the expected answers to a specific recorder and interpreter.

use super::{pattern::compile, verdict};
use crate::json::{self as crate_json, Value};
use std::ffi::OsStr;
#[path = "../../tests/peak_rss/fixture.rs"]
mod fixture;

#[test]
fn every_record_has_its_observed_code_and_line() {
    let rows = fixture::rows();
    assert_eq!(rows.len(), 124);
    for r in rows {
        let (code, line) = verdict(
            &r.data,
            r.record.as_ref(),
            r.pattern.as_ref(),
            &r.bound,
            r.what.as_deref().map(OsStr::new),
        );
        assert_eq!(code, r.code, "{}: {}", r.group, r.line);
        fixture::assert_line(&r.data, line.to_str().unwrap(), &r.line);
    }
}

#[test]
fn the_checkout_script_matches_the_recorded_blob() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/peak-rss.py");
    let blob = crate::red_green::tree::blob_id::<sha1::Sha1>(&std::fs::read(path).unwrap());
    let Value::Object(doc) = crate_json::parse_unique(fixture::DOCUMENT).unwrap() else {
        panic!()
    };
    let Some(Value::Object(meta)) = doc.get("recorded") else {
        panic!()
    };
    assert_eq!(meta.get("blob"), Some(&Value::String(blob.into())));
}

#[test]
fn a_recording_identifies_its_source_interpreter_and_recorder() {
    let Value::Object(doc) = crate_json::parse_unique(fixture::DOCUMENT).unwrap() else {
        panic!()
    };
    assert!(fixture::identified(&doc));
    for key in ["blob", "commit", "python", "start", "sha256", "host"] {
        let mut partial = doc.clone();
        let Some(Value::Object(meta)) = partial.get_mut("recorded") else {
            panic!()
        };
        if key == "host" {
            meta.insert(key, Value::Null);
        } else {
            meta.remove(key).unwrap();
        }
        assert!(!fixture::identified(&partial), "{key}");
    }
    let mut reordered = doc;
    let meta = reordered.remove("recorded").unwrap();
    assert!(!fixture::identified(&reordered));
    reordered.insert("recorded", meta);
    assert!(!fixture::identified(&reordered));
}

#[test]
fn the_wait_retries_interruptions_and_only_a_terminal_status_supplies_an_end() {
    use super::run::{collected, terminal, waited};
    use std::io;
    let this = i32::try_from(std::process::id()).unwrap();
    assert_eq!(waited(this).unwrap_err().raw_os_error(), Some(libc::ECHILD));
    for (raw, end) in [(7 << 8, 7), (libc::SIGTERM, -libc::SIGTERM)] {
        assert_eq!(terminal(raw, 0).unwrap(), (end, 0));
        assert!(terminal(raw, -1).is_err());
    }
    for raw in [(libc::SIGSTOP << 8) | 0x7f, 0xffff] {
        assert_eq!(
            terminal(raw, 0).unwrap_err().to_string(),
            format!("nonterminal status {raw}")
        );
    }
    let interrupt = || io::Error::from_raw_os_error(libc::EINTR);
    for denied in [false, true] {
        for unavailable in [false, true] {
            let mut calls = 0;
            let moved = (!denied)
                .then_some(())
                .ok_or_else(|| io::Error::from_raw_os_error(libc::EPERM));
            let result = collected(moved, || {
                calls += 1;
                if calls == 1 {
                    Err(interrupt())
                } else if unavailable {
                    Err(io::Error::from_raw_os_error(libc::ECHILD))
                } else {
                    Ok((7, 8192))
                }
            });
            assert_eq!(calls, 2);
            let expected = match (denied, unavailable) {
                (true, _) => Err("process group: Operation not permitted".into()),
                (false, true) => Err("wait4: No child processes".into()),
                _ => Ok((7, 8192)),
            };
            assert_eq!(result, expected);
        }
    }
}

#[test]
fn the_append_submits_the_complete_row_once_even_on_a_short_write() {
    use std::io::{self, Write};
    struct Sink(Vec<Vec<u8>>, usize, Vec<u8>);
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            if self.0.len() == 1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let accepted = bytes.len().min(self.1);
            self.2.extend_from_slice(&bytes[..accepted]);
            Ok(accepted)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    use io::ErrorKind::{Other, WriteZero};
    for (limit, close, expected) in [
        (3, Ok(()), Err(WriteZero)),
        (32, Ok(()), Ok(())),
        (32, Err(Other.into()), Err(Other)),
    ] {
        let mut sink = Sink(Vec::new(), limit, Vec::new());
        let result = super::run::append(&mut sink, |_| close, b"bin", (-15, 123));
        let full = b"bin\tsignal 15\t123\n";
        assert_eq!(sink.0, [full, full]);
        assert_eq!(sink.2, full[..limit.min(full.len())]);
        assert_eq!(result.map_err(|e| e.kind()), expected);
    }
}

#[test]
fn records_open_in_append_mode() {
    use std::os::fd::AsRawFd;
    let dir = crate::paths::tests::Scratch::new("peak-append");
    let file = super::run::open_record(dir.0.join("record").as_os_str()).unwrap();
    // SAFETY: file owns the queried descriptor throughout F_GETFL.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0 && flags & libc::O_APPEND != 0);
}

#[test]
fn a_long_sequence_of_classes_matches_as_one_whole_name() {
    const CLASSES: usize = 128_000;
    let pattern = "[a-字]".repeat(CLASSES);
    assert!(matches!(
        regex::Regex::new(&pattern),
        Err(regex::Error::CompiledTooBig(_))
    ));
    let name = "z".repeat(CLASSES);
    let (code, line) = verdict(
        format!("{name}\texit 0\t1\n").as_bytes(),
        "r".as_ref(),
        pattern.as_ref(),
        &1u64.into(),
        Some("job".as_ref()),
    );
    assert_eq!(code, 0);
    assert_eq!(
        line.to_str().unwrap(),
        format!("job {name} (exit 0) peaked at 1 MiB resident, within its bound of 1 MiB")
    );
}

#[test]
fn only_literal_atoms_and_greedy_repetitions_of_them_are_admitted() {
    for accepted in ["cargo", "kestrike-[0-9a-f]+", "é?字*", "[a-]", "[a-z]?"] {
        assert!(compile(accepted.as_ref()).is_ok(), "{accepted}");
    }
    let syntax = ["", "a|b", "[", ".", "(a)", "^a", "a{2}", "a+?", "a**"];
    let classes = ["[-a]", "[]a]", "[^a]", "[a&&b]", "[[:alpha:]]", "[a[b]]"];
    let escapes = [
        r"\x61",
        r"[\w]",
        r"[a-\x7A]",
        r"[\x61]",
        r"[\x61-z]",
        r"[a\x62]",
        r"[a\w]",
    ];
    for refused in syntax.into_iter().chain(classes).chain(escapes) {
        assert!(compile(refused.as_ref()).is_err(), "{refused}");
    }
}

#[test]
fn every_descriptor_of_a_built_hold_closes_on_exec() {
    // SAFETY: a null attribute with size 0 and flag 1 asks the kernel for its Landlock ABI version.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            0 as libc::c_long,
            0 as libc::c_long,
            1 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    if abi < 3 {
        eprintln!("skipped: this kernel offers no Landlock ABI 3, {abi}");
        return;
    }
    let crate_dir =
        crate::paths::realpath(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let directory = crate_dir.join("src");
    if let Some(above) = crate_dir
        .ancestors()
        .find(|above| std::fs::read_dir(above).is_err())
    {
        eprintln!(
            "skipped: the hold lists {}, which this user cannot list",
            above.display()
        );
        return;
    }
    let tmpdir = crate_dir.join("tests");
    let hold = super::hold::Hold::build(
        directory.as_os_str().as_encoded_bytes(),
        Some(tmpdir.as_os_str()),
        None,
    )
    .unwrap_or_else(|reason| panic!("{}", String::from_utf8_lossy(&reason)));
    for descriptor in hold.descriptors() {
        // SAFETY: `descriptor` stays open while `hold` lives.
        let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
        assert!(
            flags >= 0,
            "{descriptor}: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC, "{descriptor}");
    }
}
