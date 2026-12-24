use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek};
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
fn a_stream_is_read_to_one_byte_past_its_reported_length_and_refused_there() {
    let taken = std::cell::Cell::new(0);
    let endless = || Counting {
        inner: io::repeat(b'x'),
        taken: &taken,
    };
    assert!(matches!(read_within(endless(), 8, 8), Ok(Ended::Changed)));
    assert_eq!(
        taken.get(),
        9,
        "a stream past a reported length at the bound"
    );
    taken.set(0);
    assert!(matches!(read_within(endless(), 0, 8), Ok(Ended::Changed)));
    assert_eq!(
        taken.get(),
        1,
        "a stream past a reported length below the bound"
    );
    taken.set(0);
    assert!(matches!(read_within(endless(), 9, 8), Ok(Ended::Larger)));
    assert_eq!(taken.get(), 0, "a reported length above the bound");
    let at = read_within(&b"12345678"[..], 8, 8).expect("the stream reads");
    assert!(matches!(at, Ended::Whole(bytes) if bytes == b"12345678"));
    let short = read_within(&b"123"[..], 3, 8).expect("the stream reads");
    assert!(matches!(short, Ended::Whole(bytes) if bytes == b"123"));
}

#[test]
fn a_stream_that_ends_early_or_grows_within_the_bound_is_refused_as_changed() {
    let early = read_within(&b"12"[..], 3, 8).expect("the stream reads");
    assert!(matches!(early, Ended::Changed), "a stream that ends early");
    let empty = read_within(&b""[..], 3, 8).expect("the stream reads");
    assert!(
        matches!(empty, Ended::Changed),
        "a stream that ends at once"
    );
    let grown = read_within(&b"1234"[..], 3, 8).expect("the stream reads");
    assert!(
        matches!(grown, Ended::Changed),
        "a stream that grew within the bound"
    );
}

#[test]
fn a_stream_past_its_reported_length_at_the_bound_fills_the_capacity_of_the_one_buffer() {
    for room in [9, 4097] {
        let bytes = filled(io::repeat(b'x'), room).expect("the stream reads");
        assert_eq!((bytes.len(), bytes.capacity()), (room, room));
    }
}

struct Offered<'m> {
    most: &'m std::cell::Cell<usize>,
}

impl Read for Offered<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.most.set(self.most.get().max(buffer.len()));
        Ok(0)
    }
}

#[test]
fn a_file_cut_to_nothing_behind_its_status_is_offered_one_read_of_its_reported_length() {
    let most = std::cell::Cell::new(0);
    let cut = read_within(Offered { most: &most }, 1 << 30, READ_BOUND).expect("the stream reads");
    assert!(matches!(cut, Ended::Changed));
    assert!(most.get() <= 1 << 20, "{} bytes were offered", most.get());
}

struct Interrupted<'r> {
    reads: &'r std::cell::Cell<u32>,
    bytes: u32,
}

impl Read for Interrupted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        if !self.reads.get().is_multiple_of(INTERRUPTIONS) {
            return Err(io::Error::from_raw_os_error(libc::EINTR));
        }
        if self.bytes == 0 {
            return Ok(0);
        }
        self.bytes -= 1;
        buffer[0] = b'x';
        Ok(1)
    }
}

#[test]
fn a_read_interrupted_without_end_is_given_up_with_that_error() {
    struct Endless<'r>(&'r std::cell::Cell<u32>);
    impl Read for Endless<'_> {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.0.set(self.0.get() + 1);
            Err(io::Error::from_raw_os_error(libc::EINTR))
        }
    }
    for room in [9, 4097] {
        let reads = std::cell::Cell::new(0);
        let error = filled(Endless(&reads), room).expect_err("the read is given up");
        assert_eq!(error.raw_os_error(), Some(libc::EINTR));
        assert_eq!(reads.get(), INTERRUPTIONS);
    }
    let reads = std::cell::Cell::new(0);
    let between = Interrupted {
        reads: &reads,
        bytes: 2,
    };
    let whole = read_within(between, 2, 8).expect("the stream reads");
    assert!(matches!(whole, Ended::Whole(bytes) if bytes == b"xx"));
    assert_eq!(reads.get(), 3 * INTERRUPTIONS);
}

struct Halting {
    reads: u32,
    fault: io::ErrorKind,
}

impl Read for Halting {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        match self.reads {
            1 | 3 => {
                buffer[0] = b'0' + self.reads as u8;
                Ok(1)
            }
            2 => Err(self.fault.into()),
            _ => Ok(0),
        }
    }
}

