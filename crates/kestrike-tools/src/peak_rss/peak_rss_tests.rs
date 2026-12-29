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
    let endless = rows.iter().filter(|r| r.data == b"\t\t0\n").count();
    assert_eq!(endless, 1);
    for r in rows {
        let (code, line) = verdict(
            &r.data,
            r.record.as_ref(),
            r.pattern.as_ref(),
            &r.bound,
            r.what.as_deref().map(OsStr::new),
        );
        assert_eq!(code, r.code, "{}: {}", r.group, r.line);
        let expected = if r.data == b"\t\t0\n" {
            r"peak-rss.txt line 1 is not a file name, an end and a peak in KiB parted by tabs: '\t\t0'"
        } else {
            &r.line
        };
        fixture::assert_line(&r.data, line.to_str().unwrap(), expected);
    }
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
        let result = super::run::append(&mut sink, |_| close, b"bin", (-15, 123), None);
        let full = b"bin\tsignal 15\t123\n";
        assert_eq!(sink.0, [full, full]);
        assert_eq!(sink.2, full[..limit.min(full.len())]);
        assert_eq!(result.map_err(|e| e.kind()), expected);
    }
    let mut sink = Sink(Vec::new(), 32, Vec::new());
    let result = super::run::append(&mut sink, |_| Ok(()), b"bin", (0, 123), Some(45));
    assert!(result.is_ok());
    assert_eq!(sink.2, b"bin\texit 0\t123\t45\n");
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
    let refused = recorded(Ok(Vec::new()), closed(Ok(())), odd, (0, 1), None);
    assert_eq!(refused.unwrap_err(), "binary basename is not UTF-8");
    let failed = recorded(
        Ok(Vec::new()),
        closed(Err(io::ErrorKind::Other.into())),
        odd,
        (0, 1),
        None,
    );
    assert_eq!(failed.unwrap().unwrap_err().kind(), io::ErrorKind::Other);
    let unopened = recorded::<Vec<u8>>(
        Err(io::ErrorKind::NotFound.into()),
        closed(Ok(())),
        odd,
        (0, 1),
        None,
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
    let appended = recorded(
        Ok(Vec::new()),
        |mut file| kept(&mut file),
        b"bin",
        (3, 9),
        Some(7),
    );
    assert!(matches!(appended, Ok(Ok(()))));
    assert_eq!(row, b"bin\texit 3\t9\t7\n");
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
fn a_refused_kill_names_the_send_and_waits_for_the_child_no_longer_than_its_grace() {
    use super::hold::stopped;
    use std::io;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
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
    let refused = |_| Err(io::Error::from_raw_os_error(libc::EPERM));
    let grace = Duration::from_millis(200);
    let (mut child, ended) = start("/bin/true", &[]);
    let (call, error) = stopped(ended, refused, Duration::from_secs(60)).unwrap_err();
    assert_eq!((call, error.raw_os_error()), ("kill", Some(libc::EPERM)));
    assert_eq!(child.wait().unwrap_err().raw_os_error(), Some(libc::ECHILD));
    let (mut child, running) = start("/bin/sleep", &["600"]);
    let began = Instant::now();
    let (call, _) = stopped(running, refused, grace).unwrap_err();
    assert_eq!(call, "kill");
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(child.try_wait().unwrap(), None);
    child.kill().unwrap();
    assert!(child.wait().is_ok());
    let (mut child, running) = start("/bin/sleep", &["600"]);
    let killed = |pid| {
        // SAFETY: `pid` names `child`, which stays unreaped until `stopped` waits for it.
        if unsafe { libc::kill(pid, libc::SIGKILL) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    assert_eq!(stopped(running, killed, grace).unwrap(), None);
    assert_eq!(child.wait().unwrap_err().raw_os_error(), Some(libc::ECHILD));
    let (call, error) = stopped(1, refused, grace).unwrap_err();
    assert_eq!(
        (call, error.raw_os_error()),
        ("waitpid", Some(libc::ECHILD))
    );
}

#[test]
fn a_report_descriptor_that_cannot_be_read_is_named_the_report() {
    use super::hold::{reason, reported};
    use std::os::fd::OwnedFd;
    let directory = std::fs::File::open(env!("CARGO_MANIFEST_DIR")).unwrap();
    let reader = std::io::PipeReader::from(OwnedFd::from(directory));
    let error = reported(reader).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
    assert_eq!(
        reason(Err(error)),
        Some(b"the report: Is a directory".to_vec())
    );
}

fn judged(record: &str, pattern: &str, bound: u64, tree_bound: u64) -> (u8, String) {
    let (code, line) = super::own_verdict(
        record.as_bytes(),
        "peak-rss.txt".as_ref(),
        pattern.as_ref(),
        &bound.into(),
        &tree_bound.into(),
    );
    (code, line.to_str().unwrap().to_owned())
}

#[test]
fn a_process_within_its_bound_passes_beside_a_larger_tree_within_the_tree_s_bound() {
    let record = "kestrike-0a\texit 0\t4537888\t3389856\nother-1\texit 0\t9\n";
    assert_eq!(
        judged(record, "kestrike-[0-9a-f]+", 4096, 11264),
        (
            0,
            "the library's test process kestrike-0a (exit 0) peaked at 3311 MiB resident, within its \
             bound of 4096 MiB, and the largest process of its tree at 4432 MiB resident, within \
             that tree's bound of 11264 MiB"
                .to_owned()
        )
    );
    let exact = "kestrike-0a\texit 0\t11534336\t4194304\n";
    assert_eq!(judged(exact, "kestrike-[0-9a-f]+", 4096, 11264).0, 0);
}

#[test]
fn a_process_above_its_bound_or_a_tree_above_the_tree_s_bound_is_refused_with_that_bound() {
    let own = "kestrike-0a\texit 0\t4537888\t4194305\n";
    assert_eq!(
        judged(own, "kestrike-[0-9a-f]+", 4096, 11264),
        (
            1,
            "the library's test process kestrike-0a (exit 0) peaked at 4097 MiB resident, above its \
             bound of 4096 MiB, and the largest process of its tree at 4432 MiB resident, within \
             that tree's bound of 11264 MiB"
                .to_owned()
        )
    );
    let tree = "kestrike-0a\texit 0\t11534337\t1024\n";
    assert_eq!(
        judged(tree, "kestrike-[0-9a-f]+", 4096, 11264),
        (
            1,
            "the library's test process kestrike-0a (exit 0) peaked at 1 MiB resident, within its \
             bound of 4096 MiB, and the largest process of its tree at 11265 MiB resident, above \
             that tree's bound of 11264 MiB"
                .to_owned()
        )
    );
}

#[test]
fn a_matching_row_with_no_own_peak_is_refused_by_name_whatever_the_other_rows_hold() {
    let record = "kestrike-0a\texit 0\t2048\t1024\nkestrike-0b\tsignal 9\t3000\n";
    assert_eq!(
        judged(record, "kestrike-[0-9a-f]+", 4096, 11264),
        (
            1,
            "the library's test process kestrike-0b (signal 9) has no own peak in its row beside \
             the 3 MiB resident of its tree's largest process; the runner records none for a \
             process that a signal ended or that ran no exit handler, or where it made or read no \
             file for the figure"
                .to_owned()
        )
    );
}

#[test]
fn a_row_of_another_form_behind_a_match_with_no_own_peak_is_the_refusal() {
    let record = "kestrike-0a\texit 0\t2048\nother-1\texit 0\t5\t6\n";
    let (code, line) = judged(record, "kestrike-[0-9a-f]+", 4096, 11264);
    assert_eq!(code, 1);
    assert!(
        line.starts_with("peak-rss.txt line 2 is not a file name"),
        "{line}"
    );
    let record = "kestrike-0a\texit 0\t2048\t1024\nkestrike-0b\texit 0\t4096\t512\nkestrike-0c\tsignal 9\t3000\n";
    assert!(
        judged(record, "kestrike-[0-9a-f]+", 4096, 11264)
            .1
            .starts_with("the library's test process kestrike-0c (signal 9) has no own peak in its row beside the 3 MiB"),
    );
}

#[test]
fn a_tree_peak_of_another_run_of_the_same_binary_is_named_as_another_run_s() {
    let record = "kestrike-0a\texit 0\t2048\t2048\nkestrike-0a\texit 0\t8192\t1024\n";
    assert_eq!(
        judged(record, "kestrike-[0-9a-f]+", 2, 8),
        (
            0,
            "the library's test process kestrike-0a (exit 0) peaked at 2 MiB resident, within its \
             bound of 2 MiB, and the largest process of the tree of another run of kestrike-0a \
             (exit 0) at 8 MiB resident, within that tree's bound of 8 MiB"
                .to_owned()
        )
    );
}

#[test]
fn a_record_is_read_from_a_regular_file_alone_up_to_its_limit_and_with_no_wait() {
    use super::check::record;
    use crate::verify_receipts::test_support::{fifo_at, unwaited};
    use std::os::unix::fs::symlink;
    let dir = crate::paths::tests::Scratch::new("peak-record");
    let whole = dir.0.join("whole");
    std::fs::write(&whole, b"12345678").unwrap();
    assert_eq!(record(whole.as_os_str(), 8), Ok(b"12345678".to_vec()));
    assert_eq!(
        record(whole.as_os_str(), 7),
        Err("it holds more than 7 bytes".to_owned())
    );
    symlink("whole", dir.0.join("link")).unwrap();
    assert_eq!(
        record(dir.0.join("link").as_os_str(), 8),
        Err("Too many levels of symbolic links".to_owned())
    );
    assert_eq!(
        record(dir.0.as_os_str(), 8),
        Err("Is a directory".to_owned())
    );
    assert_eq!(
        record(dir.0.join("absent").as_os_str(), 8),
        Err("No such file or directory".to_owned())
    );
    let pipe = dir.0.join("pipe");
    fifo_at(&pipe);
    let read = pipe.clone();
    assert_eq!(
        unwaited(&pipe, move || record(read.as_os_str(), 8)),
        Err("it is no regular file".to_owned())
    );
}

#[test]
fn each_bound_is_held_over_every_matching_row() {
    let record = "kestrike-0a\texit 0\t2048\t2048\nkestrike-0b\texit 0\t8192\t1024\n";
    assert_eq!(
        judged(record, "kestrike-[0-9a-f]+", 2, 8),
        (
            0,
            "the library's test process kestrike-0a (exit 0) peaked at 2 MiB resident, within its \
             bound of 2 MiB, and the largest process of the tree of kestrike-0b (exit 0) at 8 MiB \
             resident, within that tree's bound of 8 MiB"
                .to_owned()
        )
    );
    assert_eq!(judged(record, "kestrike-[0-9a-f]+", 1, 8).0, 1);
    assert_eq!(judged(record, "kestrike-[0-9a-f]+", 2, 7).0, 1);
}

#[test]
fn a_row_of_another_form_fails_the_whole_record_and_a_refused_name_comes_first() {
    let shape = " is not a file name, an end and a tree's peak in KiB, alone or, where the end is exit N, \
                 ahead of an own peak at most as large, parted by tabs: ";
    for row in [
        "kestrike-0a\texit 0\t5\t6",
        "kestrike-0a\texit 0\t5\t",
        "kestrike-0a\texit 0\t5\t4\t3",
        "kestrike-0a\texit 0\t\t4",
        "kestrike-0a\texit 0\t5\t+4",
        "kestrike-0a\texit 0",
        "kestrike-0a\tsignal 9\t5\t4",
        "kestrike-0a\tsignal 9\t5\t5",
        "kestrike-0a\t\t5\t4",
        "kestrike-0a\tsignal\t5\t4",
        "kestrike-0a\texited\t5\t4",
        "kestrike-0a\texit \t5\t4",
        "kestrike-0a\texit 256\t5\t4",
        "kestrike-0a\texit +1\t5\t4",
        "kestrike-0a\texit 01\t5\t4",
    ] {
        let record = format!("other-1\texit 0\t9\t9\n{row}\n");
        let (code, line) = judged(&record, "other-[0-9a-f]+", 1, 1);
        assert_eq!(code, 1, "{row}");
        let refusal = format!(
            "peak-rss.txt line 2{shape}{}",
            crate::text::Text::from(row).repr()
        );
        assert_eq!(line, refusal);
    }
    let ended = "other-1\texit 0\t9\t9\nkestrike-0a\tsignal 9\t5\nkestrike-0b\texit 255\t5\t4\n";
    assert_eq!(judged(ended, "other-[0-9a-f]+", 1, 1).0, 0);
    let cut = "kestrike-0a\texit 0\t5\t4";
    assert!(
        judged(cut, "kestrike-[0-9a-f]+", 1, 1)
            .1
            .starts_with("peak-rss.txt line 1 ends with no newline")
    );
    assert_eq!(
        judged("x\texit 0\t1\n", "other-[0-9a-f]+", 1, 1).1,
        "no peak resident memory recorded for a test process named other-[0-9a-f]+ in peak-rss.txt"
    );
    assert_eq!(judged("no row\n", "(?=x)", 1, 1).0, 2);
}

#[test]
fn a_tree_s_peak_alone_stands_beside_an_exit_or_a_signal_and_its_number() {
    let checked = |row: &str| {
        let (code, line) = verdict(
            format!("other-1\texit 0\t9\n{row}\n").as_bytes(),
            "peak-rss.txt".as_ref(),
            "other-1".as_ref(),
            &1u64.into(),
            None,
        );
        (code, line.to_str().unwrap().to_owned())
    };
    let owned = |row: &str| judged(&format!("other-1\texit 0\t9\t9\n{row}\n"), "other-1", 1, 1);
    for end in ["exit 0", "exit 255", "signal 1", "signal 64"] {
        let row = format!("kestrike-0a\t{end}\t5");
        assert_eq!((checked(&row).0, owned(&row).0), (0, 0), "{end}");
    }
    for end in [
        "",
        "exit",
        "exited 0",
        "exit -1",
        "exit 01",
        "exit 256",
        "signal",
        "signal +9",
        "signal 09",
        "signal 0",
        "signal 65",
        "exit 0 signal 9",
    ] {
        let row = format!("kestrike-0a\t{end}\t5");
        for (shape, (code, line)) in [
            (
                " is not a file name, an end and a peak in KiB",
                checked(&row),
            ),
            (
                " is not a file name, an end and a tree's peak in KiB",
                owned(&row),
            ),
        ] {
            assert_eq!(code, 1, "{end}: {line}");
            assert!(
                line.starts_with(&format!("peak-rss.txt line 2{shape}")),
                "{end}: {line}"
            );
            assert!(
                line.ends_with(&crate::text::Text::from(row.as_str()).repr()),
                "{line}"
            );
        }
    }
}

#[test]
fn an_own_peak_is_one_to_nineteen_digits_and_a_line_feed_and_an_empty_file_holds_none() {
    use super::run::own_peak;
    for (text, peak) in [
        ("", Ok(None)),
        ("0\n", Ok(Some(0))),
        ("3389856\n", Ok(Some(3_389_856))),
        ("9223372036854775807\n", Ok(Some(i64::MAX as u64))),
        ("12345678901234567890\n", Err(())),
        ("3389856", Err(())),
        ("\n", Err(())),
        ("12\n34\n", Err(())),
        ("12 \n", Err(())),
        ("+12\n", Err(())),
        ("12\n\n", Err(())),
    ] {
        assert_eq!(own_peak(text.as_bytes()), peak, "{text:?}");
    }
}

#[test]
fn an_absent_or_empty_temporary_directory_is_the_default_and_a_named_one_is_resolved() {
    use super::run::scratch_parent;
    let default = std::fs::canonicalize("/tmp").unwrap();
    assert_eq!(scratch_parent(None).unwrap(), default);
    assert_eq!(scratch_parent(Some("".into())).unwrap(), default);
    let scratch = crate::paths::tests::Scratch::new("peak-scratch-parent");
    let real = std::fs::canonicalize(&scratch.0).unwrap().join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink("real", scratch.0.join("link")).unwrap();
    let linked = scratch.0.join("link").into_os_string();
    assert_eq!(scratch_parent(Some(linked)).unwrap(), real);
    let here = std::env::current_dir().unwrap();
    assert_eq!(
        scratch_parent(Some("/proc/self/cwd".into())).unwrap(),
        std::fs::canonicalize(&here).unwrap()
    );
    assert_eq!(scratch_parent(Some(".".into())).unwrap(), here);
    assert!(scratch_parent(Some(real.join("absent").into())).is_err());
}

#[test]
fn an_own_peak_file_is_removed_by_the_runner_that_created_it_alone() {
    use super::run::placed;
    let scratch = crate::paths::tests::Scratch::new("peak-own-taken");
    let own = scratch.0.join("own");
    std::fs::write(&own, "another's\n").unwrap();
    let refused = placed(scratch.0.clone()).err().expect("a taken name");
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "another's\n");
    let fresh = scratch.0.join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    drop(placed(fresh.clone()).unwrap());
    assert!(!fresh.exists());
}

#[test]
fn a_log_goes_to_a_name_with_a_hexadecimal_suffix_outside_the_manifest_s_own_harnesses() {
    use super::run::logged;
    let scratch = crate::paths::tests::Scratch::new("peak-logged");
    let manifest = scratch.0.join("Cargo.toml");
    let tables =
        "[[test]]\nname = \"sim-worker\"\nharness = false\n\n[[test]]\nname = \"net_unit\"\n";
    std::fs::write(&manifest, tables).unwrap();
    for (name, expected) in [
        ("kestrike-0123abcd", true),
        ("net_unit-00ff", true),
        ("sim_worker-4567", false),
        ("sim-worker-4567", false),
        ("rust_out", false),
        ("kestrike-", false),
        ("kestrike-0123ABCD", false),
        ("kestrike-0123abcg", false),
        ("-0123abcd", true),
    ] {
        let found = logged(name, Some(manifest.as_os_str()));
        assert_eq!(found, Ok(expected), "{name}");
    }
    assert_eq!(logged("sim_worker-4567", None), Ok(true));
    let absent = scratch.0.join("absent.toml");
    let refused = logged("kestrike-0123abcd", Some(absent.as_os_str())).unwrap_err();
    assert!(refused.starts_with("unreadable input "), "{refused}");
}

#[test]
fn a_record_is_published_under_a_new_name_and_never_over_an_entry() {
    use super::run::publish;
    let scratch = crate::paths::tests::Scratch::new("peak-publish");
    let log = scratch.0.join("log");
    std::fs::write(&log, "ok a\n").unwrap();
    let directory = scratch.0.join("records");
    std::fs::create_dir(&directory).unwrap();
    let record = directory.join(format!("a-00ff.{}.outcomes", std::process::id()));
    publish(&log, directory.as_os_str(), "a-00ff").unwrap();
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "ok a\n");
    std::fs::write(&log, "ok b\n").unwrap();
    let taken = publish(&log, directory.as_os_str(), "a-00ff").unwrap_err();
    assert_eq!(taken.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&record).unwrap(), "ok a\n");
    let absent = publish(&scratch.0.join("absent"), directory.as_os_str(), "b-00ff").unwrap_err();
    assert_eq!(absent.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    assert!(publish(&scratch.0, directory.as_os_str(), "c-00ff").is_err());
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
}
