//! The characterization's parts that run without a device: the eight lines over the judge's lines of a recorded fio output, the two tool runs and the run's end over a stand-in for the tools, and the refusals of the class, of fio's variable and of a recorded binding.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::inputs::{CLASSES, Inputs};
use super::super::cell::measure::clock_us;
use super::super::cell::record::Binding;
use super::super::cell::tools::{Tools, sha256_of};
use super::characterize::{
    JOB, Judged, OUTPUT, RAW, RECEIPT, Raw, class_admitted, fio_of, printed, unbound, under_targets,
};
use super::measure_tests::inputs;
use super::relay::{CAPTURED, NONE};
use super::tenure_tests::Dir;

/// A recorded output of fio 3.32 for the tools' golden workload, of kind `made`, and the seven lines `measure-judge fio` prints for it: both are the tools' own golden files, which that judge's cases hold to each other.
const OUTPUT_RECORDED: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/fio.json");
const RAW_LINES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/raw-measures.txt");

/// The eight lines of the recorded output: the five rows of the arm "none" and the three of the capture arm, each with the figures of its raw counterpart in [`RAW_LINES`] and the member.
const EIGHT: [&str; 8] = [
    r#"MEASURE {"target": "made.hit-latency-p50", "value": 1.581, "low": 1.581, "high": 1.581, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p99", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-throughput", "value": 1046485120, "low": 524288000, "high": 1258291200, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.fill-latency-p99", "value": 3.883, "low": 3.883, "high": 3.883, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.fill-throughput", "value": 657847880, "low": 648758272, "high": 671088640, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p50-capture", "value": 1.581, "low": 1.581, "high": 1.581, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p99-capture", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-throughput-capture", "value": 1046485120, "low": 524288000, "high": 1258291200, "members": {"warm_install_run": 1048576}}"#,
];

fn raw_lines() -> Vec<String> {
    RAW_LINES.lines().map(str::to_owned).collect()
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', r"'\''"))
}

/// The inputs of a characterization in `state`: those of the measure's cases under the class `characterization`, with a device node that names no file.
fn characterizing(state: &Path) -> Inputs {
    Inputs {
        class: "characterization".to_owned(),
        ..inputs(state, false)
    }
}

/// Writes a stand-in for the tools at `inputs.top`. Each run adds its words to `words`, a line a run. As `fio-run` it refuses a name that stands, as the tool does, and otherwise writes a job text, the recorded output and a receipt under the three names it was handed, and exits `statuses.0`. As `fio` it prints `lines` and exits `statuses.1`.
fn stand_in(inputs: &Inputs, lines: &str, statuses: (i32, i32)) {
    let state = &inputs.state;
    std::fs::write(state.join("recorded.json"), OUTPUT_RECORDED).unwrap();
    std::fs::write(state.join("judge.out"), lines).unwrap();
    let named = |name: &str| quoted(&state.join(name));
    let (words, recorded, judge) = (named("words"), named("recorded.json"), named("judge.out"));
    let (run, judged) = statuses;
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> {words}\nword=\"$2\"\njob=; output=; receipt=\n\
         while [ $# -gt 1 ]; do\n  case \"$1\" in --job) job=\"$2\";; --output) output=\"$2\";; --receipt) receipt=\"$2\";; esac\n  shift\ndone\n\
         case \"$word\" in\n  fio-run)\n    for name in \"$job\" \"$output\" \"$receipt\"; do [ -e \"$name\" ] && exit 1; done\n    \
         echo '[prefill]' > \"$job\"; cat {recorded} > \"$output\"; echo '{{\"form\": 1}}' > \"$receipt\"\n    exit {run};;\n  \
         fio) cat {judge}; exit {judged};;\n  *) exit 2;;\nesac\n"
    );
    std::fs::write(&inputs.top, script).unwrap();
}

fn words(state: &Path) -> Vec<String> {
    let words = std::fs::read_to_string(state.join("words"));
    words.map_or(Vec::new(), |words| {
        words.lines().map(str::to_owned).collect()
    })
}

fn tools() -> Result<Tools, String> {
    Tools::pinned(Path::new("/bin/sh")).map_err(|_| "unpinned".to_owned())
}

