//! The read sizes in a decoding row separate bytes that may belong to one code point or newline.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::sync::LazyLock;

use super::{decode_console, log_console};
use crate::gameday::test_support::field;
use crate::json::{self, Value};
use crate::measurement_frame::{numbers_support::word as string, test_support::items as array};
use crate::sizing_worksheet::evaluate_support::index_of as count;

static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("decoding_recorded.json")).expect("recorded rows")
});

#[test]
fn both_stream_recordings_name_the_current_binder_blob() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(root.join("../../scripts/guest-binder.py")).unwrap();
    let blob = crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes);
    let fake =
        json::parse_unique(include_str!("../../tests/guest_binder/qemu_recorded.json")).unwrap();
    assert_eq!(string(field(&DOCUMENT, "blob")), blob);
    assert_eq!(string(field(&fake, "binder_blob")), blob);
}

fn runs<T>(value: &Value, unit: impl Fn(&str, usize) -> T) -> Vec<T> {
    array(value)
        .iter()
        .map(|run| {
            let [s, n] = array(run) else {
                panic!("expected unit and count")
            };
            unit(string(s), count(n))
        })
        .collect()
}

pub(super) struct Reads(pub(super) std::vec::IntoIter<io::Result<Vec<u8>>>);

impl Read for Reads {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(next) = self.0.next() else {
            return Ok(0);
        };
        let bytes = next?;
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

#[test]
fn each_read_boundary_gives_the_recorded_pieces() {
    assert_eq!(
        string(field(&DOCUMENT, "blob")),
        "1fd9aa6d134b908aae2b92a0c1336e5420f3145f"
    );
    assert_eq!(string(field(&DOCUMENT, "python")), "3.9.25");
    let rows = array(field(&DOCUMENT, "decoding"));
    assert_eq!(rows.len(), 24);
    for row in rows {
        let blocks = runs(field(row, "reads"), |hex, n| {
            let unit: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            Ok(unit.repeat(n))
        });
        let expected: Vec<String> = array(field(row, "pieces"))
            .iter()
            .map(|piece| runs(piece, str::repeat).concat())
            .collect();
        let mut pieces = Vec::new();
        decode_console(Reads(blocks.into_iter()), |s| {
            pieces.push(s.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(pieces, expected, "{}", string(field(row, "name")));
    }
}

struct Writer<'a> {
    events: &'a RefCell<Vec<Vec<String>>>,
    fault: &'a str,
}

impl Write for Writer<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.fault == "write" && !self.events.borrow().is_empty() {
            return Err(io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.events
            .borrow_mut()
            .push(vec!["write".into(), str::from_utf8(bytes).unwrap().into()]);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.fault == "flush" && self.events.borrow().len() > 1 {
            return Err(io::Error::from_raw_os_error(libc::EDQUOT));
        }
        self.events.borrow_mut().push(vec!["flush".into()]);
        Ok(())
    }
}

#[test]
fn truncation_delivery_and_io_failures_match_the_log_rows() {
    let rows = array(field(&DOCUMENT, "logs"));
    assert_eq!(rows.len(), 10);
    for row in rows {
        let name = string(field(row, "name"));
        let optional = |key| match field(row, key) {
            Value::Null => "",
            s => string(s),
        };
        let fault = optional("fault");
        let parts = array(field(row, "pieces"));
        let mut blocks = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                if fault == "read" && i == 1 {
                    Err(io::Error::from_raw_os_error(libc::EIO))
                } else {
                    Ok(string(p).as_bytes().to_vec())
                }
            })
            .collect::<Vec<_>>();
        if !fault.is_empty() {
            blocks.push(Ok(b"after failure\n".to_vec()));
        }
        let mut reads = Reads(blocks.into_iter());
        let events = RefCell::default();
        let writer = Writer {
            events: &events,
            fault,
        };
        let mut delivered = Vec::new();
        let (cut, result) = log_console(&mut reads, writer, count(field(row, "bound")), |s| {
            let seen = events.borrow();
            assert_eq!(seen[seen.len() - 2], ["write", s]);
            assert_eq!(seen.last().unwrap(), &["flush"]);
            delivered.push(s.trim_end_matches('\n').to_owned());
        });
        assert_eq!(Value::Bool(cut), *field(row, "truncated"), "{name}");
        let expected_errno = match optional("error") {
            "" => None,
            "read" => Some(libc::EIO),
            "write" => Some(libc::ENOSPC),
            "flush" => Some(libc::EDQUOT),
            _ => panic!("unknown fault"),
        };
        assert_eq!(
            result.map_err(|e| e.raw_os_error()),
            expected_errno.map_or(Ok(()), |n| Err(Some(n))),
            "{name}"
        );
        let expected: Vec<Vec<&str>> = array(field(row, "events"))
            .iter()
            .map(|e| array(e).iter().map(string).collect())
            .collect();
        assert_eq!(events.into_inner(), expected, "{name}");
        assert_eq!(
            delivered,
            array(field(row, "queued"))
                .iter()
                .map(string)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            reads.0.len(),
            usize::from(!fault.is_empty()),
            "the entire stream on success, only reads through the failure otherwise"
        );
    }
}

#[test]
fn short_writes_and_an_interrupted_flush_deliver_one_complete_part() {
    struct Short<'a> {
        bytes: Vec<u8>,
        flushes: &'a std::cell::Cell<usize>,
    }
    impl Write for Short<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes.push(bytes[0]);
            Ok(1)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushes.set(self.flushes.get() + 1);
            if self.flushes.get() == 1 {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        }
    }
    let flushes = std::cell::Cell::new(0);
    let mut log = Short {
        bytes: Vec::new(),
        flushes: &flushes,
    };
    let mut parts = Vec::new();
    let (cut, result) = log_console("水\nb\n".as_bytes(), &mut log, 8, |part| {
        assert_eq!(flushes.get(), parts.len() + 2);
        parts.push(part.to_owned())
    });
    result.unwrap();
    assert!(!cut);
    assert_eq!(log.bytes, "水\nb\n".as_bytes());
    assert_eq!(flushes.get(), 3);
    assert_eq!(parts, ["水\n", "b\n"]);
}
