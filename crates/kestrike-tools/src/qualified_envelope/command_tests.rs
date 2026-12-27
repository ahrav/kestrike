//! Each replay compares the exit and both streams, with checkout paths expanded before comparison.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::qualified_envelope::{Domain, Run, command, measurement_gaps};
use crate::text::Text;

static DOC: LazyLock<Value> =
    LazyLock::new(|| json::parse_unique(include_str!("command_recorded.json")).unwrap());

fn object(value: &Value) -> &Object {
    let Value::Object(o) = value else {
        panic!("expected object: {value:?}")
    };
    o
}
fn string(value: &Value) -> &str {
    let Value::String(s) = value else {
        panic!("expected string: {value:?}")
    };
    s.to_str().unwrap()
}
fn array(value: &Value) -> &[Value] {
    let Value::Array(a) = value else {
        panic!("expected array: {value:?}")
    };
    a
}
fn field<'a>(o: &'a Object, key: &str) -> &'a Value {
    o.get(key).unwrap_or_else(|| panic!("missing {key}"))
}
fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Full;
impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::ENOSPC))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn plant(top: &Path, row: &Object) {
    for (path, data) in object(field(object(&DOC), "files")).iter() {
        let relative = Path::new(path.to_str().unwrap());
        assert!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        );
        let pathbuf = top.join(relative);
        fs::create_dir_all(pathbuf.parent().unwrap()).unwrap();
        let value = row
            .get("plants")
            .and_then(|p| object(p).get_text(path))
            .unwrap_or(data);
        fs::write(pathbuf, string(value)).unwrap();
    }
}

fn argv(row: &Object, top: &Path) -> Vec<OsString> {
    array(field(row, "argv"))
        .iter()
        .map(|v| {
            let arg = string(v);
            let mut parts = arg.split("@TOP@");
            let mut word = OsString::from(parts.next().unwrap());
            for part in parts {
                word.push(top);
                word.push(part);
            }
            word
        })
        .collect()
}

fn named_row(name: &str) -> &'static Object {
    array(field(object(&DOC), "rows"))
        .iter()
        .map(object)
        .find(|r| string(field(r, "name")) == name)
        .unwrap()
}

