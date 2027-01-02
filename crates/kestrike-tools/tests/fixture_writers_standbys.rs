//! Replays the standbys writer's recorded calls and checks its artifacts and refusals.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::{standbys, verify_fixtures};

use crate::fixture_writers::{run, top, write_script};
use crate::paths::tests::Scratch;

const TOOL: &str = "standbys_fixtures";
static RECORD: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!(
        "../src/quint_check/standbys/writer_recorded.json"
    ))
    .unwrap()
});

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected an object: {value:?}")
    };
    object
}

fn list(value: &Value) -> &[Value] {
    let Value::Array(list) = value else {
        panic!("expected a list: {value:?}")
    };
    list
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    object(value).get(name).unwrap()
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected text: {value:?}")
    };
    text.to_str().unwrap()
}

fn write(quint: &OsStr, output: &Path, jobs: &str) -> std::process::Output {
    run(
        TOOL,
        &[
            "--quint".as_ref(),
            quint,
            "--output".as_ref(),
            output.as_os_str(),
            "--jobs".as_ref(),
            jobs.as_ref(),
            "--timeout".as_ref(),
            "0".as_ref(),
        ],
    )
}

/// With an empty `PATH`, the writer resolves a bare `q` relative to the job's trace directory.
#[test]
fn empty_path_refuses_a_bare_quint_even_when_the_working_directory_has_it() {
    const FIRST: &str = "run_capRefusesSecond";
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    write_script(
        &scratch.0.join("q"),
        "#!/bin/sh\necho ran-local-q >&2\nexit 7\n",
    );
    let refused = std::process::Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(top())
        .args([
            TOOL,
            "--quint",
            "q",
            "--jobs",
            "1",
            "--timeout",
            "5",
            "--output",
        ])
        .arg(&output)
        .current_dir(&scratch.0)
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let start = format!("standbys_fixtures: {FIRST}: Quint did not start: ");
    assert!(stderr.starts_with(&start), "{stderr}");
    assert!(
        !stderr.contains("ran-local-q"),
        "the writer's own q ran: {stderr}"
    );
    assert!(
        !output.join(format!("{FIRST}.itf.json")).exists(),
        "the writer published a trace"
    );
    if cfg!(target_os = "linux") {
        assert_eq!(
            stderr,
            format!("{start}No such file or directory (os error 2)\n")
        );
        let entries: Vec<_> = fs::read_dir(&output)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [FIRST]);
    }
}

