use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Named, Outcome, Unbased};
use crate::config::{self, Target};
use crate::file::FileError;
use crate::fixture::Scratch;

/// The rename publishes the complete `state/status.json` atomically.
pub(crate) fn published(scratch: &Scratch, text: &str) -> PathBuf {
    let state = scratch.path().join("state");
    match fs::DirBuilder::new().mode(0o700).create(&state) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => panic!("{error}"),
        _ => {}
    }
    let (staged, path) = (state.join(".status.json.case"), state.join("status.json"));
    let _ = fs::remove_file(&staged);
    let mut options = fs::OpenOptions::new();
    let mut file = (options.write(true).create_new(true).mode(0o600))
        .open(&staged)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
    fs::rename(&staged, &path).unwrap();
    path
}

pub(crate) fn document(
    scratch: &Scratch,
    read: &Value,
    held: &Value,
    observed_at_us: u64,
) -> Value {
    json!({
        "format": 14, "zone": 1, "tick": 9, "observed_at_us": observed_at_us,
        "run": { "invocation": null, "directory": scratch.path().join("directory.json") },
        "directory_version": null, "directory_read": read, "directory_held": held,
    })
}

fn sha256(path: &Path) -> String {
    kestrike_aws::sha256_hex(&fs::read(path).unwrap())
}

/// The fixture models a loop that still holds the directory described by `copy`. The fixture sets
/// `observed_at_us` from the wall clock.
pub(crate) fn refusing(scratch: &Scratch, copy: &Path) -> PathBuf {
    let configured = scratch.path().join("directory.json");
    let mode = fs::metadata(&configured).unwrap().permissions().mode();
    let read = match mode & 0o077 {
        0 => json!({
            "outcome": "refused", "succession": "Reassigned(Host(11))", "sha256": sha256(&configured),
        }),
        _ => json!({ "outcome": "refused", "check": "Shared", "sha256": null }),
    };
    let listing: Value = serde_json::from_slice(&fs::read(copy).unwrap()).unwrap();
    let held = json!({ "version": listing["version"], "sha256": sha256(copy) });
    let text = document(scratch, &read, &held, crate::run::wall_us()).to_string();
    published(scratch, &text)
}

const HELD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const STANDS: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTHER: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
/// The fixture uses the loop's default 10 s tick period.
const PERIOD_US: u64 = 10_000_000;
const NOW_US: u64 = 1_800_000_000_000_000;

fn target(scratch: &Scratch) -> Target {
    config::target(&scratch.config(|_| {})).unwrap()
}

fn refused(sha256: Option<&str>) -> Value {
    json!({ "outcome": "refused", "succession": "Unretired(Host(12))", "sha256": sha256 })
}

fn held(sha256: &str) -> Value {
    json!({ "version": 5, "sha256": sha256 })
}

/// A negative `age_us` places `observed_at_us` after the evaluation time `NOW_US`.
fn taken(
    read: &Value,
    loop_holds: &Value,
    age_us: i64,
    stands: Option<&str>,
) -> Result<(), Unbased> {
    let scratch = Scratch::new("base-takes");
    let target = target(&scratch);
    let observed_at_us = NOW_US.checked_add_signed(-age_us).unwrap();
    published(
        &scratch,
        &document(&scratch, read, loop_holds, observed_at_us).to_string(),
    );
    let named = Named {
        prior: Path::new("/kept"),
        sha256: HELD,
        stands,
    };
    super::read(&target)?.takes(&named, &target, NOW_US)
}

#[test]
fn a_copy_is_taken_under_a_refusal_of_the_standing_bytes_by_a_loop_that_holds_it_inside_three_periods()
 {
    let bound_us = 3 * i64::try_from(PERIOD_US).unwrap();
    for age_us in [0, 1, bound_us] {
        let taken = taken(&refused(Some(STANDS)), &held(HELD), age_us, Some(STANDS));
        assert!(taken.is_ok(), "{age_us}: {taken:?}");
    }
    let ahead_of_the_read = json!({ "outcome": "refused", "check": "Shared", "sha256": null });
    let taken = taken(&ahead_of_the_read, &held(HELD), 0, None);
    assert!(taken.is_ok(), "{taken:?}");
}

