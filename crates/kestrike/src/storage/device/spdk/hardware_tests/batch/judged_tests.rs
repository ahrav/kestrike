//! The checker's three reasons and three exits, each over a record in a state directory of the case's own, and the members of its result beside those of the cell's `check`.

use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use super::super::cell::exercise::{Scene, check};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, Ledger};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Composition, Event, Opening};
use super::super::cell::state;
use super::given::Given;
use super::judged::{judging, result, stood};
use super::record;
use super::requests::Row;
use super::run_tests::{Scratch, batch, shape};

const RUN: &str = "batch-7";
const CYCLE: u64 = 4;

pub(super) fn opened(open: Opened) -> OpenRecord {
    OpenRecord {
        open,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: Some(3),
        session: Some((3 << 32) + 4),
        owner_file: open == Opened::Warm,
        fallback: false,
        unproven: false,
        cut: None,
    }
}

pub(super) fn given(row: Row, state: &Path) -> Given {
    let base = Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        device: "/dev/nvme9n1".into(),
        bytes: shape(8).bytes,
        state: state.to_owned(),
        limit_s: 60,
        wc_manifest: "/etc/kestrike/wc".into(),
        launch: None,
    };
    Given {
        base,
        batch: batch(row, 7, (24, 64), 8),
        workload: "/etc/kestrike/workload.json".into(),
        kind: "ebs".to_owned(),
        workload_sha256: "5".repeat(64),
    }
}

/// The `BATCH` line `measure` prints for `row` over the batch of [`given`], and a `WORK` line.
pub(super) fn lines(row: Row) -> (String, &'static str) {
    let count = match row {
        Row::Fill => 24,
        Row::Hit => 64,
    };
    let word = row.word();
    let batch = format!(
        "BATCH {{\"row\": \"{word}\", \"seed\": 7, \"count\": {count}, \"concurrency\": 8}}"
    );
    (batch, "WORK 0a1b2c3d")
}

/// The record `measure` writes for a whole run of `row` whose counted work stood behind an open of `open`.
pub(super) fn written(row: Row, open: Opened) -> Value {
    let given = given(row, Path::new("/var/lib/kestrike/batch"));
    let (batch, work) = lines(row);
    let line = record::line(&given, &opened(open), (&batch, work), false);
    serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap()
}

/// Publishes `record` as the run's record in a fresh state directory, runs the checker on it and returns the directory, the status and the text printed.
fn judged(record: Option<&str>) -> (Scratch, i32, String) {
    let scratch = Scratch::new();
    if let Some(record) = record {
        let name = record::name(RUN, CYCLE);
        state::publish(scratch.path(), &name, record.as_bytes()).unwrap();
    }
    let (status, out) = judged_in(&[
        ("RUN", RUN.into()),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ]);
    (scratch, status, out)
}

fn judged_in(pairs: &[(&str, OsString)]) -> (i32, String) {
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let found = pairs.iter().find(|(held, _)| *held == short);
        found.map(|(_, value)| value.clone())
    };
    let mut out = Vec::new();
    let status = judging(&var, &mut out);
    (status, String::from_utf8(out).unwrap())
}

fn printed(out: &str) -> Value {
    let line = out
        .strip_prefix("\nRESULT ")
        .and_then(|line| line.strip_suffix('\n'));
    serde_json::from_str(line.expect("one RESULT line")).unwrap()
}

/// The record of a whole run is judged ok at exit 0, with the open's word, reason code and format version as the record holds them and no figure of a recovery.
#[test]
fn a_whole_run_s_record_reads_ok_with_the_open_ahead_of_its_counted_work() {
    for (row, open, word) in [
        (Row::Fill, Opened::Cold, "cold"),
        (Row::Hit, Opened::Warm, "warm"),
    ] {
        let record = written(row, open);
        let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
        let expected = serde_json::json!({
            "ok": true,
            "open": word,
            "reason_code": "Open",
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "first_hit_ms": null,
            "refill_s": null,
        });
        assert_eq!((status, printed(&out)), (0, expected), "{row:?}");
    }
    let mut other = written(Row::Hit, Opened::Warm);
    other["reason_code"] = "Kept".into();
    other["format_version"] = 7.into();
    let (_scratch, status, out) = judged(Some(&format!("{other}\n")));
    let result = printed(&out);
    let read = (status, &result["reason_code"], &result["format_version"]);
    assert_eq!(read, (0, &"Kept".into(), &7.into()), "the record's own");
    assert_eq!(result["ok"], true);
}

