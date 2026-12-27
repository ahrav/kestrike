//! The marks `restore` reads, through `check_reviewed` and `check_stopped`: each state of a reviewed
//! record, of its abort mark and of `stopped.json`, refused with the controller's sentence, and the
//! values an admitted one returns.

use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use kestrike_tools::gameday::{FILE_LIMIT, Refusal};
use kestrike_tools::host_stop::{
    Departure, Number, Request, check_reviewed, check_stopped, encoded, kept_outside,
    package_placed, read_bytes, steps_tail,
};
use kestrike_tools::json::{Object, Text, Value};
use kestrike_tools::python::hexdigest;

use crate::host_stop_support::{bounded, gd2_mut, json, met, object, scratch, set, value, write};

/// The stop request the marks close.
const STOP: &str = r#"{"instance": "i-h1", "time": 105.0, "identity": "arn:aws:sts::account:assumed-role/gameday-operator/gd2-run"}"#;
fn stop() -> Request {
    Request::checked(&value(STOP), &Text::from("injection/stop.json"))
        .expect("the request is on the layout")
}

/// Restore's start.
const NOW: f64 = 200.0;

/// GD-2's restoration steps in the committed catalog.
fn steps() -> String {
    let mut catalog = met();
    let gd2 = gd2_mut(&mut catalog);
    let Some(Value::Object(restoration)) = gd2.get("restoration") else {
        panic!("GD-2 has its restoration")
    };
    let Some(Value::String(steps)) = restoration.get("steps") else {
        panic!("its steps")
    };
    steps.to_string()
}

fn abort_mark() -> Value {
    let detail = format!(
        "the stop request was sent and answered; the stop was not shown{}",
        steps_tail(&steps())
    );
    let mut abort = value(r#"{"cause": "stop-not-shown", "guardrail": null, "time": 110.25}"#);
    set(&mut abort, &["detail"], Value::String(Text::from(detail)));
    abort
}

/// Where a case puts its record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Outside,
    Inside,
    /// The record stands beside the evidence directory under a name that begins with the directory's.
    Beside,
    /// The record's path names no file.
    NoRecord,
    /// The abort mark's path names no file.
    NoAbort,
}