#[test]
fn a_document_more_than_three_periods_behind_the_reading_or_ahead_of_it_is_late() {
    let bound_us = 3 * i64::try_from(PERIOD_US).unwrap();
    for age_us in [bound_us + 1, 86_400_000_000, -1] {
        let late = taken(&refused(Some(STANDS)), &held(HELD), age_us, Some(STANDS)).unwrap_err();
        let observed = NOW_US.checked_add_signed(-age_us).unwrap();
        assert!(
            matches!(
                &late,
                Unbased::Late { observed_at_us, now_us: NOW_US, bound_us: 30_000_000, .. }
                    if *observed_at_us == observed
            ),
            "{age_us}: {late}"
        );
        let line = late.to_string();
        let ends = format!(
            "is late: its tick started at {observed} us on the wall clock, this reading is at {NOW_US} us, and a \
             document counts for 3 tick periods (30000000 us) behind its tick's start"
        );
        assert!(line.ends_with(&ends), "{line}");
    }
}

#[test]
fn a_document_that_reads_no_refusal_or_whose_loop_holds_other_bytes_is_refused_with_both() {
    let admitted = json!({ "outcome": "admitted", "version": 5 });
    let unread = json!({ "outcome": "unread", "kind": "NotFound" });
    let rows = [
        (admitted, held(HELD), Outcome::Admitted, Some(HELD)),
        (unread, held(HELD), Outcome::Unread, Some(HELD)),
        (Value::Null, held(HELD), Outcome::Unstated, Some(HELD)),
        (
            refused(Some(STANDS)),
            held(OTHER),
            Outcome::Refused,
            Some(OTHER),
        ),
        (refused(Some(STANDS)), Value::Null, Outcome::Refused, None),
    ];
    for (read, loop_holds, outcome, digest) in rows {
        let unheld = taken(&read, &loop_holds, 0, Some(STANDS)).unwrap_err();
        let Unbased::Unheld {
            outcome: stated,
            held,
            sha256,
            ..
        } = &unheld
        else {
            panic!("{read}: {unheld}");
        };
        assert_eq!(*stated, outcome, "{read}");
        let held = held
            .as_ref()
            .map(|(version, held)| (*version, held.as_str()));
        assert_eq!(held, digest.map(|digest| (5, digest)), "{read}");
        assert_eq!(sha256, HELD);
    }
    let older = taken(&refused(Some(STANDS)), &held(OTHER), 0, Some(STANDS)).unwrap_err();
    let ends = format!(
        "reads `refused` and its loop holds version 5, SHA-256 {OTHER}; the bytes of /kept have SHA-256 {HELD}"
    );
    assert!(older.to_string().ends_with(&ends), "{older}");
    let healthy = json!({ "outcome": "admitted", "version": 5 });
    let healthy = taken(&healthy, &held(OTHER), 0, Some(STANDS)).unwrap_err();
    let ends = format!(
        "reads `admitted` and its loop holds version 5, SHA-256 {OTHER}; the bytes of /kept have SHA-256 {HELD}"
    );
    assert!(healthy.to_string().ends_with(&ends), "{healthy}");
}

#[test]
fn a_refusal_of_other_bytes_than_the_ones_at_the_directory_file_is_refused_with_both() {
    let rows = [
        (Some(OTHER), Some(STANDS)),
        (None, Some(STANDS)),
        (Some(OTHER), None),
    ];
    for (read, stands) in rows {
        let standing = taken(&refused(read), &held(HELD), 0, stands).unwrap_err();
        assert!(
            matches!(
                &standing,
                Unbased::Standing { read: stated, stands: stood, .. }
                    if stated.as_deref() == read && stood.as_deref() == stands
            ),
            "{standing}"
        );
    }
    let line = taken(&refused(Some(OTHER)), &held(HELD), 0, Some(STANDS)).unwrap_err();
    let names = format!("refused bytes of SHA-256 {OTHER}, and ");
    assert!(line.to_string().contains(&names), "{line}");
    let stands = format!("directory.json holds bytes of SHA-256 {STANDS}; ");
    assert!(line.to_string().contains(&stands), "{line}");
}