const STAND_IN: &str = r#"#!/bin/sh
set -eu
root=$(dirname "$0")
name=${PWD##*/}
printf '%s\0' "$@" | cmp -s - "$root/$name.argv"
printf '%s\n' "$name" >> "$root/calls"
printf '%s\n' discarded
cat "$root/$name.reply" > quint.itf.json
"#;

#[test]
fn every_recorded_standbys_call_places_the_exact_trace_and_binds_it() {
    let scratch = Scratch::new("test");
    let output = scratch.0.join("out");
    let stub = scratch.0.join("stub");
    let traces = list(field(&RECORD, "traces"));
    let declaration = standbys::declaration().unwrap();
    assert_eq!(traces.len(), 113);
    assert_eq!(declaration.traces().len(), 113);
    verify_fixtures(
        &top().join(declaration.directory()),
        &top().join("quint"),
        declaration.key(),
        declaration.traces(),
    )
    .unwrap();
    let mut names = String::new();
    for (row, trace) in traces.iter().zip(declaration.traces()) {
        let [name, model, metadata, sha, _, argv] = list(row) else {
            panic!("bad trace row")
        };
        let name = text(name);
        assert_eq!(trace.name(), name);
        assert_eq!(trace.model(), text(model));
        assert_eq!(trace.metadata(), object(metadata), "{name}");
        names.push_str(name);
        names.push('\n');
        let path = top()
            .join(declaration.directory())
            .join(format!("{name}.itf.json"));
        let bytes = fs::read_to_string(&path).unwrap();
        assert_eq!(hexdigest(bytes.as_bytes()), text(sha), "{name}");
        let mut raw = object(&json::parse_unique(&bytes).unwrap()).clone();
        let mut meta = object(raw.get("#meta").unwrap()).clone();
        meta.remove("standbys");
        meta.insert("ignored", Value::Bool(true));
        raw.insert("#meta", Value::Object(meta));
        fs::write(
            scratch.0.join(format!("{name}.reply")),
            json::dump(&Value::Object(raw)),
        )
        .unwrap();
        let argv: String = list(argv)
            .iter()
            .map(|word| format!("{}\0", text(word)))
            .collect();
        fs::write(scratch.0.join(format!("{name}.argv")), argv).unwrap();
    }
    fs::create_dir(&output).unwrap();
    fs::write(
        output.join("run_capRefusesSecond.itf.json"),
        b"earlier bytes",
    )
    .unwrap();
    write_script(&stub, STAND_IN);
    let done = write(stub.as_os_str(), &output, "1");
    assert_eq!(
        done.status.code(),
        Some(0),
        "{}",
        done.stderr.escape_ascii()
    );
    assert!(done.stdout.is_empty());
    assert!(done.stderr.is_empty());
    assert_eq!(fs::read_to_string(scratch.0.join("calls")).unwrap(), names);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 226);
    let model = fs::read(top().join("quint/standbys.qnt")).unwrap();
    for row in traces {
        let [name, _, _, sha, case_sha, _] = list(row) else {
            panic!("bad trace row")
        };
        let name = text(name);
        assert_eq!(
            hexdigest(&fs::read(output.join(format!("{name}.itf.json"))).unwrap()),
            text(sha),
            "{name}"
        );
        assert_eq!(
            hexdigest(&fs::read(output.join(name).join("case.qnt")).unwrap()),
            text(case_sha),
            "{name}"
        );
        assert_eq!(
            fs::read(output.join(name).join("standbys.qnt")).unwrap(),
            model,
            "{name}"
        );
    }
}
#[test]
fn recorded_standbys_refusals_keep_the_exit_and_leave_top_level_traces_intact() {
    let rows = list(field(&RECORD, "refusals"));
    let names = [
        "missing-options",
        "bad-jobs",
        "bad-limit",
        "zero-jobs",
        "negative-limit",
        "missing-name",
        "missing-path",
        "bad-format",
        "bad-states",
        "short",
        "syntax",
        "missing-itf",
        "nonzero",
        "timeout",
        "taken-directory",
        "equal",
    ];
    assert_eq!(
        rows.iter()
            .map(|row| text(field(row, "name")))
            .collect::<Vec<_>>(),
        names
    );
    for row in rows {
        let name = text(field(row, "name"));
        if name == "equal" {
            continue;
        }
        let scratch = Scratch::new("test");
        let stub = scratch.0.join("stub");
        let output = scratch.0.join("out");
        fs::create_dir(&output).unwrap();
        let old = output.join("run_capRefusesSecond.itf.json");
        fs::write(&old, b"earlier trace").unwrap();
        if name == "taken-directory" {
            fs::create_dir(output.join("run_capRefusesSecond")).unwrap();
        }
        let body = match (name, field(row, "raw")) {
            (_, Value::String(raw)) => {
                fs::write(scratch.0.join("raw"), raw.to_str().unwrap().as_bytes()).unwrap();
                "cat \"${0%/*}/raw\" > quint.itf.json"
            }
            ("nonzero", _) => "exit 4",
            ("timeout", _) => "exec sleep 3",
            _ => "exit 0",
        };
        write_script(&stub, &format!("#!/bin/sh\n{body}\n"));
        let source = match name {
            "missing-name" => "missing-standbys-quint",
            "missing-path" => "{missing}",
            _ => "{stand-in}",
        };
        let mut template = vec![
            "--quint",
            source,
            "--output",
            "{out}",
            "--jobs",
            "1",
            "--timeout",
            "1",
        ];
        match name {
            "missing-options" => template.clear(),
            "bad-jobs" => template.extend(["--jobs", "a"]),
            "bad-limit" => template.extend(["--timeout", "1x"]),
            "zero-jobs" => template.extend(["--jobs", "0"]),
            "negative-limit" => template.extend(["--timeout", "-1"]),
            _ => {}
        }
        assert_eq!(
            list(field(row, "args"))
                .iter()
                .map(text)
                .collect::<Vec<_>>(),
            template,
            "{name}"
        );
        let args: Vec<OsString> = list(field(row, "args"))
            .iter()
            .map(|arg| match text(arg) {
                "{stand-in}" => stub.clone().into_os_string(),
                "{out}" => output.clone().into_os_string(),
                "{missing}" => scratch.0.join("absent").into_os_string(),
                word => word.into(),
            })
            .collect();
        let done = run(
            TOOL,
            &args.iter().map(OsString::as_os_str).collect::<Vec<_>>(),
        );
        let exit: i32 = json::text(field(row, "exit")).parse().unwrap();
        let matches_exit = |expected| done.status.code() == Some(expected);
        assert!(matches_exit(exit), "{name}: {}", done.status);
        assert!(
            !matches_exit(0),
            "a recorded refusal cannot pass as a success"
        );
        assert!(done.stdout.is_empty(), "{name}");
        if let Value::String(raw) = field(row, "raw") {
            assert_eq!(
                fs::read(output.join("run_capRefusesSecond/quint.itf.json")).unwrap(),
                raw.to_str().unwrap().as_bytes()
            );
        }
        let message = std::str::from_utf8(&done.stderr)
            .unwrap()
            .replace(output.to_str().unwrap(), "{out}");
        let recorded = text(field(row, "stderr"));
        let expected = match name {
            "missing-path" | "missing-name" => {
                "standbys_fixtures: run_capRefusesSecond: Quint did not start: No such file or directory"
            }
            "taken-directory" => "standbys_fixtures: {out}/run_capRefusesSecond: File exists",
            "syntax" => "standbys_fixtures: run_capRefusesSecond: Quint wrote no readable trace:",
            "missing-itf" => {
                "standbys_fixtures: run_capRefusesSecond: Quint wrote no readable trace: No such file or directory"
            }
            "nonzero" => "standbys_fixtures: run_capRefusesSecond: Quint ended with exit status: 4",
            "timeout" if cfg!(target_os = "linux") => {
                "standbys_fixtures: run_capRefusesSecond: Quint ran past 1 seconds; its leader ended and its process group was sent the stop's signals"
            }
            "timeout" => {
                "standbys_fixtures: run_capRefusesSecond: Quint ran past 1 seconds and was sent SIGKILL"
            }
            _ => {
                let line = recorded.replace("standbys_fixtures.py:", "standbys_fixtures:");
                let line = line
                    .strip_prefix("ValueError: ")
                    .map_or(line.clone(), |s| format!("{TOOL}: {s}"));
                assert_eq!(message.lines().last(), Some(line.as_str()), "{name}");
                ""
            }
        };
        if !expected.is_empty() {
            assert!(message.starts_with(expected), "{name}: {message}");
        }
        assert_eq!(
            message.lines().count(),
            if exit == 2 { 2 } else { 1 },
            "{name}: {message}"
        );
        assert_eq!(fs::read(&old).unwrap(), b"earlier trace", "{name}");
        assert!(list(field(row, "published")).is_empty(), "{name}");
        let outputs = fs::read_dir(&output)
            .unwrap()
            .filter_map(|item| {
                let path = item.unwrap().path();
                path.is_file().then_some(path)
            })
            .collect::<Vec<_>>();
        assert_eq!(outputs, [old], "{name}");
        assert!(
            !output.join("run_racingReservations").exists(),
            "{name}: later job launched"
        );
    }
}