/// The run's end over `inputs` with the real clock and a limit ten minutes ahead, and fio at a path that names no file: the stand-in starts no fio.
fn ended(inputs: &Inputs, tools: &Result<Tools, String>) -> super::super::cell::record::Ended {
    let raw = Raw {
        inputs,
        kind: "made",
        tools,
        fio: Path::new("/made/fio"),
        sealing: None,
        limit_us: clock_us().unwrap() + 600_000_000,
        install_run: 1 << 20,
    };
    raw.ended(json!({"run": inputs.run}), &mut clock_us)
}

/// Each raw figure is printed under the id of the row it bounds, with its own value, low and high and with the member: the five rows of the arm "none" in the order the measure case prints them, then the three rows of the capture arm with the figures of their twins. The two raw lines that bound no row of the kind are dropped, and a judge that printed no line of a row's counterpart gives no line at all.
#[test]
fn the_raw_lines_of_a_recorded_output_stand_under_the_eight_target_ids_with_the_member() {
    let raw = raw_lines();
    assert_eq!(raw.len(), 7, "the judge's seven raw lines");
    assert_eq!(under_targets(&raw, "made", 1 << 20).unwrap(), EIGHT);
    for dropped in ["raw-read-p90", "raw-read-large-p99"] {
        assert!(raw.iter().any(|line| line.contains(dropped)), "{dropped}");
        assert!(
            !EIGHT.iter().any(|line| line.contains(dropped)),
            "{dropped}"
        );
    }
    for (_, counterpart) in RAW {
        let lacking: Vec<String> = (raw.iter())
            .filter(|line| !line.contains(&format!(".{counterpart}\"")))
            .cloned()
            .collect();
        assert_eq!(lacking.len(), 6, "{counterpart}");
        let refused = under_targets(&lacking, "made", 1 << 20);
        let why = format!("measure-judge printed no line of {counterpart}");
        assert_eq!(refused, Err(why));
    }
    assert!(
        under_targets(&raw, "io2", 1 << 20).is_err(),
        "lines of another kind"
    );
}

/// The rows the characterization prints are the kind's eight: its five measures are the arm "none"'s, in that arm's order, and its capture rows are the capture arm's three.
#[test]
fn the_characterization_s_rows_are_the_rows_of_the_measure_case_s_two_arms() {
    let rows: Vec<&str> = RAW.iter().map(|(measure, _)| *measure).collect();
    assert_eq!(rows, NONE);
    assert!(CAPTURED.iter().all(|measure| rows.contains(measure)));
    let raw: Vec<&str> = RAW.iter().map(|(_, counterpart)| *counterpart).collect();
    let reads = |measure: &&str| measure.starts_with("raw-read-");
    let writes = |measure: &&str| measure.starts_with("raw-write-");
    assert!(raw[..3].iter().all(reads) && raw[3..].iter().all(writes));
}

/// A run over a recorded fio output prints the eight lines and `RECORD`. `fio-run` is handed the workload, the device's node, fio's path and the run's three names in the state directory, and `fio` the workload, the output and the receipt, with no targets file. The record keeps what its driver stated and adds the three names, the digests of the output and the receipt as they stand, the judge's seven lines, the count of the lines and exit 0.
#[test]
fn a_run_over_a_recorded_fio_output_prints_the_eight_lines_and_its_record() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    stand_in(&inputs, RAW_LINES, (0, 0));
    let ended = ended(&inputs, &tools());
    assert_eq!(
        (ended.exit, &ended.measures[..]),
        (0, &EIGHT.map(str::to_owned)[..])
    );

    let named = |name: &str| format!("{name}.made-run-1.1");
    let at = |name: &str| state.path().join(named(name));
    let (workload, device) = (inputs.workload.display(), inputs.device.display());
    let (job, output, receipt) = (at(JOB), at(OUTPUT), at(RECEIPT));
    let (job, output, receipt) = (job.display(), output.display(), receipt.display());
    let run = format!(
        "measure-judge fio-run --workload {workload} --device {device} --fio /made/fio --job {job} --output {output} --receipt {receipt}"
    );
    let judge =
        format!("measure-judge fio --workload {workload} --output {output} --receipt {receipt}");
    assert_eq!(words(state.path()), [run, judge]);

    let record = &ended.record;
    let digest = |name: &str| sha256_of(&std::fs::read(at(name)).unwrap());
    assert_eq!(digest(OUTPUT), sha256_of(OUTPUT_RECORDED.as_bytes()));
    let raw = json!({
        "job": named(JOB),
        "output": named(OUTPUT),
        "receipt": named(RECEIPT),
        "output_sha256": digest(OUTPUT),
        "receipt_sha256": digest(RECEIPT),
        "lines": raw_lines(),
    });
    assert_eq!(record["raw"], raw);
    let stated = ["run", "measures", "cut", "limit", "exit"].map(|member| &record[member]);
    let expected = [
        &json!("made-run-1"),
        &json!(8),
        &Value::Null,
        &Value::Null,
        &json!(0),
    ];
    assert_eq!(stated, expected);
    assert!(record.get("load_end").is_some(), "{record}");

    let mut out = Vec::new();
    assert_eq!(printed(&ended, &mut out), 0);
    let mut text: String = EIGHT.iter().map(|line| format!("\n{line}\n")).collect();
    text.push_str(&format!("\nRECORD {record}\n"));
    assert_eq!(String::from_utf8(out).unwrap(), text);
}

