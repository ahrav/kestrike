use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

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

fn request_in(artifacts: &Path) -> Request {
    Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("cargo"),
        artifacts: artifacts.to_owned(),
        run_id: None,
        lane: "lane".to_owned(),
    }
}

fn unsaved<'a>(scratch: &Scratch, interrupt: &'a Interrupt, environ: &'a Environ) -> Run<'a> {
    let mut run = Run::new(request_in(&scratch.0), interrupt, environ);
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

/// The save of `artifact.json` opens through the open of an output file and waits for nothing.
/// A FIFO with no reader at the record's name is the save's fault inside the bound, where a
/// save that opens with a wait hangs there until a reader releases it; a FIFO whose reader the
/// case holds open is refused by what its descriptor is, where a save that asks no descriptor
/// writes the record into the FIFO; a link at the name is refused and its target keeps its
/// bytes; and a regular file at the name is written over.
#[test]
fn the_save_of_the_record_waits_for_no_reader_and_writes_a_regular_file_alone() {
    use std::os::unix::fs::OpenOptionsExt;

    let scratch = Scratch::new("test-run-save-kind");
    let path = scratch.0.join("artifact.json");
    let fault = |error: &str| Stop::Fault(text!("save: ", &path, ": ", error));
    let saved = |directory: &Path| {
        let directory = directory.to_owned();
        move || {
            let (interrupt, environ) = (Interrupt::new(), Environ::new());
            let mut run = Run::new(request_in(&directory), &interrupt, &environ);
            run.dir = Some(directory);
            run.save()
        }
    };
    crate::hardware_host::within::fifo(&path);
    let pipe = path.clone();
    let refused = crate::hardware_host::within::released(
        "the save beside a FIFO with no reader",
        saved(&scratch.0),
        move || {
            let reader = fs::File::options()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe);
            drop(reader);
        },
    );
    assert_eq!(
        refused,
        Err(fault("No such device or address (os error 6)"))
    );
    let reader = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .expect("the FIFO's reader opens");
    assert_eq!(
        saved(&scratch.0)(),
        Err(fault("the entry is no regular file"))
    );
    drop(reader);
    fs::remove_file(&path).expect("the FIFO goes");
    let target = scratch.0.join("target");
    fs::write(&target, "kept\n").expect("the target is written");
    std::os::unix::fs::symlink(&target, &path).expect("the link is made");
    let looped = "Too many levels of symbolic links (os error 40)";
    assert_eq!(saved(&scratch.0)(), Err(fault(looped)));
    assert_eq!(fs::read(&target).expect("the target reads"), b"kept\n");
    fs::remove_file(&path).expect("the link goes");
    fs::write(
        &path,
        "an earlier record that is longer than the record of this run\n".repeat(64),
    )
    .expect("the earlier record is written");
    assert_eq!(saved(&scratch.0)(), Ok(()));
    let written = fs::read_to_string(&path).expect("the record reads");
    assert!(
        written.starts_with("{\n") && written.ends_with("}\n"),
        "{written}"
    );
    assert!(!written.contains("an earlier record"), "{written}");
}

/// A stand-in for each child of a run: it prints the line that `LINE` names, where it names
/// one, and sizes its own standard output to `SIZE` bytes, a hole behind what it printed.
const SIZED: &str = "#!/bin/sh\nif [ -n \"$LINE\" ]; then echo \"$LINE\"; fi\n\
                     exec /usr/bin/truncate -s \"$SIZE\" /proc/self/fd/1\n";

