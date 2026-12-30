use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::{
    LIBRARY_TEST_LTO, LIBRARY_TEST_UNITS, LTO, Reproduction, Request, Run, UNITS, release_settings,
};
use crate::environ::Environ;
use crate::heap::limited;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::Stop;
use crate::text::{Text, text};

fn unsaved<'a>(scratch: &Scratch, interrupt: &'a Interrupt, environ: &'a Environ) -> Run<'a> {
    let request = Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("cargo"),
        artifacts: scratch.0.clone(),
        run_id: None,
        lane: "lane".to_owned(),
    };
    let mut run = Run::new(request, interrupt, environ);
    run.dir = Some(scratch.0.clone());
    run
}

fn rendered(run: &Run<'_>) -> String {
    json::indented_by_nonfinite(&Value::Object(run.record().clone()), 2)
}

/// `admitted` panics where the soft file size limit forbids a file of `len` bytes, whose write
/// would end the test process by SIGXFSZ.
fn admitted(path: &Path, len: usize) {
    if let Err(error) = crate::fixtures::fits(len) {
        panic!(
            "{}: a record of {len} bytes needs a higher soft file size limit: {error}",
            path.display()
        );
    }
}

/// The writer writes each `é` as a six-byte escape, so the 400,000 escapes occupy 2,400,000 bytes,
/// above the limit of 2 MiB, where the member itself occupies 800,000 bytes. The member of
/// 800,000 bytes in ASCII fits because each `e` occupies one byte of the text.
#[test]
fn a_record_whose_text_finds_no_room_is_a_fault_and_the_saved_record_stays() {
    let scratch = Scratch::new("test-run-save-unfit");
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let mut run = unsaved(&scratch, &interrupt, &environ);
    let path = scratch.0.join("artifact.json");
    let limit = 2 << 20;
    let (plain, wide) = ("e".repeat(800_000), "\u{e9}".repeat(400_000));
    let member = |text: &str| Value::String(Text::from(text));
    let read = || fs::read(&path).expect("the record reads");
    let mut unpadded = rendered(&run);
    unpadded.push('\n');
    admitted(&path, unpadded.len() + 6 * wide.chars().count());
    let first = limited(limit, || run.save());
    let small = read();
    run.record_mut().insert("revision", member(&plain));
    let narrow = limited(limit, || run.save());
    let saved = read();
    run.record_mut().insert("revision", member(&wide));
    let refused = limited(limit, || run.save());
    let kept = read();
    let whole = run.save();
    let written = read();
    assert_eq!(first, Ok(()));
    assert_eq!(small, unpadded.into_bytes());
    assert_eq!(narrow, Ok(()));
    assert!(
        saved.len() > plain.len() && saved.len() < limit,
        "{} bytes",
        saved.len()
    );
    assert_eq!(
        refused,
        Err(Stop::Fault(text!(
            "save: ",
            &path,
            ": the record does not fit in memory"
        )))
    );
    assert_eq!(kept, saved, "the earlier save's bytes stand");
    assert_eq!(whole, Ok(()));
    assert!(written.len() > limit, "{} bytes", written.len());
    let mut text = rendered(&run);
    text.push('\n');
    assert_eq!(written, text.into_bytes());
}

/// The record's text holds 65,536 bytes: each tab of the member is the two-byte escape `\t`, a
/// push of its own, so the writer's buffer doubles up to that length. Under a limit of that length
/// the writer fills the buffer with the text, leaving no room for the line feed; with one more
/// byte, `save` reserves the line feed and writes the record.
#[test]
fn a_line_feed_that_finds_no_room_is_a_fault_and_one_byte_more_saves_the_record() {
    let scratch = Scratch::new("test-run-save-line-feed");
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let mut run = unsaved(&scratch, &interrupt, &environ);
    let path = scratch.0.join("artifact.json");
    let limit: usize = 1 << 16;
    run.record_mut()
        .insert("pad", Value::String(Text::from("")));
    let rest = limit - rendered(&run).len();
    let pad = "\t".repeat(rest / 2) + &"x".repeat(rest % 2);
    run.record_mut()
        .insert("pad", Value::String(Text::from(pad)));
    let body = rendered(&run);
    admitted(&path, body.len() + 1);
    fs::write(&path, b"earlier\n").expect("the earlier record is written");
    let record = Value::Object(run.record().clone());
    let fitting = limited(limit, || {
        json::try_indented_by_nonfinite(&record, 2).map(|text| text.len())
    });
    let refused = limited(limit, || run.save());
    let kept = fs::read(&path).expect("the record reads");
    let saved = limited(limit + 1, || run.save());
    let written = fs::read(&path).expect("the record reads");
    assert_eq!(body.len(), limit);
    assert_eq!(fitting, Ok(limit), "the text alone fits the limit");
    assert_eq!(
        refused,
        Err(Stop::Fault(text!(
            "save: ",
            &path,
            ": the record does not fit in memory"
        )))
    );
    assert_eq!(kept, b"earlier\n", "the earlier record's bytes stand");
    assert_eq!(saved, Ok(()));
    assert_eq!(written, (body + "\n").into_bytes());
}

fn request() -> Request {
    Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("cargo"),
        artifacts: Path::new("/nonexistent").to_path_buf(),
        run_id: None,
        lane: "lane".to_owned(),
    }
}