/// A run that a tool ends prints `RECORD` and no line, with exit 1 and what ended it under `cut`: a `fio-run` that exits otherwise than 0, behind which no judge starts; a judge that exits otherwise than 0, that prints a line the cell refuses, or that prints no line of a row's counterpart; tools whose image was refused; and a name of the run that stands, which `fio-run` refuses with nothing removed.
#[test]
fn a_run_that_a_tool_ends_prints_its_record_and_no_line_with_exit_1() {
    let lacking: String = (RAW_LINES.lines())
        .filter(|line| !line.contains("raw-write-rate"))
        .map(|line| format!("{line}\n"))
        .collect();
    let unformed = RAW_LINES.replace("\"low\"", "\"least\"");
    let cases: [(&str, (i32, i32), &str, usize); 4] = [
        (RAW_LINES, (1, 0), "measure-judge fio-run exited 1", 1),
        (RAW_LINES, (0, 3), "measure-judge fio exited 3", 2),
        (
            &lacking,
            (0, 0),
            "measure-judge printed no line of raw-write-rate",
            2,
        ),
        (&unformed, (0, 0), "measure-judge printed \"MEASURE", 2),
    ];
    for (lines, statuses, why, runs) in cases {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        stand_in(&inputs, lines, statuses);
        let ended = ended(&inputs, &tools());
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{why}");
        let record = &ended.record;
        let cut = record["cut"].as_str().unwrap();
        assert!(cut.starts_with(why), "{why}: {cut}");
        assert_eq!(
            (&record["exit"], &record["measures"]),
            (&json!(1), &json!(0))
        );
        assert_eq!(record["limit"], Value::Null, "{why}");
        assert_eq!(words(state.path()).len(), runs, "{why}");
        let mut out = Vec::new();
        assert_eq!(printed(&ended, &mut out), 1);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text, format!("\nRECORD {record}\n"), "{why}");
    }

    let state = Dir::new();
    let inputs = characterizing(state.path());
    stand_in(&inputs, RAW_LINES, (0, 0));
    let unpinned = ended(&inputs, &Err("the tools binary: its seal".to_owned()));
    assert_eq!(unpinned.record["cut"], "the tools binary: its seal");
    assert_eq!((unpinned.exit, words(state.path()).len()), (1, 0));

    let earlier = state.path().join(format!("{RECEIPT}.made-run-1.1"));
    std::fs::write(&earlier, "an earlier run's").unwrap();
    let again = ended(&inputs, &tools());
    assert_eq!(again.record["cut"], "measure-judge fio-run exited 1");
    assert_eq!(again.record["raw"]["lines"], Value::Null);
    assert_eq!(std::fs::read(&earlier).unwrap(), b"an earlier run's");
}