/// What a step of a run whose child is [`SIZED`] returns for an output of `size` bytes, with
/// the run's directory, in which each output stands under its step's name.
fn sized<T>(
    label: &str,
    size: usize,
    line: &str,
    step: impl FnOnce(&mut Run<'_>, &Path) -> T,
) -> (T, PathBuf) {
    let scratch = Scratch::new(label);
    let directory = scratch.0.clone();
    admitted(&directory, size);
    let program = directory.join("program");
    crate::fixtures::tests::script(&program, SIZED);
    let environ: Environ = vec![
        ("SIZE".into(), size.to_string().into()),
        ("LINE".into(), line.into()),
    ];
    let interrupt = Interrupt::new();
    let mut request = request_in(&directory);
    request.cargo = program.clone().into_os_string();
    let mut run = Run::new(request, &interrupt, &environ);
    run.dir = Some(directory.clone());
    run.package_root = Some(Text::from_os(directory.as_os_str()));
    (step(&mut run, &program), directory)
}

/// The run reads each output of its steps within a bound and refuses a longer one whole: an
/// output of exactly the bound is read and judged as the step judges it, and one a byte longer
/// is the step's fault, which names the file and the bound. The bound is 64 MiB for a probe's
/// output, the metadata step's, the build's and an attempt's, and 1 MiB for a listing. A read
/// with no bound takes the longer output: the probe returns it, the metadata step and the build
/// refuse its text, the attempt reads no summary in it, and the selection counts its one line.
#[test]
fn an_output_of_a_step_is_read_within_its_bound_and_one_byte_past_it_is_a_fault() {
    use crate::test_run::{CRASH, REJECTED, attempt, build, metadata, select};

    let (output, listing) = (64 << 20, 1 << 20);
    let long = |step: &str, directory: &Path, file: &str, bound: usize| {
        let path = directory.join(file);
        Stop::Fault(text!(step, ": ", &path, ": longer than ", bound, " bytes"))
    };
    let refusal = |stop: Stop| match stop {
        Stop::Refused { code, reason } => (code, reason.to_string()),
        Stop::Fault(fault) => panic!("a refusal, not the fault {fault}"),
    };

    let probed = |size| {
        sized("test-run-bound-probe", size, "", |run, program| {
            super::probe(run, "p", &[program.into()]).map(|text| text.as_bytes().len())
        })
    };
    assert_eq!(probed(output).0, Ok(output));
    let (past, directory) = probed(output + 1);
    assert_eq!(past, Err(long("probe", &directory, "p.stdout", output)));

    let described = |size| sized("test-run-bound-metadata", size, "", |run, _| metadata(run));
    let (at, _) = described(output);
    let (code, reason) = refusal(at.expect_err("NUL bytes are no JSON"));
    assert_eq!(code, REJECTED);
    assert!(
        reason.starts_with("cargo metadata exited 0: the output is no JSON"),
        "{reason}"
    );
    let (past, directory) = described(output + 1);
    let fault = long("metadata", &directory, "metadata.stdout", output);
    assert_eq!(past, Err(fault));

    let built = |size| sized("test-run-bound-build", size, "", |run, _| build(run));
    let (at, _) = built(output);
    let named = "the build named 0 executables for lib: []".to_owned();
    assert_eq!(refusal(at.expect_err("no line is JSON")), (REJECTED, named));
    let (past, directory) = built(output + 1);
    assert_eq!(past, Err(long("build", &directory, "build.stdout", output)));

    let tried = |size| {
        sized("test-run-bound-attempt", size, "", |run, program| {
            attempt(run, program, 1, false, 60.0)
        })
    };
    let (at, _) = tried(output);
    let ended = "attempt 1 ended without exactly one passing test: []".to_owned();
    assert_eq!(refusal(at.expect_err("no summary stands")), (CRASH, ended));
    let (past, directory) = tried(output + 1);
    let fault = long("attempt-1", &directory, "attempt-1.stdout", output);
    assert_eq!(past, Err(fault));

    let selected = |size| sized("test-run-bound-listing", size, "a::b: test", select);
    assert_eq!(selected(listing).0, Ok(true));
    let (past, directory) = selected(listing + 1);
    assert_eq!(past, Err(long("list", &directory, "list.stdout", listing)));
}

/// The run's read of a step's output waits for no writer and reads a regular file alone. The
/// probe's child puts a FIFO at the name of its own standard output; the probe's read is then
/// its fault inside the bound, in the words of an entry that is no regular file, where a read
/// that opens with a wait hangs until a writer releases it.
#[test]
fn a_fifo_at_an_output_s_name_is_the_step_s_fault_and_its_read_waits_for_no_writer() {
    let scratch = Scratch::new("test-run-output-fifo");
    let (directory, pipe) = (scratch.0.clone(), scratch.0.join("p.stdout"));
    let swap = "/usr/bin/mv \"$0\" \"$0.was\" && /usr/bin/mkfifo \"$0\"";
    let argv: Vec<OsString> = ["/bin/sh", "-c", swap]
        .into_iter()
        .map(OsString::from)
        .chain([pipe.clone().into_os_string()])
        .collect();
    let blocked = pipe.clone();
    let read = crate::hardware_host::within::released(
        "the probe's read of a FIFO with no writer",
        move || {
            let (interrupt, environ) = (Interrupt::new(), Environ::new());
            let mut run = Run::new(request_in(&directory), &interrupt, &environ);
            run.dir = Some(directory.clone());
            super::probe(&run, "p", &argv)
        },
        move || crate::hardware_host::within::partner(&blocked),
    );
    let fault = text!("probe: ", &pipe, ": the entry is no regular file");
    assert_eq!(read, Err(Stop::Fault(fault)));
}

/// An attempt that the open of one of its outputs turns down ends as a rejected input, and its
/// entry of the record says so: its `status` is the result's own opening for that end,
/// `rejected input`, where the entry of an attempt that a signal ends reads `interrupted`. A
/// link stands at the name of the attempt's standard output. The attempt is refused with the
/// code of a rejected input and the artifact directory's words, and the link's target is not
/// made, which the case asks while the run's directory stands; an entry that reads
/// `interrupted` there names a signal that never came.
#[test]
fn an_attempt_that_the_open_of_its_output_refuses_records_a_rejected_input_and_no_interruption() {
    use crate::test_run::{REJECTED, attempt};

    let ((outcome, entry, made), directory) =
        sized("test-run-attempt-refused", 0, "", |run, program| {
            let directory = run.dir.clone().expect("the run has its directory");
            let link = directory.join("attempt-1.stdout");
            let target = directory.join("target");
            std::os::unix::fs::symlink(&target, link).expect("the link is made");
            let outcome = attempt(run, program, 1, false, 60.0);
            let entry = match run.record().get("attempts") {
                Some(Value::Array(attempts)) => attempts.first().cloned(),
                _ => None,
            };
            (outcome, entry, target.exists())
        });
    let link = directory.join("attempt-1.stdout");
    let refused = text!(
        "the artifact directory refused ",
        &link,
        ": Too many levels of symbolic links (os error 40)"
    );
    let rejected = Stop::Refused {
        code: REJECTED,
        reason: refused,
    };
    assert_eq!(outcome, Err(rejected));
    let Some(Value::Object(entry)) = entry else {
        panic!("the attempt has its entry in the record");
    };
    let status = entry.get("status");
    assert_eq!(status, Some(&Value::String(Text::from("rejected input"))));
    assert!(
        entry.get("seconds").is_some(),
        "the entry holds its seconds"
    );
    assert!(entry.get("exit").is_none(), "no child ran");
    assert!(!made, "the link's target is not made");
}