fn replay(row: &Object) {
    let scratch = Scratch::new("envelope-command");
    let top = &scratch.0.join(OsStr::from_bytes(b"line\n\xc3\xa9\"\xff"));
    fs::DirBuilder::new().mode(0o700).create(top).unwrap();
    plant(top, row);
    let args = argv(row, top);
    let shown = Text::from_os(top.as_os_str());
    let quoted = json::text(&Value::String(shown.clone()));
    let escaped = &quoted[1..quoted.len() - 1];
    assert!(escaped.ends_with(r#"\u00e9\"\udcff"#));
    let variable = |name| {
        row.get("variables")
            .and_then(|v| object(v).get(name))
            .map(|v| Text::from(string(v)))
    };
    let run = Run {
        attempt: variable("GITHUB_RUN_ATTEMPT"),
        id: variable("GITHUB_RUN_ID"),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = if row.get("full") == Some(&Value::Bool(true)) {
        command(&args, top, &run, &mut Full, &mut err)
    } else {
        command(&args, top, &run, &mut out, &mut err)
    };
    let result = if row.get("difference").is_some() {
        field(row, "rust")
    } else {
        field(row, "python")
    };
    let [exit, stdout, stderr] = array(result) else {
        panic!("expected exit and two streams")
    };
    let case = string(field(row, "name"));
    let py = array(field(row, "python"));
    let difference = row.get("difference").map(string);
    if !matches!(
        difference,
        Some("write diagnostic and exit" | "empty short help attachment")
    ) && !matches!(
        case,
        "depth-257" | "marker-override" | "marker-integer" | "marker-accel"
    ) {
        assert_eq!(&py[0], exit, "{case}: script status");
    }
    if difference == Some("usage and program name") || case == "unassigned-choice" {
        assert_eq!(&py[1], stdout);
        let suffix = |v| {
            string(v)
                .split_once("\nqualified-envelope")
                .unwrap()
                .1
                .split_once(": error: ")
                .unwrap()
                .1
        };
        if case == "unassigned-choice" {
            assert_eq!(
                suffix(&py[2]).replace("\\u0378", "\u{0378}"),
                suffix(stderr)
            );
        } else {
            assert_eq!(suffix(&py[2]), suffix(stderr));
        }
    }
    let path = if case == "fault" || difference == Some("command nesting limit") {
        crate::text::escaped(&shown.to_string())
    } else {
        shown.to_string()
    };
    assert_eq!(
        Value::Integer(u64::from(code).into()),
        *exit,
        "{case}: exit"
    );
    assert_eq!(
        out,
        string(stdout).replace("@TOP@", escaped).as_bytes(),
        "{case}: stdout"
    );
    assert_eq!(
        err,
        string(stderr).replace("@TOP@", &path).as_bytes(),
        "{case}: stderr"
    );
}

fn group(name: &str, count: usize) {
    let rows = array(field(object(&DOC), "rows"))
        .iter()
        .map(object)
        .filter(|row| string(field(row, "group")) == name);
    assert_eq!(rows.map(replay).count(), count, "{name}");
}

#[test]
fn refused_streams_replace_the_command_status() {
    let run = Run::default();
    let scratch = Scratch::new("envelope-streams");
    let row = named_row("asan");
    plant(&scratch.0, row);
    let help = [OsString::from("-h")];
    let mut err = Vec::new();
    assert_eq!(
        command(
            &help,
            &scratch.0,
            &run,
            &mut io::BufWriter::new(Full),
            &mut err
        ),
        120
    );
    assert_eq!(
        err,
        b"qualified-envelope: standard output: No space left on device (os error 28)\n"
    );
    let args = argv(row, &scratch.0);
    let text = captured(&args, &scratch.0).1;
    let mut accepted = vec![0; text.len() - 1];
    let mut diagnostic = io::BufWriter::new(Vec::new());
    assert_eq!(
        command(
            &args,
            &scratch.0,
            &run,
            &mut accepted.as_mut_slice(),
            &mut diagnostic
        ),
        120
    );
    assert_eq!(accepted, text.strip_suffix('\n').unwrap().as_bytes());
    assert!(
        diagnostic
            .get_ref()
            .starts_with(b"qualified-envelope: standard output: ")
    );
    let short = argv(named_row("short"), &scratch.0);
    for (args, status) in [(&short[..], 1), (&[][..], 2)] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(command(args, &scratch.0, &run, &mut out, &mut err), status);
        assert!(!err.is_empty());
        assert!(err.len() < io::BufWriter::new(Full).capacity());
        for failed in [&mut Full as &mut dyn Write, &mut io::BufWriter::new(Full)] {
            assert_eq!(command(args, &scratch.0, &run, &mut out, failed), 120);
            assert!(out.is_empty());
        }
    }
    struct Short(Vec<u8>);
    impl Write for Short {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(&buf[..buf.len().min(2)])
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut out = Short(Vec::new());
    let mut err = Vec::new();
    assert_eq!(command(&help, &scratch.0, &run, &mut out, &mut err), 0);
    assert_eq!(out.0, captured(&help, &scratch.0).1.as_bytes());
    assert!(err.is_empty());
}

#[test]
fn a_rendering_reservation_failure_returns_before_the_first_output_byte() {
    let scratch = Scratch::new("envelope-render");
    let row = named_row("asan");
    plant(&scratch.0, row);
    let path = scratch.0.join("verification/asan/measurement.json");
    let source = fs::read_to_string(&path).unwrap();
    let measurement = format!(
        "{},\"padding\":\"{}\"}}",
        source.trim_end().strip_suffix('}').unwrap(),
        "é".repeat(70000)
    );
    fs::write(path, measurement).unwrap();
    let args = argv(row, &scratch.0);
    let (code, out, err) = captured(&args, &scratch.0);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.contains(&r"\u00e9".repeat(70000)));
    let (code, out, err) = crate::heap::limited(300_000, || captured(&args, &scratch.0));
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("qualified-envelope: "), "{err}");
    assert!(err.ends_with(" more bytes do not fit in memory\n"), "{err}");
    assert_eq!(err.lines().count(), 1);
}

#[test]
fn a_fault_quotes_line_breaks_in_the_artifact_path() {
    let scratch = Scratch::new("envelope-fault");
    let row = named_row("qemu");
    plant(&scratch.0, row);
    let path = scratch.0.join("line\r\nend");
    fs::write(&path, "[]").unwrap();
    let mut args = argv(row, &scratch.0);
    args.push("--artifact".into());
    args.push(path.into_os_string());
    let (code, out, err) = captured(&args, &scratch.0);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1);
    assert!(
        err.ends_with("/line\\r\\nend holds list, where a record is required\n"),
        "{err}"
    );
}

#[test]
fn help_and_usage_faults_select_their_stream_and_exit() {
    group("args", 38);
    assert_eq!(
        super::lane_names(["qemu", "asan", "qemu"].into_iter()),
        ["asan", "qemu"]
    );
}