/// The outcome of `check_reviewed` with the abort mark changed by `abort` and the record by
/// `review`, the record kept at `place`, with the record's digest the outcome must name.
fn reviewed(
    abort: impl Fn(&mut Value),
    review: fn(&mut Value),
    place: Place,
) -> (Result<(String, Number, Departure), Refusal>, String) {
    let scratch = scratch("reviewed");
    let injection = scratch.0.join("evidence/injection");
    std::fs::create_dir_all(&injection).expect("the evidence directory is made");
    let mut mark = abort_mark();
    abort(&mut mark);
    let abort_path = injection.join("abort.json");
    let data = encoded(&mark, &Text::from("abort.json"), FILE_LIMIT).expect("the mark encodes");
    std::fs::write(&abort_path, &data).expect("the mark is written");
    let mut record = value(r#"{"reviewer": "the operator", "time": 150.5}"#);
    set(
        &mut record,
        &["abort_sha256"],
        Value::String(Text::from(hexdigest(&data))),
    );
    set(&mut record, &["steps"], Value::String(Text::from(steps())));
    review(&mut record);
    let path: PathBuf = match place {
        Place::Inside => scratch.0.join("evidence/reviewed.json"),
        Place::Beside => scratch.0.join("evidence-reviewed.json"),
        _ => scratch.0.join("reviewed.json"),
    };
    let raw = json(&record).into_bytes();
    if place != Place::NoRecord {
        std::fs::write(&path, &raw).expect("the record is written");
    }
    if place == Place::NoAbort {
        std::fs::remove_file(&abort_path).expect("the mark goes");
    }
    let found = check_reviewed(
        Some(path.as_path()),
        &abort_path,
        &scratch.0.join("evidence"),
        &steps(),
        Number::from(NOW),
        &stop(),
        FILE_LIMIT,
    );
    (found, hexdigest(&raw))
}

fn same(_: &mut Value) {}

fn detail(abort: &mut Value, change: fn(&str) -> String) {
    let Value::Object(mark) = &*abort else {
        panic!("a mark is an object")
    };
    let Some(Value::String(old)) = mark.get("detail") else {
        panic!("the mark has its detail")
    };
    let new = change(&old.to_string());
    set(abort, &["detail"], Value::String(Text::from(new)));
}

const OTHER: &str =
    "; restoration steps sha256 b5a9bbc6577f2b7290f9d1675004d5caba552ad74256233d6b4b380b73d4378c";

/// The sentence that refuses a detail not ending with a steps digest.
const UNPINNED: &str = "injection/abort.json's detail does not end with the digest of the restoration steps its run \
                        printed, so no review can be compared with it";
/// The sentence that refuses a review of other steps.
const OTHERS: &str = "the reviewed record names steps other than those the aborted run printed: restore compares the \
                      record's steps with the text that run printed behind \"GD-2's restoration steps: \", whose \
                      SHA-256 ends injection/abort.json's detail";
/// The sentence that refuses a guardrail off its cause.
const GUARDRAIL: &str = "injection/abort.json names a guardrail without cause guardrail, or none with it, which the \
                         judge refuses";

type Unreviewable = (&'static str, fn(&mut Value), &'static str);

type Refused = (
    &'static str,
    fn(&mut Value),
    fn(&mut Value),
    Place,
    &'static str,
);

/// A record admitted: its name, the changes of the mark and of the record, its place and the abort's
/// time.
type Admitted = (
    &'static str,
    fn(&mut Value),
    fn(&mut Value),
    Place,
    &'static str,
);

/// The record's `abort_sha256` set to a digest of no abort mark.
fn another_abort(record: &mut Value) {
    set(
        record,
        &["abort_sha256"],
        Value::String(Text::from("0".repeat(64))),
    );
}
/// A `stopped.json` row: its name, the member it changes and its new value, restore's start and the
/// time or the sentence.
type Stopped = (
    &'static str,
    &'static str,
    &'static str,
    f64,
    Result<&'static str, &'static str>,
);

const REFUSED: &[Refused] = &[
    (
        "a review kept inside DIR",
        same,
        same,
        Place::Inside,
        "the reviewed record lies inside the evidence directory, where the judge admits no file outside its \
      layout; keep it outside",
    ),
    (
        "a missing review",
        same,
        same,
        Place::NoRecord,
        "the reviewed record cannot be read: No such file or directory",
    ),
    (
        "a missing abort",
        same,
        same,
        Place::NoAbort,
        "abort.json cannot be read: No such file or directory",
    ),
    (
        "another abort",
        same,
        |r| {
            set(
                r,
                &["abort_sha256"],
                Value::String(Text::from("0".repeat(64))),
            )
        },
        Place::Outside,
        "the reviewed record names another abort",
    ),
    (
        "other steps",
        same,
        |r| set(r, &["steps"], value(r#""restart it""#)),
        Place::Outside,
        OTHERS,
    ),
    (
        "an extra key",
        same,
        |r| set(r, &["note"], value(r#""x""#)),
        Place::Outside,
        "the reviewed record holds the keys ['abort_sha256', 'note', 'reviewer', 'steps', 'time'], not \
      ['abort_sha256', 'reviewer', 'steps', 'time']",
    ),
    (
        "a review dated before the abort",
        same,
        |r| set(r, &["time"], value("110")),
        Place::Outside,
        "the reviewed record is dated before the abort it reviews",
    ),
    (
        "a review dated after restore's start",
        same,
        |r| set(r, &["time"], value("200.5")),
        Place::Outside,
        "the reviewed record is dated 200.5, after restore's start 200.0",
    ),
    (
        "an abort off the layout",
        |a| set(a, &["note"], value(r#""x""#)),
        same,
        Place::Outside,
        "injection/abort.json holds the keys ['cause', 'detail', 'guardrail', 'note', 'time'], not ['cause', \
      'detail', 'guardrail', 'time']",
    ),
    (
        "cause guardrail with no guardrail",
        |a| set(a, &["cause"], value(r#""guardrail""#)),
        same,
        Place::Outside,
        GUARDRAIL,
    ),
    (
        "a guardrail with another cause",
        |a| set(a, &["guardrail"], value(r#""any generation change""#)),
        same,
        Place::Outside,
        GUARDRAIL,
    ),
    (
        "no detail",
        |a| set(a, &["detail"], Value::Null),
        same,
        Place::Outside,
        UNPINNED,
    ),
    (
        "a detail without the digest",
        |a| detail(a, |d| d[..d.len() - 91].to_owned()),
        same,
        Place::Outside,
        UNPINNED,
    ),
    (
        "the digest before the detail's end",
        |a| detail(a, |d| format!("{d} and more")),
        same,
        Place::Outside,
        UNPINNED,
    ),
    (
        "a digest cut short",
        |a| detail(a, |d| d[..d.len() - 1].to_owned()),
        same,
        Place::Outside,
        UNPINNED,
    ),
    (
        "a digest in capitals",
        |a| {
            detail(a, |d| {
                format!("{}{}", &d[..d.len() - 64], d[d.len() - 64..].to_uppercase())
            })
        },
        same,
        Place::Outside,
        UNPINNED,
    ),
    (
        "the digest of other steps",
        |a| detail(a, |d| format!("{}{OTHER}", &d[..d.len() - 91])),
        same,
        Place::Outside,
        OTHERS,
    ),
    (
        "the digest of other steps after the run's",
        |a| detail(a, |d| format!("{d}{OTHER}")),
        same,
        Place::Outside,
        OTHERS,
    ),
    (
        "a cause guardrail with no guardrail and another abort",
        |a| set(a, &["cause"], value(r#""guardrail""#)),
        another_abort,
        Place::Outside,
        GUARDRAIL,
    ),
    (
        "another abort and a detail without the digest",
        |a| detail(a, |d| d[..d.len() - 91].to_owned()),
        another_abort,
        Place::Outside,
        "the reviewed record names another abort",
    ),
    (
        "an abort dated before the stop",
        |a| set(a, &["time"], value("104.5")),
        |r| set(r, &["time"], value("150")),
        Place::Outside,
        "injection/abort.json is dated before the stop it would close",
    ),
    (
        "other steps and an abort dated before the stop",
        |a| set(a, &["time"], value("104.5")),
        |r| set(r, &["steps"], value(r#""restart it""#)),
        Place::Outside,
        OTHERS,
    ),
    (
        "an abort dated before the stop and a review dated before that abort",
        |a| set(a, &["time"], value("104.5")),
        |r| set(r, &["time"], value("104")),
        Place::Outside,
        "injection/abort.json is dated before the stop it would close",
    ),
    (
        "an abort dated before the stop and a review dated after restore's start",
        |a| set(a, &["time"], value("104.5")),
        |r| set(r, &["time"], value("200.5")),
        Place::Outside,
        "injection/abort.json is dated before the stop it would close",
    ),
    (
        "the form's reviewer and an extra key",
        same,
        |r| {
            set(r, &["reviewer"], value(r#""<the reviewer's name>""#));
            set(r, &["note"], value(r#""x""#));
        },
        Place::Outside,
        "the reviewed record holds the keys ['abort_sha256', 'note', 'reviewer', 'steps', 'time'], not \
      ['abort_sha256', 'reviewer', 'steps', 'time']",
    ),
    (
        "the form's reviewer between white space, under an abort off the layout",
        |a| set(a, &["note"], value(r#""x""#)),
        |r| set(r, &["reviewer"], value(r#"" <the reviewer's name>\t""#)),
        Place::Outside,
        "the reviewed record's reviewer is the form's placeholder <the reviewer's name>: fill in the \
      reviewer's name",
    ),
];

const NEEDS: &str = "an abort stands: restore needs --reviewed, the operator's record that GD-2's restoration steps were done";

fn unreviewed(mark: &[u8], catalog: &str) -> (String, String) {
    let scratch = scratch("unreviewed");
    let injection = scratch.0.join("evidence/injection");
    std::fs::create_dir_all(&injection).expect("the evidence directory is made");
    let abort_path = injection.join("abort.json");
    std::fs::write(&abort_path, mark).expect("the mark is written");
    let refusal = check_reviewed(
        None,
        &abort_path,
        &scratch.0.join("evidence"),
        catalog,
        Number::from(NOW),
        &stop(),
        FILE_LIMIT,
    )
    .expect_err("no record is given");
    (refusal.message().to_string(), hexdigest(mark))
}

fn mark_of(steps: &str, change: fn(&mut Value)) -> Vec<u8> {
    let mut mark = abort_mark();
    let tail = steps_tail(steps);
    set(
        &mut mark,
        &["detail"],
        Value::String(Text::from(format!("no stop request was sent{tail}"))),
    );
    change(&mut mark);
    encoded(&mark, &Text::from("abort.json"), FILE_LIMIT).expect("the mark encodes")
}

#[test]
fn without_a_record_the_refusal_ends_with_the_form_of_the_record_this_abort_needs() {
    for steps in [steps(), "say \"start\" \\ then\n \u{b6} wait".to_owned()] {
        let (sentence, digest) = unreviewed(&mark_of(&steps, same), &steps);
        let head = format!(
            "{NEEDS}: a file kept outside the evidence directory that holds, with its reviewer and \
             its time filled in, {{\"abort_sha256\": \"{digest}\", \"steps\": "
        );
        let tail = ", \"reviewer\": \"<the reviewer's name>\", \"time\": <the POSIX second the \
                    steps were done, from the abort's time 110.25 to the start of the restore that \
                    reads this record>}";
        assert!(sentence.starts_with(&head), "{sentence}");
        assert!(sentence.ends_with(tail), "{sentence}");
        let written = &sentence[head.len()..sentence.len() - tail.len()];
        assert_eq!(
            value(written),
            Value::String(Text::from(steps.as_str())),
            "{sentence}"
        );
        assert!(written.is_ascii() && !written.contains('\n'), "{written}");
        let filled = format!(
            "{}, \"reviewer\": \"the operator\", \"time\": 150.5}}",
            &sentence[sentence.find('{').expect("the form opens")..sentence.len() - tail.len()]
        );
        let mut record = Object::new();
        record.insert("abort_sha256", Value::String(Text::from(digest)));
        record.insert("steps", Value::String(Text::from(steps.as_str())));
        record.insert("reviewer", Value::String(Text::from("the operator")));
        record.insert("time", value("150.5"));
        assert_eq!(object(value(&filled)), record, "{filled}");
    }
}

#[test]
fn under_other_steps_in_the_catalog_the_form_asks_for_the_text_the_run_printed() {
    let (sentence, digest) = unreviewed(&mark_of(&steps(), same), "start the instance");
    assert_eq!(
        sentence,
        format!(
            "{NEEDS}: a file kept outside the evidence directory that holds, with its reviewer and \
             its time filled in and its steps copied whole, line breaks included, from the text the \
             aborted run printed, since the catalog holds other steps now, {{\"abort_sha256\": \"{digest}\", \"steps\": <the \
             text that run printed behind \"GD-2's restoration steps: \", as a JSON string>, \
             \"reviewer\": \"<the reviewer's name>\", \"time\": <the POSIX second the steps were \
             done, from the abort's time 110.25 to the start of the restore that reads this \
             record>}}"
        )
    );
}

#[test]
fn without_a_record_a_mark_no_record_can_review_ends_the_sentence_with_its_refusal() {
    let rows: [Unreviewable; 8] = [
        (
            "an abort off the layout",
            |a| set(a, &["note"], value(r#""x""#)),
            "injection/abort.json holds the keys ['cause', 'detail', 'guardrail', 'note', 'time'], not \
             ['cause', 'detail', 'guardrail', 'time']",
        ),
        (
            "cause guardrail with no guardrail",
            |a| set(a, &["cause"], value(r#""guardrail""#)),
            GUARDRAIL,
        ),
        (
            "a guardrail with another cause",
            |a| set(a, &["guardrail"], value(r#""any generation change""#)),
            GUARDRAIL,
        ),
        ("no detail", |a| set(a, &["detail"], Value::Null), UNPINNED),
        (
            "a digest cut short",
            |a| detail(a, |d| d[..d.len() - 1].to_owned()),
            UNPINNED,
        ),
        (
            "an abort dated before the stop",
            |a| set(a, &["time"], value("104.5")),
            "injection/abort.json is dated before the stop it would close",
        ),
        (
            "a digest cut short in an abort dated before the stop",
            |a| {
                detail(a, |d| d[..d.len() - 1].to_owned());
                set(a, &["time"], value("104.5"));
            },
            UNPINNED,
        ),
        (
            "a guardrail with another cause in an abort dated before the stop",
            |a| {
                set(a, &["guardrail"], value(r#""any generation change""#));
                set(a, &["time"], value("104.5"));
            },
            GUARDRAIL,
        ),
    ];
    let none = "; restore prints no form of that record, since ";
    for (name, change, reason) in rows {
        let (sentence, _) = unreviewed(&mark_of(&steps(), change), &steps());
        assert_eq!(sentence, format!("{NEEDS}{none}{reason}"), "{name}");
    }
    let (sentence, _) = unreviewed(b"{", &steps());
    assert_eq!(
        sentence,
        format!("{NEEDS}{none}injection/abort.json is not strict JSON: expected a key at byte 1")
    );
    let scratch = scratch("unreviewed-missing");
    let missing = scratch.0.join("evidence/injection/abort.json");
    let refused = |limit: u64| {
        check_reviewed(
            None,
            &missing,
            &scratch.0.join("evidence"),
            &steps(),
            Number::from(NOW),
            &stop(),
            limit,
        )
        .expect_err("no record is given")
        .message()
        .to_string()
    };
    assert_eq!(
        refused(FILE_LIMIT),
        format!("{NEEDS}{none}abort.json cannot be read: No such file or directory")
    );
    std::fs::create_dir_all(missing.parent().expect("a parent")).expect("injection/ is made");
    std::fs::write(&missing, mark_of(&steps(), same)).expect("the mark is written");
    let over = refused(8);
    let read = read_bytes(&missing, &Text::from("abort.json"), 8).expect_err("past the limit");
    assert_eq!(over, format!("{NEEDS}{none}{}", read.message()));
    assert!(over.contains("8 bytes"), "{over}");
}

/// A review needs the record of the abort that stands: each other record, abort mark or place is
/// refused with its sentence, the first of two faults by the order of the checks; an admitted record
/// returns its digest and the abort's time, of the kind the mark writes it, an integer equal to the
/// stop's float time included, for an abort of cause `guardrail` and for a record beside the
/// evidence directory under a name that begins with the directory's.
#[test]
fn after_an_abort_restore_needs_the_reviewed_record_of_that_abort() {
    for &(name, abort, review, place, sentence) in REFUSED {
        let (found, _) = reviewed(abort, review, place);
        let refusal = found.err().unwrap_or_else(|| panic!("{name} is refused"));
        assert_eq!(*refusal.message(), sentence, "{name}");
    }
    let admitted: [Admitted; 6] = [
        ("admitted", same, same, Place::Outside, "110.25"),
        (
            "an integer abort time equal to the stop's",
            |a| set(a, &["time"], value("105")),
            |r| set(r, &["time"], value("105")),
            Place::Outside,
            "105",
        ),
        (
            "a review at restore's start",
            same,
            |r| set(r, &["time"], value("200")),
            Place::Outside,
            "110.25",
        ),
        (
            "a detail that is the digest alone",
            |a| detail(a, |d| d[d.len() - 91..].to_owned()),
            same,
            Place::Outside,
            "110.25",
        ),
        (
            "an abort of cause guardrail",
            |a| {
                set(a, &["cause"], value(r#""guardrail""#));
                set(a, &["guardrail"], value(r#""any generation change""#));
            },
            same,
            Place::Outside,
            "110.25",
        ),
        (
            "a record beside the evidence directory",
            same,
            same,
            Place::Beside,
            "110.25",
        ),
    ];
    for (name, abort, review, place, time) in admitted {
        let (found, digest) = reviewed(abort, review, place);
        let (sha256, aborted, _) = found.unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(
            (sha256, aborted.to_string()),
            (digest, time.to_owned()),
            "{name}"
        );
    }
}

/// `check_reviewed` returns `Departure::Unsent` or `Departure::Answered` when the abort detail
/// starts with the corresponding `Departure::opening()` followed by `; `. It returns
/// `Departure::Unknown` for every other detail.
#[test]
fn an_admitted_record_returns_the_stop_requests_state_the_aborts_detail_opens_with() {
    let rows = [
        ("no stop request was sent", Departure::Unsent),
        (
            "no stop request was sent; the deadline of 290 s passed",
            Departure::Unsent,
        ),
        (
            "the stop request was sent and answered",
            Departure::Answered,
        ),
        (
            "the stop request was sent and answered; Refusal: no stop request was sent; x",
            Departure::Answered,
        ),
        (
            "a stop request may have left and its outcome is unknown; signal SIGINT",
            Departure::Unknown,
        ),
        (
            "a stop request may have left and its outcome is unknown: ec2 stop-instances gave no \
             answer: refused; the stop was not shown within 60 s: the target reads running",
            Departure::Unknown,
        ),
        ("", Departure::Unknown),
        (
            "no stop request was sent, by the run's count",
            Departure::Unknown,
        ),
        (
            "No stop request was sent; the deadline of 290 s passed",
            Departure::Unknown,
        ),
        (
            " no stop request was sent; the deadline of 290 s passed",
            Departure::Unknown,
        ),
        (
            "the stop was not shown; no stop request was sent; x",
            Departure::Unknown,
        ),
        (
            "the stop request was sent and answered: no stop request was sent; x",
            Departure::Unknown,
        ),
    ];
    for (opening, state) in rows {
        let whole = format!("{opening}{}", steps_tail(&steps()));
        let change = |abort: &mut Value| {
            set(
                abort,
                &["detail"],
                Value::String(Text::from(whole.as_str())),
            );
        };
        let (found, _) = reviewed(change, same, Place::Outside);
        let (_, _, departure) = found.unwrap_or_else(|refusal| panic!("{opening}: {refusal}"));
        assert_eq!(departure, state, "{opening}");
        assert_eq!(departure.left(), state != Departure::Unsent, "{opening}");
    }
}

/// `stopped.json` shows the stop only as a report of the stop's instance, state `stopped`, the
/// request whole and a time from the request's to restore's start; a request time of another kind and
/// one value is the same request.
#[test]
fn restore_refuses_a_stopped_mark_that_does_not_show_the_stop() {
    let no_stop =
        "injection/stopped.json shows no stop of injection/stop.json's request read at or after it";
    let rows: [Stopped; 11] = [
        ("admitted", "time", "108.5", NOW, Ok("108.5")),
        (
            "a read at the request's time, which is restore's start",
            "time",
            "105.0",
            105.0,
            Ok("105.0"),
        ),
        (
            "a request time of another kind and one value",
            "request/time",
            "105",
            NOW,
            Ok("108.5"),
        ),
        (
            "a malformed mark",
            "",
            "",
            NOW,
            Err(
                "injection/stopped.json holds the keys [], not ['instance', 'launch', 'request', 'state', 'time']",
            ),
        ),
        (
            "a report of another request",
            "request/time",
            "104.0",
            NOW,
            Err(no_stop),
        ),
        (
            "a report of another identity",
            "request/identity",
            r#""arn:other""#,
            NOW,
            Err(no_stop),
        ),
        (
            "a report of another state",
            "state",
            r#""stopping""#,
            NOW,
            Err(no_stop),
        ),
        (
            "a report of another instance",
            "instance",
            r#""i-h2""#,
            NOW,
            Err(no_stop),
        ),
        (
            "a report of a request for another instance",
            "request/instance",
            r#""i-h2""#,
            NOW,
            Err(no_stop),
        ),
        (
            "a report read before the request",
            "time",
            "104",
            NOW,
            Err(no_stop),
        ),
        (
            "a report read after restore's start",
            "time",
            "201",
            NOW,
            Err("injection/stopped.json is dated 201, after restore's start 200.0"),
        ),
    ];
    let stop = stop();
    for (name, key, new, now, expected) in rows {
        let scratch = scratch("stopped");
        let mut mark =
            value(r#"{"instance": "i-h1", "state": "stopped", "time": 108.5, "launch": 20}"#);
        set(&mut mark, &["request"], value(STOP));
        if key.is_empty() {
            mark = Value::Object(Object::new());
        } else {
            set(&mut mark, &key.split('/').collect::<Vec<_>>(), value(new));
        }
        let path = write(&scratch, "stopped.json", json(&mark).as_bytes());
        match (
            check_stopped(&path, &stop, Number::from(now), "restore", FILE_LIMIT),
            expected,
        ) {
            (Ok(time), Ok(expected)) => assert_eq!(time.to_string(), expected, "{name}"),
            (Err(refusal), Err(expected)) => assert_eq!(*refusal.message(), expected, "{name}"),
            (got, expected) => panic!("{name}: {got:?} against {expected:?}"),
        }
    }
}

/// A record that reaches the evidence directory through a link is inside it, as is one inside an
/// evidence directory named through a link; a record or an evidence directory whose path is a link
/// loop cannot be resolved, and one whose path holds a NUL byte is refused, the evidence directory's
/// first; a record with a repeated key, a named pipe, a malformed abort mark and an unreadable or malformed
/// `stopped.json` are refused with their sentences, the pipe without waiting for a writer.
#[test]
fn a_review_through_a_link_a_loop_or_a_pipe_or_an_unreadable_mark_is_refused() {
    use std::os::unix::fs::symlink;
    let scratch = scratch("review-links");
    let evidence = scratch.0.join("evidence");
    let injection = evidence.join("injection");
    std::fs::create_dir_all(&injection).expect("the evidence directory is made");
    let data = encoded(&abort_mark(), &Text::from("abort.json"), FILE_LIMIT).expect("encodes");
    let abort_path = injection.join("abort.json");
    std::fs::write(&abort_path, &data).expect("the mark is written");
    let mut record = value(r#"{"reviewer": "the operator", "time": 150.5}"#);
    set(
        &mut record,
        &["abort_sha256"],
        Value::String(Text::from(hexdigest(&data))),
    );
    set(&mut record, &["steps"], Value::String(Text::from(steps())));
    let inside = evidence.join("reviewed.json");
    std::fs::write(&inside, json(&record)).expect("the record is written");
    let outside = scratch.0.join("reviewed.json");
    symlink(&inside, &outside).expect("the link is made");
    let linked_evidence = scratch.0.join("linked");
    symlink(&evidence, &linked_evidence).expect("the link is made");
    let kept = scratch.0.join("kept");
    std::fs::create_dir(&kept).expect("the directory is made");
    std::fs::write(kept.join("reviewed.json"), json(&record)).expect("the record is written");
    symlink(&kept, evidence.join("out")).expect("the link is made");
    let loop_a = scratch.0.join("loop-a");
    symlink(scratch.0.join("loop-b"), &loop_a).expect("the link is made");
    symlink(&loop_a, scratch.0.join("loop-b")).expect("the link is made");
    let repeated = write(
        &scratch,
        "repeated.json",
        br#"{"reviewer": "a", "reviewer": "b"}"#,
    );
    let pipe = scratch.0.join("pipe.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .is_ok_and(|status| status.success()),
        "the pipe is made"
    );
    let within = "the reviewed record lies inside the evidence directory, where the judge admits no file \
                  outside its layout; keep it outside";
    let away = write(&scratch, "away.json", json(&record).as_bytes());
    let with_nul = |path: &std::path::Path| {
        let mut bytes = path.as_os_str().as_bytes().to_vec();
        bytes.extend_from_slice(b"\0x");
        PathBuf::from(std::ffi::OsStr::from_bytes(&bytes))
    };
    let nul = "has a path no file can have: file name contained an unexpected NUL byte";
    let rows: [(&str, PathBuf, PathBuf, String); 9] = [
        (
            "a record linked into the evidence directory",
            outside.clone(),
            evidence.clone(),
            within.to_owned(),
        ),
        (
            "a record named through a link inside the evidence directory that leads out of it",
            evidence.join("out/reviewed.json"),
            evidence.clone(),
            within.to_owned(),
        ),
        (
            "an evidence directory named through a link",
            inside.clone(),
            linked_evidence.clone(),
            within.to_owned(),
        ),
        (
            "a record whose path is a link loop",
            loop_a.clone(),
            evidence.clone(),
            "the reviewed record cannot be resolved: symlink loop from ".to_owned(),
        ),
        (
            "an evidence directory whose path is a link loop",
            away.clone(),
            loop_a.clone(),
            "the evidence directory cannot be resolved: symlink loop from ".to_owned(),
        ),
        (
            "an evidence directory whose path holds a NUL byte",
            away.clone(),
            with_nul(&evidence),
            format!("the evidence directory {nul}"),
        ),
        (
            "a record whose path holds a NUL byte",
            with_nul(&away),
            evidence.clone(),
            format!("the reviewed record {nul}"),
        ),
        (
            "a repeated key",
            repeated.clone(),
            evidence.clone(),
            "the reviewed record is not strict JSON: an object repeats a key".to_owned(),
        ),
        (
            "a named pipe",
            pipe.clone(),
            evidence.clone(),
            "the reviewed record is no regular file".to_owned(),
        ),
    ];
    for (name, path, root, sentence) in rows {
        let abort_path = abort_path.clone();
        let refusal = bounded(name, move || {
            let found = check_reviewed(
                Some(&path),
                &abort_path,
                &root,
                &steps(),
                Number::from(NOW),
                &stop(),
                FILE_LIMIT,
            );
            found.expect_err(name).message().to_string()
        });
        assert!(refusal.starts_with(&sentence), "{name}: {refusal}");
        assert!(
            name.contains("loop") || refusal == sentence,
            "{name}: {refusal}"
        );
    }
    std::fs::write(&abort_path, b"{").expect("the mark is rewritten");
    let refusal = check_reviewed(
        Some(&away),
        &abort_path,
        &evidence,
        &steps(),
        Number::from(NOW),
        &stop(),
        FILE_LIMIT,
    )
    .expect_err("a malformed abort mark");
    assert_eq!(
        *refusal.message(),
        "injection/abort.json is not strict JSON: expected a key at byte 1"
    );
    let stopped = injection.join("stopped.json");
    let refusal = check_stopped(&stopped, &stop(), Number::from(NOW), "restore", FILE_LIMIT)
        .expect_err("no mark");
    assert_eq!(
        *refusal.message(),
        "injection/stopped.json cannot be read: No such file or directory"
    );
    std::fs::write(&stopped, b"not json").expect("the mark is written");
    let refusal = check_stopped(&stopped, &stop(), Number::from(NOW), "restore", FILE_LIMIT)
        .expect_err("no JSON");
    assert_eq!(
        *refusal.message(),
        "injection/stopped.json is not strict JSON: expected a value at byte 0"
    );
}

#[test]
fn an_evidence_directory_named_through_a_link_is_compared_in_both_of_its_spellings() {
    use std::os::unix::fs::symlink;
    let scratch = scratch("two-spellings");
    let resolved = scratch.0.join("evidence");
    std::fs::create_dir(&resolved).expect("the evidence directory is made");
    symlink(&scratch.0, scratch.0.join("through")).expect("the link is made");
    let named = scratch.0.join("through/evidence");
    std::fs::write(resolved.join("package.json"), b"{}").expect("the copy is written");
    symlink("package.json", resolved.join("again.json")).expect("the link is made");
    let away = write(&scratch, "away.json", b"{}");
    symlink(&away, resolved.join("out.json")).expect("the link is made");
    let inside = " lies inside the evidence directory, where the judge admits no file outside its \
                  layout; keep it outside";
    let through = " is named by a path that leads through an entry of the evidence directory, \
                   where the judge admits no entry outside its layout; name it by a path that \
                   stays outside, and remove that entry where the judge's layout does not hold it";
    std::fs::create_dir(resolved.join("kept")).expect("the entry is made");
    symlink(&resolved, scratch.0.join("alias")).expect("the link is made");
    for top in [&resolved, &named] {
        let refusal = kept_outside(&named, &[(&top.join("out.json"), "the record")])
            .expect_err("a link inside the directory that leads out of it");
        assert_eq!(*refusal.message(), format!("the record{inside}").as_str());
        let refusal = package_placed(&named, &top.join("again.json"))
            .expect_err("a link inside the directory that leads to its copy");
        assert_eq!(*refusal.message(), format!("the package{inside}").as_str());
        package_placed(&named, &top.join("package.json")).expect("the directory's copy");
        let out = top.join("kept/../../away.json");
        let refusal = kept_outside(&named, &[(&out, "the record")])
            .expect_err("a path through an entry of the directory and out of it");
        assert_eq!(*refusal.message(), format!("the record{through}").as_str());
        for back in ["kept/../package.json", "kept/../../alias/package.json"] {
            let refusal = package_placed(&named, &top.join(back))
                .expect_err("a path through an entry of the directory to its copy");
            assert_eq!(
                *refusal.message(),
                format!("the package{inside}").as_str(),
                "{back}"
            );
        }
    }
    kept_outside(&named, &[(&away, "the record")]).expect("a file outside");
    package_placed(&named, &scratch.0.join("alias/package.json"))
        .expect("a link outside the directory that leads to its copy");
}

#[test]
fn a_path_longer_than_the_system_opens_is_refused_ahead_of_the_prefix_walk() {
    let scratch = scratch("long-paths");
    let evidence = scratch.0.join("evidence");
    std::fs::create_dir_all(evidence.join("kept")).expect("the directories are made");
    std::fs::write(evidence.join("package.json"), b"{}").expect("the copy is written");
    let away = write(&scratch, "away.json", b"{}");
    let padded = |path: &std::path::Path, length: usize| {
        let name = path.to_str().expect("a case's path is UTF-8");
        let filler = length - name.len();
        let steps = "./".repeat(filler / 2) + &"/".repeat(filler % 2);
        PathBuf::from(format!("/{steps}{}", &name[1..]))
    };
    let longest = padded(&away, 4095);
    assert_eq!(longest.as_os_str().len(), 4095);
    std::fs::read(&longest).expect("the system opens a path of 4095 bytes");
    kept_outside(&evidence, &[(&longest, "the record")]).expect("a path of 4095 bytes");
    let long = padded(&away, 4096);
    std::fs::read(&long).expect_err("the system opens no path of 4096 bytes");
    let refused = |what: &str| {
        format!(
            "{what} has a path of 4096 bytes, and the system opens a path of at most 4095 bytes"
        )
    };
    for what in ["the operator file", "the snapshot", "the reviewed record"] {
        let refusal = kept_outside(&evidence, &[(&long, what)]).expect_err("a path of 4096 bytes");
        assert_eq!(*refusal.message(), refused(what).as_str());
    }
    let refusal = package_placed(&evidence, &long).expect_err("a path of 4096 bytes");
    assert_eq!(*refusal.message(), refused("the package").as_str());
    let through = padded(&evidence.join("kept/../../away.json"), 4096);
    let refusal = kept_outside(&evidence, &[(&through, "the record")])
        .expect_err("a path of 4096 bytes through an entry of the directory");
    assert_eq!(*refusal.message(), refused("the record").as_str());
}

/// The end of an abort's detail is the SHA-256 of the steps' UTF-8 bytes, outer white space and a
/// non-ASCII character included, against digests that `sha256sum` printed for those bytes.
#[test]
fn the_steps_digest_is_the_sha256_of_the_steps_bytes() {
    let rows = [
        (
            " a \u{b6} step\n",
            "; restoration steps sha256 6438afa24593cef26d31f7e3301903b58a1dac0cb47eacd82960a5a9aa089dfa",
        ),
        (
            "",
            "; restoration steps sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
    ];
    for (steps, tail) in rows {
        assert_eq!(steps_tail(steps), tail, "{steps:?}");
    }
}

/// A stop request off the judge's request schema is refused when it is checked, with the sentence of
/// the schema check under the name it is given.
#[test]
fn a_stop_request_off_the_schema_is_refused() {
    let rows = [
        (
            r#"{"instance": "i-h1", "time": 105.0}"#,
            "injection/stop.json holds the keys ['instance', 'time'], not ['identity', 'instance', 'time']",
        ),
        (
            r#"{"instance": "i-h1", "time": "105", "identity": "x"}"#,
            "injection/stop.json time is no time of the layout: '105'",
        ),
    ];
    for (request, sentence) in rows {
        let refusal = Request::checked(&value(request), &Text::from("injection/stop.json"))
            .expect_err(request);
        assert_eq!(*refusal.message(), sentence, "{request}");
    }
}
