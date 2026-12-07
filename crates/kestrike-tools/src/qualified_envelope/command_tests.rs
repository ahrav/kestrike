//! Each replay compares the exit and both streams, with checkout paths expanded before comparison.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::qualified_envelope::{Domain, Run, command, measurement_gaps};
use crate::red_green::tree::blob_id;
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

fn replay(row: &Object) {
    let scratch = Scratch::new("envelope-command");
    let top = &scratch.0;
    plant(top, row);
    let expand = |s: &str| s.replace("@TOP@", top.to_str().unwrap());
    let args: Vec<_> = array(field(row, "argv"))
        .iter()
        .map(|v| OsString::from(expand(string(v))))
        .collect();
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
    assert_eq!(
        Value::Integer(u64::from(code).into()),
        *exit,
        "{case}: exit"
    );
    assert_eq!(out, expand(string(stdout)).as_bytes(), "{case}: stdout");
    assert_eq!(err, expand(string(stderr)).as_bytes(), "{case}: stderr");
}

fn group(name: &str, count: usize) {
    let rows = array(field(object(&DOC), "rows"))
        .iter()
        .map(object)
        .filter(|row| string(field(row, "group")) == name);
    assert_eq!(rows.map(replay).count(), count, "{name}");
}

#[test]
fn the_recorded_commands_name_the_blob_of_the_script() {
    let script = match fs::read(checkout().join("scripts/qualified-envelope.py")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("reading the qualified envelope script: {error}"),
    };
    assert_eq!(
        blob_id::<sha1::Sha1>(&script),
        string(field(object(&DOC), "blob"))
    );
}

#[test]
fn help_and_usage_faults_select_their_stream_and_exit() {
    group("args", 27);
}

#[test]
fn a_step_s_minutes_are_its_factor_times_its_measured_seconds_and_an_unmeasured_step_has_none() {
    group("step", 16);
    let rows = array(field(object(&DOC), "rows"));
    let row = rows
        .iter()
        .map(object)
        .find(|r| string(field(r, "name")) == "figure-4")
        .unwrap();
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
fn the_command_writes_json_or_reports_its_refusal() {
    group("command", 7);
    let top = checkout();
    let scratch = Scratch::new("envelope-live");
    let row = array(field(object(&DOC), "rows"))
        .iter()
        .map(object)
        .find(|r| string(field(r, "name")) == "asan")
        .unwrap();
    plant(&scratch.0, row);
    let mut argv: Vec<_> = array(field(row, "argv"))
        .iter()
        .map(|v| OsString::from(string(v).replace("@TOP@", scratch.0.to_str().unwrap())))
        .collect();
    let (code, out, err) = captured(&argv, &top);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        string(field(object(&json::parse(&out).unwrap()), "attempt")),
        "local"
    );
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
    group("minutes", 6);
    let top = checkout();
    let measure =
        json::parse(&fs::read_to_string(top.join("verification/asan/measurement.json")).unwrap())
            .unwrap();
    let minutes = |lane, step| captured(&["minutes", lane, step].map(OsString::from), &top);
    let result = minutes("asan", "build-failover");
    if let Some(figure) = object(&measure).get("build_failover_seconds") {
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
        assert_eq!(result,(1,String::new(),"qualified-envelope: the measurement lacks build_failover_seconds: the build-failover step is unmeasured and has no deadline\n".into()));
    }
    assert_eq!(minutes("asan","build"),(1,String::new(),"qualified-envelope: the asan lane reads no deadline of a step 'build' from its measurement\n".into()));
    let (code, out, _) = minutes("qemu", "handshake");
    assert_eq!((code, out.as_str()), (2, ""));
}