/// An output that refuses every write.
struct Shut;

impl std::io::Write for Shut {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A standard output that refuses the line gives exit 1, for a record that reads ok.
#[test]
fn an_output_that_refuses_the_result_line_exits_1() {
    let scratch = Scratch::new();
    let name = record::name(RUN, CYCLE);
    let whole = format!("{}\n", written(Row::Hit, Opened::Warm));
    state::publish(scratch.path(), &name, whole.as_bytes()).unwrap();
    let pairs = [
        ("RUN", OsString::from(RUN)),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ];
    assert_eq!(judged_in(&pairs).0, 0);
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let found = pairs.iter().find(|(held, _)| *held == short);
        found.map(|(_, value)| value.clone())
    };
    assert_eq!(judging(&var, &mut Shut), 1);
}

/// The reason `judged:lines`: a record that lacks a printed line, whose `BATCH` line holds no object of the record's row, or whose `WORK` line holds another text than eight lowercase hexadecimal digits reads not ok at exit 0, and that reason stands ahead of the open's. A digest of eight zeros is a digest.
#[test]
fn a_record_with_a_line_absent_or_an_empty_work_digest_reads_judged_lines() {
    let lacking: [(&str, Value); 17] = [
        ("batch", Value::Null),
        ("batch", "WORK 0a1b2c3d".into()),
        ("batch", "BATCH ".into()),
        ("batch", "BATCH 7".into()),
        ("batch", "BATCH [\"hit\"]".into()),
        ("batch", "BATCH {\"seed\": 7}".into()),
        ("batch", "BATCH {\"row\": \"fill\"}".into()),
        ("batch", "BATCH{\"row\": \"hit\"}".into()),
        ("work", Value::Null),
        ("work", "WORK ".into()),
        ("work", "WORK".into()),
        ("work", 7.into()),
        ("work", "WORK         ".into()),
        ("work", "WORK 0a1b2c3".into()),
        ("work", "WORK 0a1b2c3d4".into()),
        ("work", "WORK 0a1b2c3g".into()),
        ("work", "WORK 0A1B2C3D".into()),
    ];
    for (member, value) in lacking {
        for open in [Opened::Warm, Opened::Cold] {
            let mut record = written(Row::Hit, open);
            record[member] = value.clone();
            let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
            let result = printed(&out);
            let read = (status, &result["ok"], &result["reason_code"]);
            let lines = (0, &false.into(), &"judged:lines".into());
            assert_eq!(read, lines, "{member}: {value}");
            assert_eq!(result["open"], open.word());
        }
    }
    let mut zero = written(Row::Hit, Opened::Warm);
    zero["work"] = "WORK 00000000".into();
    let (_scratch, status, out) = judged(Some(&format!("{zero}\n")));
    assert_eq!((status, &printed(&out)["ok"]), (0, &true.into()), "zeros");
    let mut gone = written(Row::Fill, Opened::Cold);
    gone.as_object_mut().unwrap().remove("work");
    let (_scratch, status, out) = judged(Some(&format!("{gone}\n")));
    assert_eq!(
        (status, &printed(&out)["reason_code"]),
        (0, &"judged:lines".into())
    );
}

