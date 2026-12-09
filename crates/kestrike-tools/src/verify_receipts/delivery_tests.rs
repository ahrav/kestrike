//! A buffered writer can accept the full text and report its first error on flush.

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{self, Write};

use super::{run, test_support::execute};

struct Buffered<'a> {
    pending: Vec<u8>,
    delivered: &'a RefCell<Vec<u8>>,
    fail: bool,
}

impl Write for Buffered<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.fail {
            return Err(io::Error::other("flush refused"));
        }
        self.delivered.borrow_mut().append(&mut self.pending);
        Ok(())
    }
}

#[test]
fn each_flush_finishes_before_the_next_stream_starts() {
    let (normal, doc, lines) = execute(&["gate"], Some(b"{}"));
    assert_eq!(normal, 1);
    for (fail_out, fail_err) in [(false, false), (false, true), (true, false), (true, true)] {
        let sink = RefCell::new(vec![]);
        let mut err = Buffered {
            pending: vec![],
            delivered: &sink,
            fail: fail_err,
        };
        let mut out = Buffered {
            pending: vec![],
            delivered: &sink,
            fail: fail_out,
        };
        let code = run(&[OsString::from("gate")], Some(b"{}"), &mut out, &mut err);
        assert_eq!(code, if fail_out || fail_err { 120 } else { normal });
        assert_eq!(out.pending, if fail_out { doc.as_bytes() } else { b"" });
        assert_eq!(err.pending, if fail_err { lines.as_bytes() } else { b"" });
        let expected = [
            if fail_err { "" } else { &lines },
            if fail_out { "" } else { &doc },
        ]
        .concat();
        assert_eq!(*sink.borrow(), expected.as_bytes());
    }
}

#[test]
fn a_buffered_diagnostic_precedes_an_immediate_document() {
    struct Immediate<'a>(&'a RefCell<Vec<u8>>);
    impl Write for Immediate<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (normal, doc, lines) = execute(&["gate"], Some(b"{}"));
    let sink = RefCell::new(vec![]);
    let mut err = io::BufWriter::new(Immediate(&sink));
    assert_eq!(
        run(
            &[OsString::from("gate")],
            Some(b"{}"),
            &mut Immediate(&sink),
            &mut err
        ),
        normal
    );
    assert_eq!(*sink.borrow(), (lines + &doc).as_bytes());
}

#[test]
fn a_flush_failure_overrides_success_only_on_a_used_stream() {
    let mut out = vec![];
    let sink = RefCell::new(vec![]);
    let mut failing = Buffered {
        pending: vec![],
        delivered: &sink,
        fail: true,
    };
    let args = [OsString::from("--help")];
    assert_eq!(run(&args, None, &mut out, &mut failing), 0);
    assert_eq!(run(&args, None, &mut failing, &mut vec![]), 120);
    assert_eq!(failing.pending, out);
}