/// The variable that carries the case's token to the descendant that its stand-in starts.
#[cfg(target_os = "linux")]
const DESCENDANT: &str = "KESTRIKE_STANDBYS_DESCENDANT";

/// The seconds the case asks the writer for: another limit than the writer's default of 300
/// seconds and than the one second of the recorded rows. The job's limit runs while the
/// stand-in starts its descendant and the case pins it, so the seconds span that start beside
/// other cases as well.
#[cfg(target_os = "linux")]
const REQUESTED: u64 = 20;

/// The seconds behind its own start at which the job's leader ends by itself: half a limit
/// behind the requested limit and half a limit ahead of twice that limit. A right writer whose
/// look at its limit comes that half limit late meets the ended leader as well and fails the
/// case, which names that end by the writer's own words and not the stop.
#[cfg(target_os = "linux")]
const OWN_END: u64 = REQUESTED * 3 / 2;

/// The case's own cutoff for the writer's run: the writer's spawn, its start behind the spawn,
/// the requested limit and the stop of its job, beside other cases. `bounded` counts the cutoff
/// from a reading ahead of the writer's spawn and acts on it once that spawn has returned, so a
/// spawn that does not return is held to nothing. It rests on no limit of the writer's.
#[cfg(target_os = "linux")]
const WITHIN: std::time::Duration = std::time::Duration::from_secs(180);

