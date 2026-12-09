//! A read can observe whether the previous read delivered a complete piece before polling again.

use std::cell::RefCell;
use std::io::{self, Read};

use super::decoding_tests::Reads;
use super::{LINE_CHARS, decode_console, log_console};

struct Poll<F>(F);
impl<F: FnMut(&mut [u8]) -> io::Result<usize>> Read for Poll<F> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        (self.0)(b)
    }
}

#[test]
fn interrupted_reads_keep_the_piece_cr_and_incomplete_scalar() {
    let chunks = [Some(&b"ok\r\xe6"[..]), None, Some(&b"\xb0\xb4b\xffc\n"[..])];
    let parts = chunks
        .into_iter()
        .map(|part| {
            part.map(<[u8]>::to_vec)
                .ok_or_else(|| io::ErrorKind::Interrupted.into())
        })
        .collect::<Vec<_>>();
    let mut pieces = Vec::new();
    decode_console(Reads(parts.into_iter()), |s| {
        pieces.push(s.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(pieces, ["ok\n", "水b�c\n"]);
}

#[test]
fn read_failure_drops_the_unfinished_piece_and_eof_returns_the_consumers_error() {
    for tail in [&b"part"[..], b"part\r", b"part\xe6"] {
        let chunks = vec![
            Ok([&b"ready\n"[..], tail].concat()),
            Err(io::Error::from_raw_os_error(libc::EIO)),
        ];
        let mut pieces = Vec::new();
        let error = decode_console(Reads(chunks.into_iter()), |s| {
            pieces.push(s.to_owned());
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EIO));
        assert_eq!(pieces, ["ready\n"]);
        let error =
            decode_console(tail, |_| Err(io::Error::from_raw_os_error(libc::EPIPE))).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EPIPE));
    }
}

#[test]
fn an_emit_error_ends_the_current_read_at_the_first_completed_piece() {
    for (bytes, first) in [
        (&b"a\rb\n"[..], "a\n"),
        (b"a\n\xff", "a\n"),
        (b"\xff\nmore\n", "�\n"),
    ] {
        let mut seen = Vec::new();
        let error = decode_console(bytes, |s| {
            seen.push(s.to_owned());
            Err(io::Error::from_raw_os_error(libc::ENOSPC))
        })
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
        assert_eq!(seen, [first]);
    }
}

#[test]
fn a_read_can_cross_the_piece_bound_and_contain_internal_carriage_returns() {
    let mut chunks = vec![Ok(vec![b'x'; 8191])];
    chunks.extend((0..7).map(|_| Ok(vec![b'x'; 8192])));
    chunks.push(Ok(b"xab\rcd\ref".to_vec()));
    let mut seen = Vec::new();
    decode_console(Reads(chunks.into_iter()), |s| {
        seen.push(s.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(
        seen,
        [
            "x".repeat(LINE_CHARS),
            "ab\n".into(),
            "cd\n".into(),
            "ef".into()
        ]
    );
}

#[test]
fn a_full_piece_reaches_the_consumer_before_the_next_read() {
    let delivered = RefCell::new(Vec::new());
    let mut remaining = LINE_CHARS;
    decode_console(
        Poll(|buf: &mut [u8]| {
            if remaining == 0 {
                assert_eq!(*delivered.borrow(), ["x".repeat(LINE_CHARS)]);
                return Ok(0);
            }
            let n = remaining.min(buf.len());
            buf[..n].fill(b'x');
            remaining -= n;
            Ok(n)
        }),
        |s| {
            delivered.borrow_mut().push(s.to_owned());
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn the_log_delivers_a_joined_line_before_polling_again() {
    let mut fragments = [&b"guest-"[..], b"binder: \xe6", b"\xb0\xb4\r", b"\n"].into_iter();
    let delivered = RefCell::new(Vec::new());
    let mut log = Vec::new();
    let (cut, result) = log_console(
        Poll(|buf: &mut [u8]| {
            if let Some(f) = fragments.next() {
                assert!(delivered.borrow().is_empty());
                buf[..f.len()].copy_from_slice(f);
                Ok(f.len())
            } else {
                assert_eq!(*delivered.borrow(), ["guest-binder: 水\n"]);
                Ok(0)
            }
        }),
        &mut log,
        100,
        |s| delivered.borrow_mut().push(s.to_owned()),
    );
    result.unwrap();
    assert!(!cut);
    assert_eq!(log, "guest-binder: 水\n".as_bytes());
}
