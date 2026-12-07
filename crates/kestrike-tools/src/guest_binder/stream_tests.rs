//! A read can observe whether the previous read delivered a complete piece before polling again.

use std::cell::RefCell;
use std::io::{self, Read};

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
    let mut parts = chunks.into_iter();
    let mut pieces = Vec::new();
    decode_console(
        Poll(|buf: &mut [u8]| match parts.next() {
            Some(Some(s)) => {
                buf[..s.len()].copy_from_slice(s);
                Ok(s.len())
            }
            Some(None) => Err(io::ErrorKind::Interrupted.into()),
            None => Ok(0),
        }),
        |s| {
            pieces.push(s.to_owned());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(pieces, ["ok\n", "水b�c\n"]);
}

#[test]
fn read_failure_drops_the_unfinished_piece_and_eof_returns_the_consumers_error() {
    for tail in [&b"part"[..], b"part\r", b"part\xe6"] {
        let mut chunks = [
            Ok([&b"ready\n"[..], tail].concat()),
            Err(io::Error::from_raw_os_error(libc::EIO)),
        ]
        .into_iter();
        let mut pieces = Vec::new();
        let error = decode_console(
            Poll(|buf: &mut [u8]| {
                let bytes = chunks.next().expect("reading stops at EIO")?;
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }),
            |s| {
                pieces.push(s.to_owned());
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EIO));
        assert_eq!(pieces, ["ready\n"]);
        let error =
            decode_console(tail, |_| Err(io::Error::from_raw_os_error(libc::EPIPE))).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::EPIPE));
    }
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