#[test]
fn an_interrupted_read_is_taken_up_again_and_another_failed_read_is_its_error() {
    let interrupted = Halting {
        reads: 0,
        fault: io::ErrorKind::Interrupted,
    };
    let whole = read_within(interrupted, 2, 8).expect("the stream reads");
    assert!(matches!(whole, Ended::Whole(bytes) if bytes == b"13"));
    let failing = Halting {
        reads: 0,
        fault: io::ErrorKind::PermissionDenied,
    };
    match read_within(failing, 2, 8) {
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        Ok(_) => panic!("a failed read is its error"),
    }
}

#[test]
fn a_length_past_every_buffer_is_out_of_memory_with_no_text() {
    for outcome in [
        read_within(io::empty(), u64::MAX, u64::MAX).map(drop),
        filled(io::empty(), usize::MAX).map(drop),
    ] {
        let error = outcome.expect_err("the reservation is refused");
        assert_eq!(error.kind(), io::ErrorKind::OutOfMemory);
        assert!(error.get_ref().is_none(), "the error holds no text");
    }
}

#[test]
fn a_file_is_read_into_a_buffer_of_its_length_and_one_byte() {
    let scratch = Scratch::new("kani-evidence-exact");
    fs::write(scratch.0.join("compare-with.json"), vec![b' '; 4096]).expect("the file is written");
    match read_file(&scratch.0, OsStr::new("compare-with.json"), READ_BOUND) {
        Ok(Found::Bytes(bytes)) => assert_eq!((bytes.len(), bytes.capacity()), (4096, 4097)),
        other => panic!("a regular file reads as its bytes, not {other:?}"),
    }
}