#[test]
fn a_file_that_is_no_format_14_document_of_this_zone_and_directory_file_is_refused_by_what_it_lacks()
 {
    let scratch = Scratch::new("base-read");
    let target = target(&scratch);
    let absent = super::read(&target).unwrap_err();
    let path = scratch.path().join("state").join("status.json");
    assert!(
        matches!(&absent, Unbased::Absent(named) if *named == path),
        "{absent}"
    );
    let edited = |edit: &dyn Fn(&mut Value)| {
        let mut document = document(&scratch, &refused(Some(STANDS)), &held(HELD), NOW_US);
        edit(&mut document);
        published(&scratch, &document.to_string());
        super::read(&target)
    };
    let read = edited(&|_| {}).unwrap();
    assert_eq!(read.outcome, Outcome::Refused);
    assert_eq!(read.read.as_deref(), Some(STANDS));
    assert_eq!(read.held, Some((5, HELD.to_owned())));
    assert_eq!(read.observed_at_us, NOW_US);
    for format in [13, 15] {
        let other = edited(&|document| document["format"] = json!(format)).unwrap_err();
        let ends = format!(
            "is of format {format}, and this build reads format 14 to 14: a document states what its loop holds \
             from format 14 on"
        );
        assert!(
            matches!(&other, Unbased::Format(_, read) if *read == format),
            "{other}"
        );
        assert!(other.to_string().ends_with(&ends), "{other}");
    }
    let foreign = edited(&|document| document["zone"] = json!(2)).unwrap_err();
    assert!(
        matches!(
            foreign,
            Unbased::Zone {
                read: 2,
                config: 1,
                ..
            }
        ),
        "{foreign}"
    );
    for other in [json!("/etc/kestrike/other.json"), Value::Null] {
        let elsewhere = edited(&|document| document["run"]["directory"] = other.clone());
        let elsewhere = elsewhere.unwrap_err();
        assert!(
            matches!(elsewhere, Unbased::Directory { .. }),
            "{elsewhere}"
        );
    }
    let planted = "A TEXT OF THE FILE";
    let members = [
        "/directory_read/sha256",
        "/directory_held/sha256",
        "/directory_read/outcome",
        "/directory_held",
        "/observed_at_us",
    ];
    for member in members {
        let shape = edited(&|document| *document.pointer_mut(member).unwrap() = json!(planted));
        let shape = shape.unwrap_err();
        let line = shape.to_string();
        assert!(matches!(shape, Unbased::Shape(..)), "{member}: {line}");
        assert!(!line.contains(planted), "{member}: {line}");
    }
    let upper = HELD.to_uppercase();
    let shape = edited(&|document| document["directory_held"]["sha256"] = json!(upper));
    assert!(matches!(shape, Err(Unbased::Shape(..))), "{shape:?}");
    edited(&|_| {}).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let shared = super::read(&target).unwrap_err();
    assert!(
        matches!(shared, Unbased::Unread(_, FileError::Shared)),
        "{shared}"
    );
}

/// Each document here lacks `directory_refused`, as one of a build that keeps no refusal behind an unread tick.
#[test]
fn a_run_takes_over_a_refusal_by_succession_alone_whatever_its_age() {
    let scratch = Scratch::new("base-left");
    let target = target(&scratch);
    let left = |read: &Value, loop_holds: &Value| {
        let mut document = document(&scratch, read, loop_holds, 1);
        document["part"] = json!({
            "volumes": { "lost": 2 }, "stale_serving": 1, "stale_oldest_us": 7,
        });
        published(&scratch, &document.to_string());
        super::left(&target).unwrap()
    };
    let taken = super::Left {
        refused: crate::status::KeptRefusal {
            succession: "Unretired(Host(12))".to_owned(),
            sha256: STANDS.to_owned(),
        },
        held: crate::status::Held {
            version: 5,
            sha256: HELD.to_owned(),
        },
        counts: super::Counts {
            volumes: super::Lost { lost: 2 },
            stale_serving: 1,
            stale_oldest_us: Some(7),
        },
    };
    assert_eq!(left(&refused(Some(STANDS)), &held(HELD)), Some(taken));
    let word = |succession: &str| json!({ "outcome": "refused", "succession": succession, "sha256": STANDS });
    for (read, loop_holds) in [
        (json!({ "outcome": "admitted", "version": 5 }), held(HELD)),
        (
            json!({ "outcome": "unread", "kind": "NotFound" }),
            held(HELD),
        ),
        (
            json!({ "outcome": "refused", "check": "Syntax", "sha256": STANDS }),
            held(HELD),
        ),
        (refused(None), held(HELD)),
        (refused(Some(STANDS)), Value::Null),
        (word(""), held(HELD)),
        (word("Version\n"), held(HELD)),
        (word(&"V".repeat(65)), held(HELD)),
        (Value::Null, held(HELD)),
    ] {
        assert_eq!(left(&read, &loop_holds), None, "{read} {loop_holds}");
    }
}