fn four(run: &Run<'_>) -> Vec<String> {
    [
        "target",
        "attempts_requested",
        "watchdog_seconds",
        "release",
    ]
    .into_iter()
    .map(|key| json::text(run.record().get(key).expect("the member stands")))
    .collect()
}

#[test]
fn a_run_made_by_new_records_the_lanes_four_values() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let run = Run::new(request(), &interrupt, &environ);
    assert_eq!(four(&run), ["\"lib\"", "1", "null", "false"]);
    assert_eq!((run.target(), run.release()), (&Text::from("lib"), false));
}

/// The record preserves every digit of attempt counts above `u64::MAX` and formats
/// `watchdog_seconds` as Python's `repr` formats a float.
#[test]
fn a_reproducing_run_records_its_four_values_as_given() {
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let many = json::Integer::from_digits(false, "100000000000000000000").expect("the digits");
    let made = |target: &str, attempts: json::Integer, watchdog: f64, release: bool| {
        let reproduction = Reproduction {
            target: Text::from(target),
            attempts,
            watchdog,
            release,
        };
        Run::reproducing(request(), reproduction, &interrupt, &environ)
    };
    let release = made("store_history", many, 1e16, true);
    assert_eq!(
        four(&release),
        [
            "\"store_history\"",
            "100000000000000000000",
            "1e+16",
            "true"
        ]
    );
    assert_eq!(
        (release.target(), release.release()),
        (&Text::from("store_history"), true)
    );
    let debug = made("lib", 0u64.into(), 30.0, false);
    assert_eq!(four(&debug), ["\"lib\"", "0", "30.0", "false"]);
    assert!(rendered(&debug).contains("\n  \"watchdog_seconds\": 30.0\n"));
}

#[test]
fn release_settings_names_each_value_once_over_any_it_finds() {
    let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
    let ambient: Environ = vec![
        pair(UNITS, "1"),
        pair(LTO, "fat"),
        pair("A", "x"),
        pair(UNITS, "2"),
        pair(LTO, "thin"),
    ];
    let wanted = [pair("A", "x"), pair(UNITS, "16"), pair(LTO, "false")];
    assert_eq!(release_settings(&ambient), wanted);
    assert_eq!(ambient.len(), 5, "the caller's environment stays");
    assert_eq!(release_settings(&vec![pair("A", "x")]), wanted);
}

#[test]
fn the_release_values_are_the_lane_scripts_values() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/rust-lane.sh");
    let text = fs::read_to_string(&script).expect("the lane script reads");
    for (name, value) in [
        ("LIBRARY_TEST_UNITS=", LIBRARY_TEST_UNITS),
        ("LIBRARY_TEST_LTO=", LIBRARY_TEST_LTO),
    ] {
        let values: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix(name))
            .collect();
        assert_eq!(values, [value], "{name}");
    }
}

/// Each release run uses a distinct artifact path so a successful `open` cannot mask directory creation
/// by a refused run.
#[test]
fn a_release_run_opens_only_over_the_lanes_unit_count_and_lto_setting() {
    let scratch = Scratch::new("test-run-release-units");
    let empty = scratch.0.join("empty");
    fs::create_dir(&empty).expect("the directory is made");
    let path = (OsString::from("PATH"), empty.into_os_string());
    let interrupt = Interrupt::new();
    let host = || super::Host {
        kernel: Text::from("kernel"),
        architecture: Text::from("architecture"),
        processors: Some(2),
        cpu: Text::from("cpu"),
    };
    let opened = |environ: &Environ, name: &str| {
        let mut request = request();
        request.artifacts = scratch.0.join(name);
        let reproduction = Reproduction {
            target: Text::from("lib"),
            attempts: 1u64.into(),
            watchdog: 30.0,
            release: true,
        };
        let mut run = Run::reproducing(request, reproduction, &interrupt, environ);
        (
            run.open(&Text::from("fallback"), host()),
            scratch.0.join(name).exists(),
        )
    };
    let refused = |shown: &str| {
        Err(Stop::Fault(text!(
            "open: a release run's environment names CARGO_PROFILE_RELEASE_CODEGEN_UNITS as ",
            shown,
            ", where release_settings names 16"
        )))
    };
    let linked = |shown: &str| {
        Err(Stop::Fault(text!(
            "open: a release run's environment names CARGO_PROFILE_RELEASE_LTO as ",
            shown,
            ", where release_settings names false"
        )))
    };
    let plain: Environ = vec![path.clone()];
    let ambient: Environ = vec![path, (OsString::from(UNITS), OsString::from("1"))];
    let mut repeated = ambient.clone();
    repeated.push((OsString::from(UNITS), OsString::from("16")));
    assert_eq!(opened(&plain, "plain"), (refused("no value"), false));
    assert_eq!(opened(&ambient, "ambient"), (refused("'1'"), false));
    assert_eq!(opened(&repeated, "repeated"), (refused("'1'"), false));
    let counted: Environ = vec![
        plain[0].clone(),
        (OsString::from(UNITS), OsString::from("16")),
    ];
    let mut optimized = counted.clone();
    optimized.push((OsString::from(LTO), OsString::from("fat")));
    assert_eq!(opened(&counted, "counted"), (linked("no value"), false));
    assert_eq!(opened(&optimized, "optimized"), (linked("'fat'"), false));
    assert_eq!(
        opened(&release_settings(&optimized), "given"),
        (Ok(()), true)
    );
}