/// The reason `judged:open`: row `hit` behind another open than warm, and row `fill` behind another than cold, read not ok at exit 0 with the open's word and format version.
#[test]
fn a_row_behind_another_open_than_it_asks_reads_judged_open() {
    let other = [
        (Row::Hit, Opened::Cold),
        (Row::Hit, Opened::Refused),
        (Row::Fill, Opened::Warm),
        (Row::Fill, Opened::Refused),
    ];
    for (row, open) in other {
        let record = written(row, open);
        let (_scratch, status, out) = judged(Some(&format!("{record}\n")));
        let expected = serde_json::json!({
            "ok": false,
            "open": open.word(),
            "reason_code": "judged:open",
            "format_version": crate::storage::recovery::BLOCK_VERSION,
            "first_hit_ms": null,
            "refill_s": null,
        });
        assert_eq!((status, printed(&out)), (0, expected), "{row:?} {open:?}");
    }
}

/// The reason `judged:cut`: where no readable record of the run and cycle stands, the checker prints no line, says `judged:cut` with the record's name and exits 1. A cut run leaves no record; a record of another cycle, a text that is no object, an entry that is no regular file, an unknown row and an open with no word are each unreadable.
#[test]
fn no_readable_record_of_the_cycle_exits_1_with_no_line() {
    let (scratch, status, out) = judged(None);
    assert_eq!((status, out.as_str()), (1, ""), "no record");
    let name = record::name(RUN, CYCLE);
    let cut = format!("judged:cut: no readable {name} stands");
    assert_eq!(stood(scratch.path(), &name), Err(cut));
    let whole = written(Row::Hit, Opened::Warm);
    let mut unknown = whole.clone();
    unknown["row"] = "load".into();
    let mut wordless = whole.clone();
    wordless["open"] = Value::Null;
    let mut unversioned = whole.clone();
    unversioned["format_version"] = "1".into();
    let texts = [
        String::new(),
        "[]\n".to_owned(),
        format!("{whole}").replacen('{', "", 1),
        format!("{unknown}\n"),
        format!("{wordless}\n"),
        format!("{unversioned}\n"),
    ];
    for text in texts {
        let (_scratch, status, out) = judged(Some(&text));
        assert_eq!((status, out.as_str()), (1, ""), "{text}");
    }
    let scratch = Scratch::new();
    let pairs = |cycle: u64| {
        [
            ("RUN", OsString::from(RUN)),
            ("CYCLE", cycle.to_string().into()),
            ("STATE", scratch.path().into()),
        ]
    };
    let name = record::name(RUN, CYCLE + 1);
    state::publish(scratch.path(), &name, format!("{whole}\n").as_bytes()).unwrap();
    assert_eq!(
        judged_in(&pairs(CYCLE)),
        (1, String::new()),
        "another cycle's record"
    );
    assert_eq!(judged_in(&pairs(CYCLE + 1)).0, 0);
    std::fs::create_dir(scratch.path().join(record::name(RUN, CYCLE))).unwrap();
    assert_eq!(
        judged_in(&pairs(CYCLE)),
        (1, String::new()),
        "a directory at the name"
    );
    let name = record::name(RUN, CYCLE);
    let failed = format!("judged:cut: no readable {name} stands: InvalidData");
    assert_eq!(
        stood(scratch.path(), &name),
        Err(failed),
        "the read's error"
    );
}

const OWN: &str = include_str!("judged.rs");

/// The case ignores the signal of a file-size limit ahead of the checker's write, so a standard output at its size limit gives exit 1 and no death by the signal: the case ends the process with the status of `command`, which calls the cell's `limits_as_errors` and, behind its success alone, `judging` on standard output. `judging`, which the harness's cases call, changes no disposition.
#[test]
fn the_case_ignores_the_file_size_signal_ahead_of_the_checker_s_write() {
    let body = |from: &str| {
        let text = &OWN[OWN.find(from).unwrap_or_else(|| panic!("{from}"))..];
        let text = &text[..text.find("\n}\n").expect("the body's end")];
        text.split_whitespace().collect::<String>()
    };
    let command = body("\nfn command(");
    let limited = "{matchlimits_as_errors(){Ok(())=>judging(var,&mutPrinted),Err(reason)=>{";
    assert!(command.contains(limited), "{command}");
    assert!(command.ends_with("2}}"), "{command}");
    let case = body("\nfn judged() {");
    let ended = "{entered();std::process::exit(command(&|name|std::env::var_os(name)));";
    assert!(case.ends_with(ended), "{case}");
    assert!(!body("\npub(super) fn judging(").contains("limits_as_errors"));
    assert_eq!(OWN.matches("limits_as_errors()").count(), 1);
    assert_eq!(OWN.matches("judging(var, ").count(), 1, "one call");
}

