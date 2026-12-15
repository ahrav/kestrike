use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::symlink;
use std::path::Path;

use super::*;
use crate::paths::tests::Scratch;

fn fifo(path: &Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("mkfifo starts");
    assert!(made.status.success(), "the FIFO is made: {}", made.status);
}

fn refused(outcome: Result<Rc<Entry>, Error>) -> String {
    match outcome {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_regular_file_is_read_once_and_its_digest_is_of_the_bytes_read() {
    let scratch = Scratch::new("kani-evidence-once");
    let path = scratch.0.join("pins.txt");
    fs::write(&path, b"first\n").expect("the file is written");
    let evidence = Evidence::new(&scratch.0);
    let first = evidence
        .entry(OsStr::new("pins.txt"))
        .expect("the file reads");
    fs::write(&path, b"second\n").expect("the file is rewritten");
    let again = evidence
        .entry(OsStr::new("pins.txt"))
        .expect("the file reads");
    for entry in [&first, &again] {
        let Entry::File { bytes, sha256 } = &**entry else {
            panic!("a regular file reads as a file");
        };
        assert_eq!(bytes, b"first\n");
        assert_eq!(sha256, &hexdigest(b"first\n"));
    }
    let fresh = Evidence::new(&scratch.0);
    let Entry::File { bytes, .. } = &*fresh.entry(OsStr::new("pins.txt")).expect("reads") else {
        panic!("a regular file reads as a file");
    };
    assert_eq!(bytes, b"second\n");
}

#[test]
fn a_taken_file_leaves_its_digest_alone_in_the_cache() {
    let scratch = Scratch::new("kani-evidence-take");
    let path = scratch.0.join("kani-1.txt");
    fs::write(&path, b"first\n").expect("the file is written");
    let evidence = Evidence::new(&scratch.0);
    let held = evidence
        .entry(OsStr::new("kani-1.txt"))
        .expect("the file reads");
    let Entry::File { bytes, sha256 } = evidence
        .take(OsStr::new("kani-1.txt"))
        .expect("the file is taken")
    else {
        panic!("a held file is taken as a copy of its bytes");
    };
    assert_eq!(
        (bytes.as_slice(), sha256.as_str()),
        (&b"first\n"[..], hexdigest(b"first\n").as_str())
    );
    drop(held);
    fs::write(&path, b"second\n").expect("the file is rewritten");
    for _ in 0..2 {
        let Entry::Digest { sha256 } = &*evidence.entry(OsStr::new("kani-1.txt")).expect("reads")
        else {
            panic!("the cache keeps the taken file's digest");
        };
        assert_eq!(sha256, &hexdigest(b"first\n"));
    }
    fs::write(scratch.0.join("kani-2.txt"), b"alone\n").expect("the file is written");
    let Entry::File { bytes, .. } = evidence.take(OsStr::new("kani-2.txt")).expect("taken") else {
        panic!("an unread file is taken with its bytes");
    };
    assert_eq!(bytes, b"alone\n");
    assert!(matches!(
        *evidence.entry(OsStr::new("kani-2.txt")).expect("reads"),
        Entry::Digest { .. }
    ));
}

#[test]
fn a_link_at_a_name_is_refused_and_the_directory_itself_may_be_a_link() {
    let scratch = Scratch::new("kani-evidence-link");
    let real = scratch.0.join("real");
    fs::create_dir(&real).expect("the directory is made");
    fs::write(real.join("target.json"), b"{}").expect("the target is written");
    symlink(real.join("target.json"), real.join("kani-list.json")).expect("the link is made");
    let evidence = Evidence::new(&real);
    assert_eq!(
        refused(evidence.entry(OsStr::new("kani-list.json"))),
        "kani-list.json is a symbolic link in the evidence directory"
    );
    let linked = scratch.0.join("linked");
    symlink(&real, &linked).expect("the directory link is made");
    let through = Evidence::new(&linked);
    assert!(matches!(
        *through.entry(OsStr::new("target.json")).expect("reads"),
        Entry::File { .. }
    ));
}

#[test]
fn a_fifo_reads_as_irregular_without_blocking_and_a_missing_name_as_absent() {
    let scratch = Scratch::new("kani-evidence-fifo");
    fifo(&scratch.0.join("cargo-config.json"));
    fs::create_dir(scratch.0.join("kani-1.txt")).expect("the directory is made");
    let evidence = Evidence::new(&scratch.0);
    for name in ["cargo-config.json", "kani-1.txt"] {
        assert!(matches!(
            *evidence
                .entry(OsStr::new(name))
                .expect("the entry is judged"),
            Entry::Irregular
        ));
        assert!(evidence.file(name).expect("the entry is judged").is_none());
    }
    assert!(matches!(
        *evidence
            .entry(OsStr::new("pins.txt"))
            .expect("an absent name reads"),
        Entry::Absent
    ));
    let gone = Evidence::new(&scratch.0.join("missing"));
    assert!(matches!(
        *gone
            .entry(OsStr::new("pins.txt"))
            .expect("an absent directory reads"),
        Entry::Absent
    ));
    assert!(gone.names().expect("an absent directory lists").is_empty());
}

/// A read-only open of a socket fails with `ENXIO`; the reader takes the entry's type from its
/// status.
#[test]
fn a_socket_reads_as_irregular() {
    let scratch = Scratch::new("kani-evidence-socket");
    crate::genmc::case::tests::socket_at(&scratch.0.join("pins.txt"));
    let evidence = Evidence::new(&scratch.0);
    assert!(matches!(
        evidence.entry(OsStr::new("pins.txt")).as_deref(),
        Ok(Entry::Irregular)
    ));
    assert!(matches!(evidence.file("pins.txt"), Ok(None)));
}

#[test]
fn a_file_one_byte_above_the_bound_is_refused_and_one_at_it_is_read() {
    let scratch = Scratch::new("kani-evidence-bound");
    let at = fs::File::create(scratch.0.join("at.txt")).expect("the file is made");
    at.set_len(READ_BOUND).expect("the file is sized");
    let above = fs::File::create(scratch.0.join("above.txt")).expect("the file is made");
    above.set_len(READ_BOUND + 1).expect("the file is sized");
    let evidence = Evidence::new(&scratch.0);
    assert_eq!(
        refused(evidence.entry(OsStr::new("above.txt"))),
        format!("above.txt is larger than {READ_BOUND} bytes")
    );
    let Entry::File { bytes, .. } = &*evidence.entry(OsStr::new("at.txt")).expect("reads") else {
        panic!("a file at the bound reads as a file");
    };
    assert_eq!(bytes.len() as u64, READ_BOUND);
}

#[test]
fn json_names_the_path_of_an_unreadable_file() {
    let scratch = Scratch::new("kani-evidence-json");
    fs::write(scratch.0.join("bad.json"), b"{").expect("the file is written");
    fs::write(scratch.0.join("good.json"), b"{\"a\": 1}\r\n").expect("the file is written");
    let evidence = Evidence::new(&scratch.0);
    let shown = scratch.0.display();
    for (name, lead) in [("bad.json", "bad.json: "), ("absent.json", "absent.json: ")] {
        match evidence.json(name) {
            Err(Error::Refusal(refusal)) => {
                assert!(
                    refusal
                        .reason()
                        .starts_with(&format!("unreadable {shown}/{lead}")),
                    "{}",
                    refusal.reason()
                );
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    assert!(matches!(evidence.json("good.json"), Ok(Value::Object(_))));
}

struct Counting<'c, R> {
    inner: R,
    taken: &'c std::cell::Cell<u64>,
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.taken.set(self.taken.get() + read as u64);
        Ok(read)
    }
}

#[test]
fn a_stream_is_read_to_one_byte_past_the_bound_and_refused_there() {
    let taken = std::cell::Cell::new(0);
    let endless = || Counting {
        inner: io::repeat(b'x'),
        taken: &taken,
    };
    assert!(matches!(read_within(endless(), 0, 8), Ok(None)));
    assert_eq!(taken.get(), 9, "a stream longer than its reported length");
    taken.set(0);
    assert!(matches!(read_within(endless(), 9, 8), Ok(None)));
    assert_eq!(taken.get(), 0, "a reported length above the bound");
    let at = read_within(&b"12345678"[..], 8, 8).expect("the stream reads");
    assert_eq!(at.as_deref(), Some(&b"12345678"[..]));
    let short = read_within(&b"123"[..], 3, 8).expect("the stream reads");
    assert_eq!(short.as_deref(), Some(&b"123"[..]));
}

#[test]
fn a_file_of_a_power_of_two_length_is_read_into_a_buffer_of_that_length() {
    let scratch = Scratch::new("kani-evidence-exact");
    fs::write(scratch.0.join("compare-with.json"), vec![b' '; 4096]).expect("the file is written");
    match read_file(&scratch.0, OsStr::new("compare-with.json"), READ_BOUND) {
        Ok(Found::Bytes(bytes)) => assert_eq!((bytes.len(), bytes.capacity()), (4096, 4096)),
        other => panic!("a regular file reads as its bytes, not {other:?}"),
    }
}

#[test]
fn a_failed_close_behind_a_whole_read_is_the_error_of_the_read() {
    let scratch = Scratch::new("kani-evidence-close");
    fs::write(scratch.0.join("compare-with.argv"), b"cargo\nkani\n").expect("the file is written");
    let closed = std::cell::Cell::new(0);
    let failing = |file: File| {
        closed.set(closed.get() + 1);
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let name = OsStr::new("compare-with.argv");
    match read_file_closed(&scratch.0, name, READ_BOUND, failing) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EIO)),
        other => panic!("a failed close is the system's error, not {other:?}"),
    }
    assert_eq!(closed.get(), 1);
    assert!(matches!(
        read_file(&scratch.0, name, READ_BOUND),
        Ok(Found::Bytes(bytes)) if bytes == b"cargo\nkani\n"
    ));
}

#[test]
fn a_file_above_the_bound_its_caller_gives_is_refused_with_that_bound() {
    let scratch = Scratch::new("kani-evidence-own-bound");
    fs::write(scratch.0.join("compare-with.exit"), b"0   \n").expect("the file is written");
    let name = OsStr::new("compare-with.exit");
    match read_file(&scratch.0, name, 4) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "compare-with.exit is larger than 4 bytes")
        }
        other => panic!("a file above its bound is refused, not {other:?}"),
    }
    assert!(matches!(
        read_file(&scratch.0, name, 5),
        Ok(Found::Bytes(bytes)) if bytes == b"0   \n"
    ));
}
