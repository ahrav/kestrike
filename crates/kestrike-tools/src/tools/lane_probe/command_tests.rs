use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use super::super::first::{First, Found, Wanted};
use super::{ending, line, relay, status};

#[test]
fn a_status_is_decimal_digits_alone_and_at_most_255() {
    let rows = [
        ("0", Some(0)),
        ("2", Some(2)),
        ("101", Some(101)),
        ("255", Some(255)),
        ("007", Some(7)),
        ("256", None),
        ("+2", None),
        ("-2", None),
        (" 2", None),
        ("2 ", None),
        ("", None),
        ("two", None),
        ("0x2", None),
    ];
    for (word, expected) in rows {
        assert_eq!(status(OsStr::new(word)), expected, "{word:?}");
    }
}

/// A stream that gives each of its pieces to one read and then fails or ends.
struct Pieces(Vec<io::Result<Vec<u8>>>);

impl Read for Pieces {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Ok(0);
        }
        let piece = self.0.remove(0)?;
        bytes[..piece.len()].copy_from_slice(&piece);
        Ok(piece.len())
    }
}

/// A copy that keeps what it is given but for one write, the one that `left` writes stand ahead of, which
/// fails.
struct Copy {
    kept: Vec<u8>,
    left: usize,
}

impl Write for Copy {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let fails = self.left == 0;
        self.left = self.left.wrapping_sub(1);
        if fails {
            return Err(io::Error::from_raw_os_error(libc::EFBIG));
        }
        self.kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn piece(text: &str) -> io::Result<Vec<u8>> {
    Ok(text.as_bytes().to_vec())
}

/// A copy that takes `whole` writes whole, then `part` bytes of the next write, and then fails each
/// write.
struct Short {
    kept: Vec<u8>,
    whole: usize,
    part: usize,
}

impl Write for Short {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.whole > 0 {
            self.whole -= 1;
            self.kept.extend_from_slice(bytes);
            return Ok(bytes.len());
        }
        let taken = std::mem::take(&mut self.part).min(bytes.len());
        if taken == 0 {
            return Err(io::Error::from_raw_os_error(libc::EFBIG));
        }
        self.kept.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_relay_copies_each_piece_and_reads_on_behind_a_failed_write_and_an_interrupted_read() {
    let stream = Pieces(vec![
        piece("Compiling\n"),
        Err(io::Error::from(io::ErrorKind::Interrupted)),
        piece("error: first\n"),
        piece("error: second\n"),
    ]);
    let mut copy = Copy {
        kept: Vec::new(),
        left: usize::MAX,
    };
    let mut first = First::new(b"error", Wanted::Line(b"error: first"));
    let (unread, unwritten, open) = relay(stream, &mut copy, &mut first);
    assert!(unread.is_none() && unwritten.is_none());
    assert_eq!(copy.kept, b"Compiling\nerror: first\nerror: second\n");
    assert!(!open, "the copy ends at a line feed");
    assert_eq!(first.end(), Found::Line);

    let mut stream = Pieces(vec![
        piece("Compiling\n"),
        piece("error: fi"),
        piece("rst\n"),
    ]);
    let mut copy = Copy {
        kept: Vec::new(),
        left: 1,
    };
    let mut first = First::new(b"error", Wanted::Line(b"error: first"));
    let (unread, unwritten, open) = relay(&mut stream, &mut copy, &mut first);
    assert!(unread.is_none());
    let unwritten = unwritten.expect("the second write failed");
    assert_eq!(unwritten.raw_os_error(), Some(libc::EFBIG));
    assert_eq!(
        copy.kept, b"Compiling\n",
        "no piece is written behind the failed write"
    );
    assert!(
        !open,
        "the copy ends at the line feed ahead of the failed write"
    );
    assert!(
        stream.0.is_empty(),
        "the stream is read to its end behind the failed write"
    );
    assert_eq!(
        first.end(),
        Found::Line,
        "the line that ends behind the failed write is read whole"
    );
}

/// A failed read ends the relay with what it read ahead of it: the read's error and no write's,
/// the copy of the pieces ahead, the answer of that copy's end, for a copy that ends at a line
/// feed and for one that ends inside a line, and the reader's line. The piece behind the failed
/// read stays unread.
#[test]
fn the_relay_ends_at_a_failed_read_with_what_it_read_ahead_of_it() {
    for (ahead, inside) in [("lab\n", false), ("lab", true)] {
        let mut stream = Pieces(vec![
            piece(ahead),
            Err(io::Error::from_raw_os_error(libc::EIO)),
            piece("unread\n"),
        ]);
        let mut copy = Copy {
            kept: Vec::new(),
            left: usize::MAX,
        };
        let mut first = First::new(b"", Wanted::Line(b"lab"));
        let (unread, unwritten, open) = relay(&mut stream, &mut copy, &mut first);
        assert_eq!(
            unread.and_then(|error| error.raw_os_error()),
            Some(libc::EIO),
            "{ahead:?}"
        );
        assert!(unwritten.is_none(), "{ahead:?}");
        assert_eq!(
            (copy.kept.as_slice(), open),
            (ahead.as_bytes(), inside),
            "{ahead:?}"
        );
        assert_eq!(stream.0.len(), 1, "{ahead:?}: one piece stays unread");
        assert_eq!(first.end(), Found::Line, "{ahead:?}");
    }
}

/// The relay's third answer is whether its copy ends inside a line. It is of the last byte the
/// copy took: a line feed at the end of a later piece ends a line that an earlier piece left
/// open, a line feed inside the last piece ends nothing, and a piece the copy refused whole
/// changes nothing, whether it ends with a line feed or not. A copy of no byte ends inside no line.
#[test]
fn the_relay_says_whether_its_copy_ends_inside_a_line() {
    let rows: [(&[&str], usize, &str, bool); 7] = [
        (&[], usize::MAX, "", false),
        (&["a\n"], usize::MAX, "a\n", false),
        (&["a"], usize::MAX, "a", true),
        (&["a\nb"], usize::MAX, "a\nb", true),
        (&["a", "\n"], usize::MAX, "a\n", false),
        (&["a\n", "b"], 1, "a\n", false),
        (&["a", "b\n"], 1, "a", true),
    ];
    for (pieces, left, kept, expected) in rows {
        let stream = Pieces(pieces.iter().copied().map(piece).collect());
        let mut copy = Copy {
            kept: Vec::new(),
            left,
        };
        let mut first = First::new(b"", Wanted::Line(b"a"));
        let (_, _, open) = relay(stream, &mut copy, &mut first);
        assert_eq!(
            (copy.kept.as_slice(), open),
            (kept.as_bytes(), expected),
            "{pieces:?}"
        );
    }
}

/// A write that takes a part of its piece and then fails leaves the copy at the last byte it took,
/// and the relay's answer is of that byte: a part that ends inside a line behind a piece that
/// ended one, and a part that ends a line behind a piece that left one open. Behind the failed
/// write the relay still reads the stream to its end and hands the reader each piece. In the third
/// row the part is of the stream's last piece, so no later write can fail in its place: the write's
/// error comes only from the retry of the rest of that piece, and a copy that reports the whole
/// piece as taken where it took a part gives no error there.
#[test]
fn the_relay_s_answer_is_of_the_last_byte_a_failed_write_took() {
    let rows: [(&[&str], usize, &str, bool); 3] = [
        (&["a\n", "bc", "\nd\n"], 1, "a\nb", true),
        (&["a", "b\nc", "\nd\n"], 2, "ab\n", false),
        (&["d\n", "bc"], 1, "d\nb", true),
    ];
    for (pieces, part, kept, expected) in rows {
        let mut stream = Pieces(pieces.iter().copied().map(piece).collect());
        let mut copy = Short {
            kept: Vec::new(),
            whole: 1,
            part,
        };
        let mut first = First::new(b"d", Wanted::Line(b"d"));
        let (unread, unwritten, open) = relay(&mut stream, &mut copy, &mut first);
        assert!(unread.is_none(), "{pieces:?}");
        let unwritten = unwritten.expect("the write behind the part failed");
        assert_eq!(unwritten.raw_os_error(), Some(libc::EFBIG), "{pieces:?}");
        assert_eq!(
            (copy.kept.as_slice(), open),
            (kept.as_bytes(), expected),
            "{pieces:?}"
        );
        assert!(stream.0.is_empty(), "{pieces:?}: the stream is read on");
        assert_eq!(first.end(), Found::Line, "{pieces:?}");
    }
}

#[test]
fn an_ending_other_than_an_exit_with_the_given_status_is_a_fault() {
    let exited = |code: i32| ExitStatus::from_raw(code << 8);
    assert_eq!(ending(exited(2), 2), None);
    assert_eq!(ending(exited(101), 101), None);
    assert_eq!(
        ending(exited(0), 101).as_deref(),
        Some("the command exited 0, where it exits 101")
    );
    assert_eq!(
        ending(exited(124), 2).as_deref(),
        Some("the command exited 124, where it exits 2")
    );
    assert_eq!(
        ending(ExitStatus::from_raw(libc::SIGKILL), 2).as_deref(),
        Some("signal 9 ended the command, where it exits 2")
    );
    assert_eq!(
        ending(ExitStatus::from_raw(libc::SIGTERM), 143).as_deref(),
        Some("signal 15 ended the command, where it exits 143"),
        "a signal's end is no exit with the status a shell gives it"
    );
}

#[test]
fn a_first_line_other_than_the_given_one_is_a_fault_that_names_the_prefix_and_the_line() {
    let word = OsStr::new;
    assert_eq!(
        line(Found::Line, word("error"), Wanted::Line(b"error: x")),
        None
    );
    assert_eq!(
        line(Found::Other, word("error"), Wanted::Line(b"error: x")).as_deref(),
        Some("the first line of its standard error that starts with 'error' is not 'error: x'")
    );
    assert_eq!(
        line(Found::Other, word(""), Wanted::Line(b"lab\tbuild")).as_deref(),
        Some("the first line of its standard error is not 'lab\\tbuild'")
    );
    assert_eq!(
        line(Found::None, word("error"), Wanted::Line(b"error: x")).as_deref(),
        Some(
            "its standard error holds no line that starts with 'error', where the first is 'error: x'"
        )
    );
    assert_eq!(
        line(Found::None, word(""), Wanted::Line(b"lab")).as_deref(),
        Some("its standard error holds no line, where the first is 'lab'")
    );
    assert_eq!(
        line(Found::Line, word(""), Wanted::Pair(b"lab patches=")),
        None
    );
    assert_eq!(
        line(Found::Other, word(""), Wanted::Pair(b"lab patches=")).as_deref(),
        Some(
            "the first line of its standard error is not 'lab patches=' with a pair of digests as the \
             rest of the line, {\"install\":H,\"commit\":H}, each H 64 lowercase hexadecimal digits in \
             double quotes or null in the install's place"
        )
    );
    assert_eq!(
        line(Found::None, word(""), Wanted::Pair(b"lab patches=")).as_deref(),
        Some(
            "its standard error holds no line, where the first is 'lab patches=' with a pair of digests \
             as the rest of the line, {\"install\":H,\"commit\":H}, each H 64 lowercase hexadecimal \
             digits in double quotes or null in the install's place"
        )
    );
}