/// The writer's run lasts no less than the limit it was asked for, from a reading ahead of the
/// writer's spawn to the return of `bounded` with the writer collected, and the stop of its job
/// ends the job's process group. On a timely host the case also tells the requested limit from
/// twice that limit.
///
/// The stand-in starts a descendant in the job's process group and becomes a sleeper that ends
/// by itself [`OWN_END`] seconds behind its start. The descendant carries the case's token,
/// ignores SIGTERM, takes the read end of a gate, a FIFO whose writer the case holds, writes
/// its own stat record beside the stand-in's file and then reads the gate: no clock ends the
/// descendant, and it lives until the case has looked. The case pins it through a process
/// descriptor while the job runs. It waits for the descendant's marker until the writer has
/// ended, so a writer that starts its job late is pinned as a prompt one is. The writer then
/// runs into its limit. `bounded` returns with the writer collected no sooner than the
/// requested seconds behind a reading taken ahead of the writer's spawn, with the sentence of
/// that limit, and the pinned descendant has ended, which a signal of the group's stop that the
/// descendant does not ignore brings about: the case does not read which signal.
///
/// That span holds more than the job's own time: the writer's spawn, its set-up ahead of the
/// job, its stop of the job and its collection. A writer whose whole run ends inside the
/// requested seconds fails the case; one that gives its job a limit shorter than the requested
/// one by less than those four take is not told apart. Neither is a writer that clamps every
/// limit at the requested seconds or above them: the case asks for that one value. A writer
/// that waits for twice the limit, or for any span past [`OWN_END`] seconds, meets a leader
/// that has ended by itself: it stops no group, whatever sentence it writes, and the descendant
/// lives at the case's look. A wait that overruns the limit by less than that is not told
/// apart. Where the descendant lives, the case reads the writer's sentence: the limit's
/// sentence says that the writer stopped the group, and any other says that the writer stopped
/// none, as behind a leader that ended ahead of the writer's look.
///
/// The writer runs under `bounded` with the case's cutoff [`WITHIN`], so a writer that has
/// started and never returns fails the case there, ahead of any look at the descendant. The job
/// leads a process group of its own, which that cutoff's signal does not reach: its leader ends
/// by itself, and the drop of the gate's writer and of the pin end the descendant.
#[cfg(target_os = "linux")]
#[test]
fn a_requested_limit_runs_whole_and_its_stop_ends_the_job_s_descendant() {
    use crate::process_support::{GATE_TAKEN, Pinned, records};
    use std::time::{Duration, Instant};

    let scratch = Scratch::new("test");
    let stub = scratch.0.join("stub");
    let output = scratch.0.join("out");
    fs::create_dir(&output).unwrap();
    let gate = scratch.0.join("gate");
    let named = std::ffi::CString::new(gate.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    // The open for reading and writing waits for no other end of the FIFO. The file is the
    // gate's writer in this process. Its drop at the case's end, a panic included, leaves the
    // gate no writer once each child forked meanwhile has closed its copy at its `execve`, and
    // the descendant's read ends there.
    let _held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&gate)
        .expect("the gate opens");
    let token = format!("standbys-{}", std::process::id());
    write_script(
        &stub,
        &format!(
            "#!/bin/sh\n{DESCENDANT}={token} /bin/sh -c 'trap \"\" TERM; \
             gate=\"${{0%/*}}/gate\"; {GATE_TAKEN}; read -r s < /proc/$$/stat; \
             printf \"%s\\n\" \"$s\" > \"$0.tmp\" && mv \"$0.tmp\" \"$0.member\"; \
             read -r s <&4' \"$0\" </dev/null >/dev/null 2>&1 &\nexec sleep {OWN_END}\n"
        ),
    );
    let marker = scratch.0.join("stub.member");
    let limit = Duration::from_secs(REQUESTED);
    let seconds = REQUESTED.to_string();
    let args: [&OsStr; 8] = [
        "--quint".as_ref(),
        stub.as_os_str(),
        "--output".as_ref(),
        output.as_os_str(),
        "--jobs".as_ref(),
        "1".as_ref(),
        "--timeout".as_ref(),
        seconds.as_ref(),
    ];
    let (done, ran, pinned) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut command = std::process::Command::new(crate::fixture_writers::BINARY);
            command.arg(top()).arg(TOOL).args(args);
            let begun = Instant::now();
            let done = crate::restart::bounded(command, WITHIN);
            (done, begun.elapsed())
        });
        while !marker.exists() && !writer.is_finished() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let pinned = records(&marker)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => String::from("the job published no marker"),
                _ => error.to_string(),
            })
            .and_then(|named| {
                let [record] = named.as_slice() else {
                    return Err(format!("the marker names {} processes", named.len()));
                };
                let pinned = Pinned::carrying(record.pid, DESCENDANT, OsStr::new(&token))
                    .map_err(|error| error.to_string())?;
                match pinned.wrote(record) {
                    Ok(true) if record.group == record.parent => Ok(pinned),
                    found => {
                        pinned.released();
                        Err(format!(
                            "{record:?} left its record or the group its parent leads: {found:?}"
                        ))
                    }
                }
            });
        let (done, ran) = writer
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (done, ran, pinned)
    });
    let message = String::from_utf8_lossy(&done.stderr);
    let pinned = pinned.unwrap_or_else(|error| {
        panic!(
            "setup: {error}; the writer ended with {} and wrote: {message}",
            done.status
        )
    });
    let looked = Instant::now();
    while !pinned.ended() && looked.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let sentence = format!(
        "standbys_fixtures: run_capRefusesSecond: Quint ran past {REQUESTED} seconds; \
         its leader ended and its process group was sent the stop's signals"
    );
    assert!(
        pinned.ended() || message.starts_with(&sentence),
        "the writer stopped no group and the descendant {} of its job lives, as behind a leader \
         that ended by itself, {OWN_END} seconds behind its start, ahead of the writer's look \
         at its limit. The writer wrote: {message}",
        pinned.pid
    );
    assert!(
        pinned.ended(),
        "the descendant {} outlived the stop of its job's process group",
        pinned.pid
    );
    assert_eq!(done.status.code(), Some(1), "{}", done.status);
    assert!(done.stdout.is_empty());
    assert!(
        message.starts_with(&sentence) && message.lines().count() == 1,
        "{message}"
    );
    assert!(
        ran >= limit,
        "the writer returned {ran:?} behind its start, inside the {REQUESTED} seconds asked for"
    );
}

