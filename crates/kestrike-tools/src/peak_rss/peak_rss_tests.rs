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
fn the_verifier_holds_the_verdict_of_the_recorded_blob() {
    use sha2::{Digest, Sha256};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/verify-receipts.py"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let head = "def verdict(data, record, name, bound_mib, what=\"the library's test process\"):\n";
    let starts: Vec<_> = text.match_indices(head).map(|(at, _)| at).collect();
    assert_eq!(starts.len(), 1, "{head}");
    let block: String = text[starts[0]..].split_inclusive('\n').take(34).collect();
    let digest: String = Sha256::digest(block.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(digest, VERDICT_SHA256);
    assert_eq!(text.matches("\ndef verdict(").count(), 1);
}

/// The SHA-256 of lines 194 to 227 of the blob that the recorded document's `blob` names.
const VERDICT_SHA256: &str = "bda4c4d14c453a5b7bc7521cab1bd4b4aadcd5b6b15b0ad2a3bfb6602e2b9f74";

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

fn built_hold() -> Option<super::hold::Hold> {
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
        return None;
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
        return None;
    }
    let tmpdir = crate_dir.join("tests");
    let hold = super::hold::Hold::build(
        directory.as_os_str().as_encoded_bytes(),
        Some(tmpdir.as_os_str()),
        None,
    )
    .unwrap_or_else(|reason| panic!("{}", String::from_utf8_lossy(&reason)));
    Some(hold)
}

#[test]
fn every_descriptor_of_a_built_hold_closes_on_exec() {
    let Some(hold) = built_hold() else {
        return;
    };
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

/// With `copy`, a second writer of the report pipe, open through each read, the nonblocking reader
/// reads an empty pipe as no refusal and 8 bytes as `Reported::Call(1, 7)`.
#[test]
fn a_report_read_ends_at_the_bytes_the_pipe_holds_while_a_writer_copy_stays_open() {
    use super::hold::{Reported, reported, start_refused};
    use std::os::fd::{FromRawFd, OwnedFd};
    for bytes in [
        None,
        Some([1u32.to_ne_bytes(), 7i32.to_ne_bytes()].concat()),
    ] {
        let Some(hold) = built_hold() else {
            return;
        };
        let [_, reader, writer] = hold.descriptors();
        // SAFETY: `reader` stays open while `hold` lives, and `fcntl` takes integers by value.
        let flags = unsafe { libc::fcntl(reader, libc::F_GETFL) };
        assert_eq!(flags & libc::O_NONBLOCK, libc::O_NONBLOCK, "{flags}");
        // SAFETY: `writer` stays open while `hold` lives; a nonnegative result is a new descriptor
        // that `copy` alone owns.
        let copy = unsafe { libc::fcntl(writer, libc::F_DUPFD_CLOEXEC, 3) };
        assert!(copy >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `copy` is the open descriptor made above, owned here alone.
        let mut copy = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(copy) });
        match bytes {
            None => assert!(!start_refused(hold)),
            Some(bytes) => {
                std::io::Write::write_all(&mut copy, &bytes).unwrap();
                let report = reported(hold.started()).unwrap();
                assert_eq!(report, Reported::Call(1, 7));
            }
        }
        drop(copy);
    }
}

/// For a basename outside UTF-8, `recorded` closes the opened record and refuses with no row where
/// the close succeeds, and gives the close's error where it fails; a UTF-8 basename gets its row.
#[test]
fn a_record_beside_a_non_utf8_basename_is_closed_and_its_close_error_kept() {
    use super::run::recorded;
    use std::io;
    let closed = |result: io::Result<()>| move |_: Vec<u8>| result;
    let odd = b"a\xff";
    let refused = recorded(Ok(Vec::new()), closed(Ok(())), odd, (0, 1));
    assert_eq!(refused.unwrap_err(), "binary basename is not UTF-8");
    let failed = recorded(
        Ok(Vec::new()),
        closed(Err(io::ErrorKind::Other.into())),
        odd,
        (0, 1),
    );
    assert_eq!(failed.unwrap().unwrap_err().kind(), io::ErrorKind::Other);
    let unopened = recorded::<Vec<u8>>(
        Err(io::ErrorKind::NotFound.into()),
        closed(Ok(())),
        odd,
        (0, 1),
    );
    assert_eq!(
        unopened.unwrap().unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    let mut row = Vec::new();
    let mut kept = |file: &mut Vec<u8>| -> io::Result<()> {
        row.extend_from_slice(file);
        Ok(())
    };
    let appended = recorded(Ok(Vec::new()), |mut file| kept(&mut file), b"bin", (3, 9));
    assert!(matches!(appended, Ok(Ok(()))));
    assert_eq!(row, b"bin\texit 3\t9\n");
}

#[test]
fn the_parents_of_a_path_are_its_own_prefixes_nearest_first() {
    use super::hold::parents;
    type Pairs = &'static [(&'static [u8], &'static [u8])];
    let rows: [(&[u8], Pairs); 4] = [
        (b"/", &[]),
        (b"/a", &[(b"/", b"a")]),
        (b"//x", &[(b"//", b"x")]),
        (
            b"/a/bc/d",
            &[(b"/a/bc", b"d"), (b"/a", b"bc"), (b"/", b"a")],
        ),
    ];
    for (path, expected) in rows {
        assert_eq!(parents(path).collect::<Vec<_>>(), expected, "{path:?}");
    }
    let names = 15_000;
    let deep = b"/x".repeat(names);
    let mut count = 0;
    for (index, (parent, name)) in parents(&deep).enumerate() {
        let end = (2 * (names - 1 - index)).max(1);
        assert_eq!(parent.as_ptr(), deep.as_ptr());
        assert_eq!(parent, &deep[..end]);
        assert_eq!(name, b"x");
        count += 1;
    }
    assert_eq!(count, names);
}

#[test]
fn a_failed_kill_still_reaps_the_child_and_names_the_send() {
    use super::hold::stopped;
    use std::process::{Command, Stdio};
    let start = |program: &str, args: &[&str]| {
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = libc::pid_t::try_from(child.id()).unwrap();
        (child, pid)
    };
    let reaped = |mut child: std::process::Child| child.wait().unwrap_err().raw_os_error();
    let waitable = |pid| {
        let mut status = 0;
        // SAFETY: `status` is writable for the call, and `waitpid` takes `pid` by value.
        unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) }
    };
    let refused = |_| {
        // SAFETY: `__errno_location` returns a writable pointer to the calling thread's errno.
        unsafe { *libc::__errno_location() = libc::EPERM };
        -1
    };
    let (child, ended) = start("/bin/true", &[]);
    let (call, error) = stopped(ended, refused).unwrap_err();
    assert_eq!((call, error.raw_os_error()), ("kill", Some(libc::EPERM)));
    assert_eq!(waitable(ended), -1);
    assert_eq!(reaped(child), Some(libc::ECHILD));
    let (child, running) = start("/bin/sleep", &["600"]);
    assert_eq!(waitable(running), 0);
    // SAFETY: `running` stays unreaped until `stopped` waits for it, so `kill` targets that child.
    assert_eq!(
        stopped(running, |pid| unsafe { libc::kill(pid, libc::SIGKILL) }).unwrap(),
        None
    );
    assert_eq!(waitable(running), -1);
    assert_eq!(reaped(child), Some(libc::ECHILD));
}

#[test]
fn a_report_that_cannot_be_read_names_the_report_beside_a_started_child() {
    use super::hold::{reason, reported};
    use std::os::fd::AsRawFd;
    use std::process::{Command, Stdio};
    let (reader, writer) = std::io::pipe().unwrap();
    let mut child = Command::new("/bin/true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let directory = std::fs::File::open(env!("CARGO_MANIFEST_DIR")).unwrap();
    // SAFETY: both descriptors stay open for the call, and `dup2` takes their numbers by value.
    assert!(unsafe { libc::dup2(directory.as_raw_fd(), reader.as_raw_fd()) } >= 0);
    let error = reported(reader).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
    assert_eq!(
        reason(Err(error)),
        Some(b"the report: Is a directory".to_vec())
    );
    assert!(child.wait().unwrap().success());
    drop(writer);
}