/// A `directory_refused` of `null` states that the run kept no refusal, whatever `directory_read` holds; a document
/// without the member keeps the one of `directory_read` (the case above).
#[test]
fn a_run_takes_over_the_refusal_that_a_document_keeps_behind_any_read_and_refuses_a_malformed_one()
{
    let scratch = Scratch::new("base-kept");
    let target = target(&scratch);
    let left = |read: &Value, member: Value| {
        let mut document = document(&scratch, read, &held(HELD), 1);
        document["directory_refused"] = member;
        published(&scratch, &document.to_string());
        super::left(&target)
            .map(|left| left.map(|left| (left.refused.succession, left.refused.sha256)))
    };
    let kept = |rule: &str, sha256: &str| json!({ "succession": rule, "sha256": sha256 });
    let pair = |rule: &str, sha256: &str| Some((rule.to_owned(), sha256.to_owned()));
    let unread = json!({ "outcome": "unread", "kind": "NotFound" });
    let failed = json!({ "outcome": "refused", "check": "Syntax", "sha256": OTHER });
    assert_eq!(
        left(&refused(Some(STANDS)), Value::Null).unwrap(),
        None,
        "null is no refusal kept"
    );
    for read in [&unread, &failed] {
        let taken = left(read, kept("Version", STANDS)).unwrap();
        assert_eq!(taken, pair("Version", STANDS), "{read}");
        assert_eq!(left(read, Value::Null).unwrap(), None, "{read}");
        assert_eq!(
            left(read, kept("Version\n", STANDS)).unwrap(),
            None,
            "{read}"
        );
        let shape = left(read, kept("Version", "A TEXT OF THE FILE")).unwrap_err();
        let line = shape.to_string();
        assert!(
            line.contains("`directory_refused.sha256` is no 64"),
            "{line}"
        );
        assert!(!line.contains("A TEXT"), "{line}");
    }
}

#[test]
fn a_run_learns_why_a_standing_document_was_not_read_and_nothing_of_an_absent_one() {
    let scratch = Scratch::new("base-unkept");
    let target = target(&scratch);
    assert!(matches!(super::left(&target), Ok(None)));
    let path = scratch.path().join("state").join("status.json");
    let path = path.display();
    let unkept = |edit: &dyn Fn(&mut Value)| {
        let mut document = document(&scratch, &refused(Some(STANDS)), &held(HELD), 1);
        edit(&mut document);
        published(&scratch, &document.to_string());
        super::left(&target).unwrap_err().to_string()
    };
    let behind = "; this run keeps no refusal of the directory file from the run before it";
    for format in [13, 15] {
        let line = unkept(&|document| document["format"] = json!(format));
        let wanted = format!(
            "the status document {path} is of format {format}, and this build reads format 14 to 14: a document \
             states what its loop holds from format 14 on{behind}"
        );
        assert_eq!(line, wanted);
    }
    let line = unkept(&|document| document["zone"] = json!(2));
    let wanted =
        format!("the status document {path} is of zone 2, the configuration's zone is 1{behind}");
    assert_eq!(line, wanted);
    let line = unkept(&|document| document["run"]["directory"] = json!("/etc/kestrike/other.json"));
    let configured = scratch.path().join("directory.json");
    let wanted = format!(
        "the run of the status document {path} rereads another directory file than {}{behind}",
        configured.display()
    );
    assert_eq!(line, wanted);
    let planted = "A TEXT OF THE FILE";
    let line = unkept(&|document| document["directory_held"] = json!(planted));
    let opens = format!("{path} does not read as a status document: ");
    assert!(line.starts_with(&opens) && line.ends_with(behind), "{line}");
    assert!(!line.contains(planted), "{line}");
}