#[test]
fn equal_state_sequences_with_reordered_keys_refuse_the_batch() {
    let scratch = Scratch::new("test");
    let stub = scratch.0.join("stub");
    let output = scratch.0.join("out");
    fs::create_dir(&output).unwrap();
    let earlier = output.join("step_5b00.itf.json");
    fs::write(&earlier, b"earlier trace").unwrap();
    write_script(
        &stub,
        r##"#!/bin/sh
set -eu
name=${PWD##*/}
steps=
while [ "$#" -gt 0 ]; do
  if [ "$1" = --max-steps ]; then shift; steps=$1; fi
  shift
done
case "$name" in
  step_5b00) row='{"x":1,"y":2}';;
  step_5b01) row='{"y":2,"x":1}';;
  *) row="{\"name\":\"$name\"}";;
esac
{ printf '{"#meta":{"format":"ITF"},"states":[%s' "$row"
  for i in $(seq "$steps"); do printf ',%s' "$row"; done
  printf ']}\n'; } > quint.itf.json
"##,
    );
    let done = write(stub.as_os_str(), &output, "4");
    let row = list(field(&RECORD, "refusals"))
        .iter()
        .find(|row| text(field(row, "name")) == "equal")
        .unwrap();
    assert_eq!(
        done.status.code(),
        Some(json::text(field(row, "exit")).parse().unwrap())
    );
    let recorded = text(field(row, "stderr"))
        .strip_prefix("ValueError: ")
        .unwrap();
    assert_eq!(done.stderr, format!("{TOOL}: {recorded}\n").as_bytes());
    assert!(done.stdout.is_empty());
    assert_eq!(
        list(field(row, "published"))
            .iter()
            .map(text)
            .collect::<Vec<_>>(),
        ["step_5b00.itf.json", "step_5b01.itf.json"]
    );
    assert_eq!(fs::read(earlier).unwrap(), b"earlier trace");
    let names: Vec<_> = fs::read_dir(&output)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.as_encoded_bytes().ends_with(b".itf.json"))
        .collect();
    assert_eq!(names, ["step_5b00.itf.json"]);
}
#[test]
fn the_standbys_fixture_declaration_refuses_the_recorded_binding_defects() {
    use kestrike_tools::quint_check::DISPATCH;
    let replay = DISPATCH
        .cases(&top().join("quint"))
        .unwrap()
        .into_iter()
        .find(|case| case.fields().name == "standbys-replay")
        .unwrap();
    let declaration = standbys::declaration().unwrap();
    let rows = list(field(&RECORD, "binding_refusals"));
    let names = [
        "missing",
        "extra",
        "model-drift",
        "settings",
        "limits",
        "seed",
        "steps",
        "recipe",
        "short",
        "malformed",
    ];
    assert_eq!(
        rows.iter()
            .map(|row| text(&list(row)[0]))
            .collect::<Vec<_>>(),
        names
    );
    for row in rows {
        let [name, recorded] = list(row) else {
            panic!("bad binding row")
        };
        let name = text(name);
        let scratch = Scratch::new("test");
        let directory = scratch.0.join(declaration.directory());
        fs::create_dir_all(&directory).unwrap();
        let source = scratch.0.join("quint");
        fs::create_dir(&source).unwrap();
        let mut model = fs::read(top().join("quint/standbys.qnt")).unwrap();
        if name == "model-drift" {
            model.push(b'\n');
        }
        fs::write(source.join("standbys.qnt"), model).unwrap();
        let original = top().join(declaration.directory());
        for (i, trace) in declaration.traces().iter().enumerate() {
            let leaf = format!("{}.itf.json", trace.name());
            let (from, to) = (original.join(&leaf), directory.join(&leaf));
            if i != 0 || matches!(name, "extra" | "model-drift") {
                fs::copy(from, to).unwrap();
            } else if name != "missing" {
                let value = json::parse_unique(&fs::read_to_string(from).unwrap()).unwrap();
                let mut trace = object(&value).clone();
                if name == "malformed" {
                    trace.remove("#meta");
                } else if name == "short" {
                    let mut states = list(trace.get("states").unwrap()).to_vec();
                    states.pop().unwrap();
                    trace.insert("states", Value::Array(states));
                } else {
                    let mut meta = object(trace.get("#meta").unwrap()).clone();
                    let mut binding = object(meta.get("standbys").unwrap()).clone();
                    binding.insert(name, Value::Null);
                    meta.insert("standbys", Value::Object(binding));
                    trace.insert("#meta", Value::Object(meta));
                }
                fs::write(to, json::dump(&Value::Object(trace))).unwrap();
            }
        }
        if name == "extra" {
            fs::write(directory.join("unexpected.itf.json"), "{}\n").unwrap();
        }
        let got = DISPATCH.inputs(&replay, &source).unwrap_err().to_string();
        let matches = |expected: &str| {
            if name == "malformed" {
                expected
                    .split_once(": '#meta'")
                    .is_some_and(|(prefix, _)| got.starts_with(prefix))
            } else {
                got == expected
            }
        };
        assert!(matches(text(recorded)), "{name}: {got}");
        assert!(
            !matches(&format!("wrong {recorded:?}")),
            "a wrong refusal cannot match"
        );
    }
}
#[test]
fn a_later_failed_job_leaves_the_successful_jobs_unpublished() {
    let scratch = Scratch::new("test");
    let stub = scratch.0.join("stub");
    let output = scratch.0.join("out");
    fs::create_dir(&output).unwrap();
    let old = output.join("run_capRefusesSecond.itf.json");
    fs::write(&old, b"earlier trace").unwrap();
    write_script(
        &stub,
        r##"#!/bin/sh
set -eu
name=${PWD##*/}
case "$name" in
  run_capRefusesSecond|run_racingReservations) ;;
  *)
    test -f ../run_capRefusesSecond/run_capRefusesSecond.itf.json.new || exit 8
    test -f ../run_racingReservations/run_racingReservations.itf.json.new || exit 8
    exit 7 ;;
esac
while [ "$1" != --max-steps ]; do shift; done
row="{\"name\":\"$name\"}"
{ printf '{"#meta":{"format":"ITF"},"states":[%s' "$row"
  for i in $(seq "$2"); do printf ',%s' "$row"; done
  printf ']}\n'; } > quint.itf.json
"##,
    );
    let done = write(stub.as_os_str(), &output, "1");
    let row = &list(field(&RECORD, "traces"))[2];
    let third = text(&list(row)[0]);
    assert_eq!(done.status.code(), Some(1));
    assert!(done.stdout.is_empty());
    assert_eq!(
        done.stderr,
        format!("{TOOL}: {third}: Quint ended with exit status: 7\n").as_bytes()
    );
    let listed: Vec<_> = fs::read_dir(&output)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.as_encoded_bytes().ends_with(b".itf.json"))
        .collect();
    assert_eq!(listed, [old.file_name().unwrap()]);
    assert_eq!(fs::read(old).unwrap(), b"earlier trace");
    for trace in ["run_capRefusesSecond", "run_racingReservations"] {
        assert!(output.join(trace).join("quint.itf.json").is_file());
        assert!(
            !output
                .join(trace)
                .join(format!("{trace}.itf.json.new"))
                .exists()
        );
    }
}
