//! `gate` rejects `--base` before checking `RESULTS` and rejects unsupported events before decoding it.

use super::{run, test_support::execute};
use crate::heap::limited;
use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{self, Write};

#[test]
fn a_base_with_another_command_is_an_argument_error() {
    let args = ["gate", "--event", "push", "--base", "main"];
    let (_, body, _) = execute(&args[..3], None);
    assert!(body.contains("KeyError"));
    let (code, out, err) = execute(&args, None);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    assert!(err.ends_with("error: --base names the commit admit compares the catalog with\n"));
}

#[test]
fn admit_receipt_credit_and_aggregate_are_invalid_gate_commands() {
    for word in ["admit", "receipt", "credit", "aggregate"] {
        let (code, _, err) = execute(&[word], Some(b"{}"));
        assert_eq!(code, 2);
        assert!(err.ends_with(&format!(
            "error: argument command: invalid choice: '{word}' (choose from 'gate')\n"
        )));
    }
}

#[test]
fn unset_results_precede_event_checks_and_event_checks_precede_decoding() {
    for args in [
        vec!["gate"],
        vec!["gate", "--event", "merge_group"],
        vec!["gate", "--event", "pull_request"],
        vec!["gate", "--event", "push"],
    ] {
        let (code, out, _) = execute(&args, None);
        assert_eq!(code, 2);
        assert!(out.contains("KeyError: 'RESULTS'"));
        let (code, out, err) = execute(&args, Some(b"\xff"));
        if args.last() == Some(&"push") {
            assert_eq!(code, 2);
            assert!(out.contains("UnicodeDecodeError"));
        } else {
            assert_eq!(code, 1);
            assert!(err.contains("unsupported-event"));
        }
    }
}

#[test]
fn the_python_3_9_25_nesting_limit_counts_containers_only_before_syntax_errors() {
    let args = ["gate", "--event", "push"];
    for (raw, code, reason) in [
        ("[".repeat(994) + "?", 1, "nesting reaches 994 at byte 993"),
        ("[".repeat(993) + "?", 2, "JSONDecodeError"),
        ("?".to_owned() + &"[".repeat(994), 2, "JSONDecodeError"),
        (
            format!(r#"{{"x":"\"{}"}}"#, "[".repeat(994)),
            1,
            "lane-result",
        ),
    ] {
        let (actual, out, err) = execute(&args, Some(raw.as_bytes()));
        assert_eq!(actual, code);
        assert!((out + &err).contains(reason));
    }
}

#[test]
fn a_failed_reader_reservation_ends_the_judgment_with_one_line() {
    let raw = format!("\"{}\"", "a".repeat(65536));
    let go = || execute(&["gate", "--event", "push"], Some(raw.as_bytes()));
    let (code, out, err) = limited(8192, go);
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert_eq!(err.lines().count(), 1);
    assert!(err.contains("more bytes do not fit in memory"));
    let (code, out, _) = go();
    assert_eq!(code, 2);
    assert!(out.contains("AttributeError"));
}

#[test]
fn diagnostics_precede_the_whole_document_on_a_shared_destination() {
    struct OneByte<'a>(&'a RefCell<Vec<u8>>);
    impl Write for OneByte<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend(bytes.first());
            Ok(usize::from(!bytes.is_empty()))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (code, doc, lines) = execute(&["gate"], Some(b"{}"));
    let joined = RefCell::new(vec![]);
    assert_eq!(
        run(
            &[OsString::from("gate")],
            Some(b"{}"),
            &mut OneByte(&joined),
            &mut OneByte(&joined)
        ),
        code
    );
    assert_eq!(joined.into_inner(), (lines + &doc).as_bytes());
}

#[test]
fn a_partial_write_on_either_stream_still_delivers_the_other_stream() {
    let (normal, doc, lines) = execute(&["gate"], Some(b"{}"));
    assert_eq!(normal, 1);
    let args = [OsString::from("gate")];
    let mut first = [0; 1];
    let mut other = vec![];
    assert_eq!(
        run(&args, Some(b"{}"), &mut first.as_mut_slice(), &mut other),
        120
    );
    assert_eq!(first, doc.as_bytes()[..1]);
    assert_eq!(other, lines.as_bytes());
    other.clear();
    assert_eq!(
        run(&args, Some(b"{}"), &mut other, &mut first.as_mut_slice()),
        120
    );
    assert_eq!(first, lines.as_bytes()[..1]);
    assert_eq!(other, doc.as_bytes());
}
