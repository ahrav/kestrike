//! Each expectation is what the frozen script gave under Python 3.9.25 on a sink of the same
//! kind: `/dev/full` and a file under a size limit of 8,192 bytes, both of block size 4,096 (the
//! rows `wide-*-full` and `wide-*-limit` of `tests/chaos_contract_streams/recorded.json`), and a
//! hung-up terminal of block size 1,024, where the script's 1,396 bytes of help ended 0 with no
//! line on standard error and its 96 bytes of findings ended 120.

use std::io::{self, Write};

use super::{ABSENT, CHUNK, Standard, Streams};
use crate::chaos_contract::reads::Refusal;
use crate::json::Text;

/// A sink that takes `room` bytes in all and fails each write past them with `errno`.
struct Sink {
    room: usize,
    taken: Vec<u8>,
    errno: i32,
}

impl Sink {
    fn full() -> Self {
        Self::limited(0, 28)
    }

    fn limited(room: usize, errno: i32) -> Self {
        Self {
            room,
            taken: Vec::new(),
            errno,
        }
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let free = self.room - self.taken.len();
        if free == 0 && !bytes.is_empty() {
            return Err(io::Error::from_raw_os_error(self.errno));
        }
        let count = bytes.len().min(free);
        self.taken.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const IGNORED: &str =
    "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='utf-8'>\n";

/// `findings` submits `length` bytes to `Standard` with `sink` as its output and `block` as its
/// block size. After `put` succeeds, `findings` passes status 1 to `finish`; after a refusal, it
/// passes the status from `refuse`. It returns the final status and captured standard error.
fn findings(sink: &mut Sink, block: usize, length: usize) -> (u8, String) {
    let mut err = Vec::new();
    let streams = Streams {
        out: Some(sink),
        err: Some(&mut err),
        block,
    };
    let mut standard = Standard::new(streams);
    let code = match standard.put(&vec![b'a'; length]) {
        Ok(()) => 1,
        Err(refusal) => standard.refuse(&refusal),
    };
    let code = standard.finish(code);
    (code, String::from_utf8(err).expect("UTF-8"))
}

#[test]
fn a_full_device_ends_by_the_length_of_the_text_and_the_block_size() {
    let ignored = format!("{IGNORED}OSError: [Errno 28] No space left on device\n");
    let refused = "validate_contract: the check itself failed and decided nothing: OSError: [Errno 28] \
                   No space left on device\n";
    for (length, code, err) in [
        (370, 120, ignored.as_str()),
        (4096, 120, ignored.as_str()),
        (4097, 1, ""),
        (8191, 1, ""),
        (8192, 2, refused),
        (8193, 2, refused),
        (16385, 2, refused),
    ] {
        let mut sink = Sink::full();
        let ended = findings(&mut sink, 4096, length);
        assert_eq!(ended, (code, err.to_owned()), "{length} bytes");
        assert!(sink.taken.is_empty(), "{length} bytes");
    }
}

#[test]
fn a_file_size_limit_keeps_the_bytes_below_it() {
    let ignored = format!("{IGNORED}OSError: [Errno 27] File too large\n");
    let refused = "validate_contract: the check itself failed and decided nothing: OSError: [Errno 27] \
                   File too large\n";
    for (length, code, err, kept) in [
        (4097, 1, "", 4097),
        (8191, 1, "", 8191),
        (8192, 1, "", 8192),
        (8193, 120, ignored.as_str(), 8192),
        (16385, 2, refused, 8192),
    ] {
        let mut sink = Sink::limited(8192, 27);
        let ended = findings(&mut sink, 4096, length);
        assert_eq!(ended, (code, err.to_owned()), "{length} bytes");
        assert_eq!(sink.taken.len(), kept, "{length} bytes");
    }
}

#[test]
fn a_text_above_the_block_size_of_a_hung_up_terminal_is_dropped_at_the_script_s_end() {
    let ignored = format!("{IGNORED}OSError: [Errno 5] Input/output error\n");
    let mut sink = Sink::limited(0, 5);
    assert_eq!(findings(&mut sink, 1024, 1396), (1, String::new()));
    assert_eq!(findings(&mut sink, 1024, 96), (120, ignored));
}

/// On a full nonblocking pipe whose reader stays open, the frozen script ends each of these
/// lengths with the exit status 120 and the buffered writer's own words, behind its refusal from
/// 8,193 bytes on (Python 3.9.25, block size 4,096).
#[test]
fn a_write_that_would_block_keeps_a_block_and_ends_120_with_the_buffered_writer_s_words() {
    let words = "BlockingIOError: [Errno 11] write could not complete without blocking\n";
    let ignored = format!("{IGNORED}{words}");
    let refused =
        format!("validate_contract: the check itself failed and decided nothing: {words}{ignored}");
    for (length, err) in [
        (370, ignored.as_str()),
        (1396, ignored.as_str()),
        (8191, ignored.as_str()),
        (8193, refused.as_str()),
        (20000, refused.as_str()),
    ] {
        let mut sink = Sink::limited(0, libc::EAGAIN);
        let ended = findings(&mut sink, 4096, length);
        assert_eq!(ended, (120, err.to_owned()), "{length} bytes");
        assert!(sink.taken.is_empty(), "{length} bytes");
    }
}

fn streams<'a>(out: Option<&'a mut dyn Write>, err: Option<&'a mut dyn Write>) -> Streams<'a> {
    Streams {
        out,
        err,
        block: CHUNK,
    }
}

#[test]
fn an_absent_stream_refuses_a_write_and_moves_a_print() {
    let absent = Refusal::failed(Text::from(ABSENT));
    let line = format!("{}\n", absent.line());
    let mut err = Vec::new();
    let mut standard = Standard::new(streams(None, Some(&mut err)));
    assert!(standard.closed());
    assert_eq!(standard.put(b"claim\n"), Err(absent.clone()));
    assert_eq!(standard.say(b"help\n", 0), Ok(0));
    assert_eq!(standard.refuse(&absent), 2);
    assert_eq!(standard.finish(2), 2);
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        format!("help\n{line}")
    );

    let mut out = Vec::new();
    let mut standard = Standard::new(streams(Some(&mut out), None));
    assert_eq!(standard.say(b"findings\n", 1), Err(absent.clone()));
    assert_eq!(standard.put(b"usage\n"), Ok(()));
    assert_eq!(standard.refuse(&absent), 2);
    assert_eq!(standard.finish(2), 2);
    assert_eq!(
        String::from_utf8(out).expect("UTF-8"),
        format!("usage\n{line}")
    );

    let mut full = Sink::full();
    let mut standard = Standard::new(streams(Some(&mut full), None));
    assert_eq!(standard.refuse(&absent), 2);
    assert_eq!(standard.finish(2), 120);

    let mut standard = Standard::new(streams(None, None));
    assert_eq!(standard.put(b"claim\n"), Err(absent.clone()));
    assert_eq!(standard.say(b"findings\n", 1), Err(absent.clone()));
    assert_eq!(standard.refuse(&absent), 2);
    assert_eq!(standard.finish(2), 2);
}

/// A sink whose first write fails with the error number 28 and whose later writes succeed.
#[derive(Default)]
struct FailsOnce {
    failed: bool,
    taken: Vec<u8>,
}

impl Write for FailsOnce {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !std::mem::replace(&mut self.failed, true) {
            return Err(io::Error::from_raw_os_error(28));
        }
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// With standard error closed and `/dev/full` on standard output, the frozen script ends a ledger
/// argument of 9,000 letters, whose refusal passes [`CHUNK`] bytes, with the exit status 120
/// (Python 3.9.25): the failed print raises inside `main`, and the handler prints its own line.
#[test]
fn a_refusal_that_fails_on_standard_output_is_the_handler_s_line() {
    let long = "a".repeat(9000);
    let raised = Refusal::fatal(Text::from(long.as_str()));
    let mut full = Sink::full();
    let mut standard = Standard::new(streams(Some(&mut full), None));
    assert_eq!(standard.refuse(&raised), 2);
    assert_eq!(standard.finish(2), 120);

    let mut once = FailsOnce::default();
    let mut standard = Standard::new(streams(Some(&mut once), None));
    assert_eq!(standard.refuse(&raised), 2);
    assert_eq!(standard.finish(2), 2);
    assert_eq!(
        String::from_utf8(once.taken).expect("UTF-8"),
        "validate_contract: the check itself failed and decided nothing: OSError: [Errno 28] No \
         space left on device\n"
    );

    let handled = Refusal::failed(Text::from(long.as_str()));
    let mut full = Sink::full();
    let mut standard = Standard::new(streams(Some(&mut full), None));
    assert_eq!(standard.refuse(&handled), 1);
    assert_eq!(standard.finish(1), 1);
}
