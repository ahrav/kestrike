//! `gate` rejects `--base` before checking `RESULTS` and rejects unsupported events before decoding it.

use super::entry::delivered;
use super::{run, test_support::execute};
use crate::environ::Environ;
use crate::heap::limited;
use crate::paths::tests::Scratch;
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
fn a_word_outside_the_six_commands_is_an_invalid_choice() {
    for line in [
        &["merge"][..],
        &["--event", "push", "merge"],
        &["--read-only", "merge", "--help"],
        &["--event", "push", "--", "merge"],
    ] {
        let (code, out, err) = execute(line, Some(b"{}"));
        assert_eq!((code, out.as_str()), (2, ""), "{line:?}");
        assert!(
            err.ends_with(
                "error: argument command: invalid choice: 'merge' (choose from 'admit', 'receipt', 'credit', 'aggregate', 'gate', 'row')\n"
            ),
            "{err}"
        );
    }
}

#[test]
fn each_command_refuses_the_arguments_it_lacks_before_it_reads_a_file() {
    let aggregate = "aggregate needs --lanes and --event, one of ['pull_request', 'push', 'schedule', 'workflow_dispatch']";
    let identity = "aggregate needs the expected --revision, --run and --run-attempt";
    for (line, error) in [
        (&["aggregate"][..], aggregate),
        (
            &["aggregate", "--lanes", "l", "--event", "merge_group"],
            aggregate,
        ),
        (&["aggregate", "--event", "push"], aggregate),
        (&["aggregate", "--lanes", "l", "--event", "push"], identity),
        (
            &[
                "aggregate",
                "--lanes",
                "l",
                "--event",
                "push",
                "--revision",
                "r",
                "--run",
                "1",
                "--run-attempt",
                "",
            ],
            identity,
        ),
        (
            &["credit", "--evidence", "e"],
            "credit needs --job and --evidence",
        ),
        (
            &["receipt", "--job", "miri"],
            "receipt needs --job and --evidence",
        ),
        (
            &["credit", "--job", "kani", "--evidence", "e"],
            "the kani job needs --module",
        ),
        (&["admit", "--job", "loom"], "the loom job needs --module"),
        (
            &["receipt", "--job", "genmc", "--evidence", "e"],
            "the genmc job needs --module",
        ),
        (&["admit", "--job", "tlc"], "the tlc job needs --module"),
        (
            &["credit", "--job", "loom", "--evidence", "e", "--base", "b"],
            "--base names the commit admit compares the catalog with",
        ),
    ] {
        let (code, out, err) = execute(line, None);
        assert_eq!((code, out.as_str()), (2, ""), "{line:?}");
        assert!(
            err.ends_with(&format!("error: {error}\n")),
            "{line:?}: {err}"
        );
    }
    let top = Scratch::new("entry-credit");
    let args = [
        "credit",
        "--job",
        "miri",
        "--evidence",
        "e",
        "--module",
        "m",
    ]
    .map(OsString::from);
    let (mut out, mut err) = (vec![], vec![]);
    let code = delivered(&top.0, &args, (&Environ::new(), None), &mut out, &mut err);
    assert_ne!((code, out.as_slice()), (2, &b""[..]));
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
fn shallow_siblings_close_their_arrays_and_objects() {
    for item in ["[]", "{}"] {
        let raw = format!("[{}{}]", format!("{item},").repeat(995), item);
        let (code, out, err) = execute(&["gate", "--event", "push"], Some(raw.as_bytes()));
        assert_eq!(code, 2);
        assert!(out.contains("AttributeError: 'list' object has no attribute 'items'"));
        assert_eq!(err, "");
    }
}

#[test]
fn brackets_and_backslashes_in_strings_leave_the_depth_unchanged() {
    for first in [r#""]}""#, r#""\\""#] {
        let raw = format!("[{first},{}{}]", "[".repeat(993), "]".repeat(993));
        let (code, out, err) = execute(&["gate", "--event", "push"], Some(raw.as_bytes()));
        assert_eq!((code, out), (1, String::new()));
        assert!(err.contains("nesting reaches 994"));
    }
}

#[test]
fn a_deep_constant_counts_only_as_a_complete_value_at_the_reader_position() {
    let args = ["gate", "--event", "push"];
    for token in ["NaN", "Infinity", "-Infinity"] {
        let start = "[".repeat(993);
        let go = |middle: &str| {
            execute(
                &args,
                Some(format!("{start}{middle}{}", "]".repeat(993)).as_bytes()),
            )
        };
        for (value, why) in [
            (format!("?{token}"), "expected a value at byte 993"),
            (format!("0 {token}"), "expected ',' or ']' at byte 995"),
            (
                token[..token.len() - 1].to_owned(),
                if token.starts_with('-') {
                    "expected a digit at byte 994"
                } else {
                    "expected a value at byte 993"
                },
            ),
        ] {
            let (code, out, err) = go(&value);
            assert_eq!(code, 2);
            assert!(out.contains(why), "{out}");
            assert_eq!(err, "");
        }
        let (code, out, err) = go(token);
        assert_eq!(
            (code, out, err),
            (
                1,
                String::new(),
                "verify-receipts: nesting reaches 994 at byte 993\n".into()
            )
        );
    }
}

#[test]
fn the_nesting_limit_precedes_a_later_reservation() {
    let tail = format!("\"{}\"", "a".repeat(1 << 20));
    for (depth, diagnostic) in [
        (993, "1048576 more bytes do not fit in memory"),
        (994, "nesting reaches 994 at byte 993"),
    ] {
        let raw = format!("{}{tail}{}", "[".repeat(depth), "]".repeat(depth));
        let (code, out, err) = limited(512 << 10, || {
            execute(&["gate", "--event", "push"], Some(raw.as_bytes()))
        });
        assert_eq!((code, out), (1, String::new()));
        assert!(err.contains(diagnostic), "{err}");
    }
}

#[test]
fn validation_precedes_the_depth_refusal() {
    for mut bytes in [
        "[".repeat(994).into_bytes(),
        ("[".repeat(993) + "NaN").into_bytes(),
    ] {
        let at = bytes.len();
        bytes.push(0xff);
        let (code, out, err) = execute(&["gate", "--event", "push"], Some(&bytes));
        assert_eq!((code, err.as_str()), (2, ""));
        assert!(out.contains(&format!(
            "UnicodeDecodeError: invalid utf-8 sequence of 1 bytes from index {at}"
        )));
    }
    for (raw, why) in [
        (
            format!("{}-1{}", "[".repeat(993), "]".repeat(993)),
            "AttributeError: 'list' object has no attribute 'items'",
        ),
        (
            "[".repeat(992) + "{[",
            "JSONDecodeError: expected a key at byte 993",
        ),
    ] {
        let (code, out, err) = execute(&["gate", "--event", "push"], Some(raw.as_bytes()));
        assert_eq!((code, err.as_str()), (2, ""));
        assert!(out.contains(why), "{out}");
    }
    let raw = format!("[\"{}\",{}", "a".repeat(1 << 20), "[".repeat(993));
    let (code, out, err) = limited(512 << 10, || {
        execute(&["gate", "--event", "push"], Some(raw.as_bytes()))
    });
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.contains("1048576 more bytes do not fit in memory"),
        "{err}"
    );
}