#[test]
fn a_failed_close_behind_a_whole_read_is_the_error_of_the_read() {
    let scratch = Scratch::new("kani-evidence-close");
    fs::write(scratch.0.join("compare-with.argv"), b"cargo\nkani\n").expect("the file is written");
    let closed = std::cell::Cell::new(0);
    let failing = |mut file: File| {
        closed.set(closed.get() + 1);
        let offset = file.stream_position().expect("the offset reads");
        assert_eq!(offset, 11, "the read ends ahead of the close");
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
fn a_descriptor_of_a_directory_is_closed_once_and_reads_as_irregular() {
    let scratch = Scratch::new("kani-evidence-opened");
    let closed = std::cell::Cell::new(0);
    let failing = |file: File| {
        closed.set(closed.get() + 1);
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let directory = File::open(&scratch.0).expect("the directory opens");
    let found = read_opened(directory, &Text::from("x"), READ_BOUND, failing);
    assert!(matches!(found, Ok(Found::Irregular)), "{found:?}");
    assert_eq!(closed.get(), 1);
}

/// The symlink and the two-byte file under a one-byte bound distinguish the name refusal from
/// symlink and size refusals.
#[test]
fn a_name_of_another_form_than_one_component_is_refused_and_its_file_stays_unread() {
    let scratch = Scratch::new("kani-evidence-names");
    fs::create_dir(scratch.0.join("sub")).expect("the directory is made");
    fs::write(scratch.0.join("sub/at.txt"), b"0\n").expect("the file is written");
    symlink("at.txt", scratch.0.join("sub/link")).expect("the link is made");
    let absolute = scratch.0.join("sub/at.txt");
    assert!(absolute.is_absolute(), "{}", absolute.display());
    let linked = scratch.0.join("sub/link");
    let names = [absolute.as_os_str(), linked.as_os_str()];
    let others = ["sub/at.txt", "sub/link", "sub/", "..", ".", ""].map(OsStr::new);
    for name in names.into_iter().chain(others) {
        let line = format!(
            "{} names no entry of the evidence directory",
            Text::from_os(name)
        );
        for bound in [READ_BOUND, 1] {
            match read_file(&scratch.0, name, bound) {
                Err(Error::Refusal(refusal)) => assert_eq!(refusal.reason(), line),
                other => panic!("{name:?} is refused, not {other:?}"),
            }
        }
        assert_eq!(refused(Evidence::new(&scratch.0).entry(name)), line);
    }
    assert!(matches!(
        read_file(&scratch.0.join("sub"), OsStr::new("at.txt"), READ_BOUND),
        Ok(Found::Bytes(bytes)) if bytes == b"0\n"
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

#[test]
fn a_failed_close_behind_a_read_above_the_bound_keeps_the_size_refusal() {
    let scratch = Scratch::new("kani-evidence-close-above");
    fs::write(scratch.0.join("compare-with.exit"), b"0   \n").expect("the file is written");
    let closed = std::cell::Cell::new(0);
    let failing = |file: File| {
        closed.set(closed.get() + 1);
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    match read_file_closed(&scratch.0, OsStr::new("compare-with.exit"), 4, failing) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "compare-with.exit is larger than 4 bytes")
        }
        other => panic!("a read above the bound keeps its refusal, not {other:?}"),
    }
    assert_eq!(closed.get(), 1);
}

/// The status of `/proc/self/status` reports a length of 0 and its read gives bytes.
#[cfg(target_os = "linux")]
#[test]
fn a_file_whose_read_passes_its_reported_length_is_refused_as_changed() {
    match read_file(Path::new("/proc/self"), OsStr::new("status"), READ_BOUND) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "status changed while it was read");
            assert_eq!(refusal.code(), Code::ToolFailure);
        }
        other => panic!("a read past the reported length is refused, not {other:?}"),
    }
}

#[test]
fn an_absent_read_stands_on_its_evidence_and_a_refused_link_is_read_on_the_next_call() {
    let scratch = Scratch::new("kani-evidence-kept");
    let evidence = Evidence::new(&scratch.0);
    let name = OsStr::new("pins.txt");
    let absent = |evidence: &Evidence| {
        matches!(
            *evidence.entry(name).expect("the name is judged"),
            Entry::Absent
        )
    };
    assert!(absent(&evidence));
    fs::write(scratch.0.join(name), b"late\n").expect("the file is written");
    assert!(absent(&evidence), "the absent read stands");
    assert!(evidence.file("pins.txt").expect("judged").is_none());
    assert!(!absent(&Evidence::new(&scratch.0)));

    let linked = OsStr::new("kani-list.json");
    fs::write(scratch.0.join("kept.json"), b"{}").expect("the target is written");
    symlink("kept.json", scratch.0.join(linked)).expect("the link is made");
    let refusal = "kani-list.json is a symbolic link in the evidence directory";
    assert_eq!(refused(evidence.entry(linked)), refusal);
    assert_eq!(refused(evidence.entry(linked)), refusal);
    fs::remove_file(scratch.0.join(linked)).expect("the link is removed");
    fs::write(scratch.0.join(linked), b"[1]").expect("the file is written");
    let read = evidence.entry(linked).expect("the file reads");
    let Entry::File { bytes, sha256 } = &*read else {
        panic!("a regular file reads as a file, not {read:?}");
    };
    assert_eq!(
        (bytes.as_slice(), sha256),
        (&b"[1]"[..], &hexdigest(b"[1]"))
    );
}

#[test]
fn a_name_below_a_regular_file_reads_as_absent() {
    let scratch = Scratch::new("kani-evidence-below");
    let file = scratch.0.join("evidence");
    fs::write(&file, b"a file\n").expect("the file is written");
    let name = OsStr::new("pins.txt");
    assert!(matches!(
        read_file(&file, name, READ_BOUND),
        Ok(Found::Absent)
    ));
    let below = Evidence::new(&file);
    assert!(matches!(
        *below.entry(name).expect("the name is judged"),
        Entry::Absent
    ));
    assert!(below.names().expect("the file lists no name").is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_close_behind_a_changed_read_or_a_failed_read_keeps_that_read_s_outcome() {
    let closed = std::cell::Cell::new(0);
    let failing = || {
        |file: File| {
            closed.set(closed.get() + 1);
            drop(file);
            Err(io::Error::from_raw_os_error(libc::EIO))
        }
    };
    let grown = File::open("/proc/self/status").expect("the status opens");
    match read_opened(grown, &Text::from("status"), READ_BOUND, failing()) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "status changed while it was read")
        }
        other => panic!("a changed read keeps its refusal, not {other:?}"),
    }
    let scratch = Scratch::new("kani-evidence-unread");
    let path = scratch.0.join("kani-1.txt");
    fs::write(&path, b"held\n").expect("the file is written");
    let unreadable = OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("the file opens for writing alone");
    match read_opened(unreadable, &Text::from("kani-1.txt"), READ_BOUND, failing()) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EBADF)),
        other => panic!("a failed read keeps its error, not {other:?}"),
    }
    assert_eq!(closed.get(), 2);
}