/// A run whose limit has passed starts no tool: it ends with exit 1, the runner's refusal under `cut` and the limit's note. A run whose two tools ended inside the limit and whose reading behind them lies past it prints no line either, and states the judge's lines with the limit's note.
#[test]
fn a_run_at_or_past_its_limit_prints_no_line_and_states_the_limit() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    stand_in(&inputs, RAW_LINES, (0, 0));
    let tools = tools();
    let now = clock_us().unwrap();
    let raw = Raw {
        inputs: &inputs,
        kind: "made",
        tools: &tools,
        fio: Path::new("/made/fio"),
        sealing: None,
        limit_us: now,
        install_run: 1 << 20,
    };
    let ended = raw.ended(json!({}), &mut clock_us);
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(
        ended.record["cut"],
        "cell-raw: the limit passed ahead of its start"
    );
    let noted = |record: &Value| {
        record["limit"]
            .as_str()
            .is_some_and(|note| note.contains("fio"))
    };
    assert!(noted(&ended.record), "{}", ended.record);
    assert_eq!(words(state.path()).len(), 0, "no tool started");

    let judged = || Judged {
        lines: raw_lines(),
        output_sha256: "0".repeat(64),
        receipt_sha256: "1".repeat(64),
    };
    let inside = raw.concluded(json!({}), Ok(judged()), false);
    assert_eq!((inside.exit, inside.measures.len()), (0, 8), "the control");
    assert_eq!(inside.record["limit"], Value::Null);
    let late = raw.concluded(json!({}), Ok(judged()), true);
    assert_eq!((late.exit, late.measures.len()), (1, 0));
    assert_eq!(
        late.record["cut"],
        "the limit passed behind the judge's run"
    );
    assert_eq!(late.record["raw"]["lines"], json!(raw_lines()));
    assert!(noted(&late.record), "{}", late.record);
}

/// The class `characterization` is this case's and no other class is: each class of the cell is taken by exactly one of the module's two cases that read it, the raw volume's by this one and the cache's three by the case `measure`.
#[test]
fn the_class_characterization_is_this_case_s_alone_and_the_measure_case_takes_the_others() {
    for class in CLASSES {
        let raw = class_admitted(class).is_ok();
        let cache = super::measure::class_admitted(class).is_ok();
        assert_eq!(raw, class == "characterization", "{class}");
        assert_ne!(raw, cache, "{class}: one case takes it");
    }
    let refused = class_admitted("baseline").unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_CLASS: "), "{refused}");
}

/// fio's variable gives the program's path and the digest of its file. It is refused by its name where it is unset, relative, at a name the cell's run writes in the state directory, a directory, a file with no execute bit, or absent.
#[test]
fn fio_s_variable_names_a_regular_executable_file_outside_the_cell_s_names() {
    let (state, held) = (Dir::new(), Dir::new());
    let executable = |path: &Path, mode: u32| {
        std::fs::write(path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let fio = held.path().join("fio");
    executable(&fio, 0o755);
    let plain = held.path().join("plain");
    executable(&plain, 0o644);
    let record = state.path().join("cell-record");
    executable(&record, 0o755);
    let read = |value: Option<OsString>| {
        fio_of(
            &|name| {
                (name == "KESTRIKE_CELL_FIO")
                    .then(|| value.clone())
                    .flatten()
            },
            state.path(),
        )
    };
    let given = |path: &Path| read(Some(path.as_os_str().to_owned()));
    assert_eq!(given(&fio), Ok((fio.clone(), sha256_of(b"#!/bin/sh\n"))));
    let refused = Err("KESTRIKE_CELL_FIO".to_owned());
    assert_eq!(read(None), refused, "unset");
    assert_eq!(read(Some("fio".into())), refused, "relative");
    assert_eq!(given(&record), refused, "a name of the cell's run");
    assert_eq!(given(held.path()), refused, "a directory");
    assert_eq!(given(&plain), refused, "no execute bit");
    assert_eq!(given(&held.path().join("absent")), refused, "absent");
    let gone = fio_of(&|_| Some(fio.clone().into()), &state.path().join("absent"));
    assert_eq!(gone, Err("KESTRIKE_CELL_STATE".to_owned()));
}

/// The case runs where the cell's probe read no binding on record, and is refused by the device's variable at every other step of that probe: a bound volume and a stale record alike.
#[test]
fn a_volume_with_a_binding_on_record_is_refused_by_the_device_s_variable() {
    assert_eq!(unbound(Binding::Bind), Ok(()));
    for step in [Binding::Reuse, Binding::RemoveThenBind, Binding::Refuse] {
        let refused = unbound(step).unwrap_err();
        assert!(refused.starts_with("KESTRIKE_CELL_DEVICE: "), "{step:?}");
    }
}