#[test]
fn a_forbidden_constant_precedes_growing_its_parent() {
    use crate::json::{Text, Value};
    let count = 16384;
    for (prefix, limit) in [
        (
            "[".repeat(993) + &"0,".repeat(count),
            count * size_of::<Value>(),
        ),
        (
            format!(
                "{}{{{}\"next\":",
                "[".repeat(992),
                (0..count)
                    .map(|n| format!("\"{n}\":0,"))
                    .collect::<String>()
            ),
            2 * count * size_of::<(Text, Value)>() - 1,
        ),
    ] {
        for token in ["0", "NaN", "Infinity", "-Infinity"] {
            let raw = format!("{prefix}{token}");
            let (code, out, err) = limited(limit, || {
                execute(&["gate", "--event", "push"], Some(raw.as_bytes()))
            });
            assert_eq!((code, out.as_str()), (1, ""));
            if token == "0" {
                assert!(err.contains("more bytes do not fit in memory"), "{err}");
            } else {
                assert_eq!(
                    err,
                    format!(
                        "verify-receipts: nesting reaches 994 at byte {}\n",
                        prefix.len()
                    )
                );
            }
        }
    }
}

#[test]
fn pending_and_unselected_lanes_end_the_judgment_on_container_results() {
    for job in ["barriers", "loom"] {
        let raw = format!(r#"{{"{job}":{{"result":[]}}}}"#);
        let (code, out, err) = execute(&["gate", "--event", "push"], Some(raw.as_bytes()));
        assert_eq!(
            (code, out, err),
            (
                1,
                String::new(),
                "verify-receipts: unhashable result of type 'list'\n".into()
            )
        );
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