#[test]
fn a_step_s_minutes_are_its_factor_times_its_measured_seconds_and_an_unmeasured_step_has_none() {
    group("step", 16);
    let row = named_row("figure-4");
    let measure = json::parse(string(field(
        object(field(row, "plants")),
        "verification/asan/measurement.json",
    )))
    .unwrap();
    assert!(measurement_gaps(&measure, Domain::Asan).is_empty());
}

fn captured(argv: &[OsString], top: &Path) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = command(argv, top, &Run::default(), &mut out, &mut err);
    (
        status,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn the_supplied_root_selects_the_measurement_before_option_files() {
    let inputs = Scratch::new("envelope-inputs");
    let root = Scratch::new("envelope-root");
    for domain in ["asan", "qemu"] {
        let row = named_row(domain);
        plant(&inputs.0, row);
        plant(&root.0, row);
        let args = argv(row, &inputs.0);
        fs::write(
            inputs
                .0
                .join(format!("verification/{domain}/measurement.json")),
            "{}",
        )
        .unwrap();
        assert_eq!(captured(&args, &root.0).0, 0);
        assert_eq!(captured(&args, &inputs.0).0, 1);
    }
}

#[test]
fn only_minutes_judges_nesting_before_measurement_fields() {
    let scratch = Scratch::new("envelope-depth");
    let row = named_row("depth-257");
    plant(&scratch.0, row);
    let asan = argv(named_row("asan"), &scratch.0);
    assert_eq!(captured(&asan, &scratch.0).0, 0);
    let path = scratch.0.join("verification/asan/measurement.json");
    let measurement = fs::read_to_string(&path)
        .unwrap()
        .replace("\"domain\"", "\"absent\"");
    fs::write(&path, measurement).unwrap();
    let (status, out, err) = captured(&argv(row, &scratch.0), &scratch.0);
    assert_eq!((status, out.as_str()), (1, ""));
    assert!(err.ends_with("JSON nesting exceeds 256 levels\n"));
}

#[test]
fn the_command_writes_json_or_reports_its_refusal() {
    group("command", 14);
    let top = checkout();
    let scratch = Scratch::new("envelope-live");
    let row = named_row("asan");
    plant(&scratch.0, row);
    let mut argv = argv(row, &scratch.0);
    for (option, minutes) in [("--build-minutes", "83"), ("--run-minutes", "531")] {
        let at = argv.iter().position(|a| a == option).unwrap();
        argv[at + 1] = minutes.into();
    }
    let (code, out, err) = captured(&argv, &top);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        string(field(object(&json::parse(&out).unwrap()), "attempt")),
        "local"
    );
    for option in [
        ["--archive-rows", "rows.txt"],
        ["--archive-rows-sha256", "rows"],
    ] {
        let mut alone = argv.clone();
        alone.extend(option.map(OsString::from));
        assert_eq!(
            captured(&alone, &top),
            (
                1,
                String::new(),
                "qualified-envelope: a run names --archive-rows and --archive-rows-sha256 \
                 together, and this run names one\n"
                    .to_owned()
            ),
            "{option:?}"
        );
    }
    let at = argv.iter().position(|a| a == "--build-minutes").unwrap();
    argv[at + 1] = "1".into();
    let (code, out, err) = captured(&argv, &top);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.contains("qualified-envelope: the build deadline 1m is below"),
        "{err}"
    );
}

#[test]
fn the_minutes_command_prints_the_committed_record_s_figure_times_its_factor_or_names_the_missing_figure()
 {
    group("minutes", 14);
    let top = checkout();
    let measure =
        json::parse(&fs::read_to_string(top.join("verification/asan/measurement.json")).unwrap())
            .unwrap();
    let minutes = |lane, step| captured(&["minutes", lane, step].map(OsString::from), &top);
    for (step, field) in [
        ("build-failover", "build_failover_seconds"),
        ("build-storage", "build_storage_seconds"),
        ("build-cell", "build_cell_seconds"),
    ] {
        let result = minutes("asan", step);
        if let Some(figure) = object(&measure).get(field) {
            let seconds: f64 = json::text(figure).parse().unwrap();
            assert_eq!(
                result,
                (
                    0,
                    format!("{:.0}\n", (seconds * 4.0 / 60.0).ceil()),
                    String::new()
                )
            );
        } else {
            assert_eq!(
                result,
                (
                    1,
                    String::new(),
                    format!(
                        "qualified-envelope: the measurement lacks {field}: the {step} step is unmeasured and has no deadline\n"
                    )
                )
            );
        }
    }
    assert_eq!(minutes("asan","build"),(1,String::new(),"qualified-envelope: the asan lane reads no deadline of a step 'build' from its measurement\n".into()));
    let (code, out, _) = minutes("qemu", "handshake");
    assert_eq!((code, out.as_str()), (2, ""));
}