/// A missing or refused variable exits 2 with no line.
#[test]
fn a_refused_variable_of_the_checker_exits_2_with_no_line() {
    let scratch = Scratch::new();
    let name = record::name(RUN, CYCLE);
    let whole = format!("{}\n", written(Row::Hit, Opened::Warm));
    state::publish(scratch.path(), &name, whole.as_bytes()).unwrap();
    let given = [
        ("RUN", OsString::from(RUN)),
        ("CYCLE", CYCLE.to_string().into()),
        ("STATE", scratch.path().into()),
    ];
    assert_eq!(judged_in(&given).0, 0);
    for at in 0..given.len() {
        let mut lacking = given.to_vec();
        lacking.remove(at);
        assert_eq!(judged_in(&lacking), (2, String::new()), "{}", given[at].0);
    }
    let refused = [
        ("RUN", "a run"),
        ("CYCLE", "-1"),
        ("STATE", "relative/state"),
    ];
    for (name, value) in refused {
        let mut other = given.to_vec();
        other.retain(|(held, _)| *held != name);
        other.push((name, value.into()));
        assert_eq!(judged_in(&other), (2, String::new()), "{name}");
    }
}

/// The result of the cell's `check` for a refused open with no owner to ask: the object whose members the cell's result line prints.
fn cell_result() -> Value {
    let scratch = Scratch::new();
    let pattern = Pattern::new(7, 4, shape(8).classes, &[1, 1, 1]).unwrap();
    let header = Header::new(RUN, CYCLE, 7, 4);
    let mut book = Book::create(scratch.path(), &header).unwrap();
    let ledger = Ledger {
        header,
        lines: Vec::new(),
    };
    let open = Opening {
        open: Opened::Refused,
        reason_code: "store".to_owned(),
        generation: None,
        session: None,
        owner_file: false,
        run: RUN.to_owned(),
        cycle: CYCLE,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Fixture,
    };
    let scene = Scene {
        pattern: &pattern,
        open: &open,
        clean: false,
        event: Event::Plain,
        peer: None,
        start_us: None,
    };
    check(&scene, (ledger, &mut book), None, &mut || None).unwrap()
}

/// `RESULT` holds the members of the cell's own `check`, the six that the cell's result line states, and prints them in the order the cell's line prints them.
#[test]
fn the_result_holds_the_six_members_of_the_cell_s_check_in_its_order() {
    let members = [
        "ok",
        "open",
        "reason_code",
        "format_version",
        "first_hit_ms",
        "refill_s",
    ];
    let names = |value: &Value| -> Vec<String> {
        let object = value.as_object().expect("an object");
        object.keys().cloned().collect()
    };
    let stated = |text: &str| -> Vec<&str> {
        let place = |name: &&str| text.find(&format!("\"{name}\":")).expect(name);
        let mut placed = members.to_vec();
        placed.sort_by_key(place);
        placed
    };
    let cell = cell_result();
    let mut literal = members.map(str::to_owned).to_vec();
    literal.sort();
    assert_eq!(names(&cell), literal, "the cell's check");
    for (row, open) in [(Row::Hit, Opened::Warm), (Row::Fill, Opened::Warm)] {
        let record = format!("{}\n", written(row, open));
        let own = result(&record::read(&record).unwrap());
        assert_eq!(names(&own), names(&cell), "{row:?}");
        let (_scratch, status, out) = judged(Some(&record));
        assert_eq!(status, 0);
        assert_eq!(
            stated(&out),
            stated(&cell.to_string()),
            "{row:?}: the printed order"
        );
    }
}
