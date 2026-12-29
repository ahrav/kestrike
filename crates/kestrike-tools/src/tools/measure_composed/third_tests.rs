use std::path::Path;

use super::{ACKED, Composed, FillsName};
use crate::measure::samples::PHASES;

const GOLDEN: &str = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/composed.jsonl";

fn golden() -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(top.join(GOLDEN)).unwrap_or_else(|error| panic!("{GOLDEN}: {error}"))
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn sealed(text: &str) -> String {
    let zeros = "0".repeat(64);
    format!("{text}{{\"composed_sha256\":\"{zeros}\",\"samples_sha256\":\"{zeros}\"}}\n")
}

fn refusal(text: &str) -> String {
    match Composed::read(sealed(text).as_bytes()) {
        Ok(read) => panic!("the text is read: {:?}", read.run),
        Err(refused) => refused,
    }
}

#[test]
fn the_golden_text_reads_to_its_run_line_its_five_phases_and_their_rows() {
    let golden = golden();
    let read = Composed::read(sealed(&golden).as_bytes()).unwrap();
    assert_eq!(read.sealed.bytes, golden.len());
    assert_eq!(read.sealed.composed_sha256, "0".repeat(64));
    let run = &read.run;
    assert_eq!(
        (run.run.as_str(), run.kind.as_str(), run.seed),
        ("made-run-1", "made-composed", 34)
    );
    assert_eq!(
        [
            run.retired_units,
            run.reserve_units,
            run.low_units,
            run.attach_budget_bytes
        ],
        [150, 1, 249, 268_435_456]
    );
    let names: Vec<_> = read.phases.iter().map(|phase| phase.name).collect();
    assert_eq!(names, PHASES);
    let rows: Vec<usize> = read.phases.iter().map(|phase| phase.rows.len()).collect();
    assert_eq!(rows, [0, 7, 0, 8, 0]);
    let steady = &read.phases[1];
    let acked = |replace: bool| {
        let counted = |row: &&super::Row| row.replace == replace && row.outcome == ACKED;
        steady.rows.iter().filter(counted).count() as u64
    };
    assert_eq!([acked(false), acked(true)], [3, 4]);
    assert_eq!([steady.ended[2][ACKED], steady.ended[3][ACKED]], [3, 4]);
    let looked = [1, 3].map(|at| (read.phases[at].held, read.phases[at].absent));
    assert_eq!(looked, [(3, 0), (0, 1)], "steady and the restart");
    assert_eq!(read.phases[3].history, 9);
    assert!(read.phases.iter().all(|phase| phase.elapsed_us.is_some()));
}

#[test]
fn a_text_of_another_form_order_or_row_is_refused_at_its_line() {
    let golden = golden();
    let run = changed(&golden, "\"form\":1,", "\"form\":2,");
    assert_eq!(refusal(&run), "line 1");
    let more = changed(
        &golden,
        "{\"attach_budget_bytes\"",
        "{\"another\":1,\"attach_budget_bytes\"",
    );
    assert_eq!(refusal(&more), "line 1");
    let digest = changed(
        &golden,
        "\"workload_sha256\":\"43f2",
        "\"workload_sha256\":\"43F2",
    );
    assert_eq!(refusal(&digest), "line 1");
    let order = changed(&golden, "\"phase\":\"steady\"", "\"phase\":\"saturation\"");
    assert_eq!(
        refusal(&order),
        "line 10: the phase stands out of its order"
    );
    let row = "[5190166,5191250,5192250,\"invalidate\",5,200000,\"acked\"]";
    for other in [
        "[5190166,5191250,5192250,\"remove\",5,200000,\"acked\"]",
        "[5190166,5191250,5192250,\"invalidate\",5,200000,\"hit\"]",
        "[5191251,5191250,5192250,\"invalidate\",5,200000,\"acked\"]",
        "[5190166,5192251,5192250,\"invalidate\",5,200000,\"acked\"]",
        "[5190166,5191250,5192250,\"invalidate\",5,200000]",
        "[5190166,5191250,5192250,\"invalidate\",\"5\",200000,\"acked\"]",
    ] {
        assert_eq!(refusal(&changed(&golden, row, other)), "line 4", "{other}");
    }
    for (from, to) in [
        (
            "{\"open\":{\"calls\":2258,\"us\":564500}}",
            "{\"opened\":{\"calls\":2258,\"us\":564500}}",
        ),
        (
            "{\"open\":{\"calls\":2258,\"us\":564500}}",
            "{\"open\":{\"calls\":0,\"us\":564500}}",
        ),
    ] {
        assert_eq!(refusal(&changed(&golden, from, to)), "line 20", "{to}");
    }
    let past = changed(
        &golden,
        "{\"open\":{\"calls\":2258,\"us\":564500}}",
        "{\"open\":{\"calls\":2258,\"us\":2838501}}",
    );
    assert!(
        Composed::read(sealed(&past).as_bytes()).is_ok(),
        "a phase's last call can end behind the reading that ends its span"
    );
    let thirteen = changed(&golden, "\"held\":3,", "");
    assert_eq!(refusal(&thirteen), "line 10", "a phase line with no held");
    let behind = format!("{golden}{row}\n");
    assert_eq!(refusal(&behind), "a row stands behind the last phase line");
    let unended = golden.strip_suffix('\n').unwrap();
    assert_eq!(refusal(unended), "the last line states no digests");
    let unsealed = Composed::read(golden.as_bytes()).map(|read| read.run);
    assert_eq!(unsealed, Err("the last line states no digests".to_owned()));
    let null = changed(&golden, "\"elapsed_us\":2838500", "\"elapsed_us\":null");
    let read = Composed::read(sealed(&null).as_bytes()).unwrap();
    assert_eq!(read.phases[3].elapsed_us, None);
}

/// A reader that takes exactly the fourteen members refuses the first text, one that takes any fifteenth member reads the wrong forms, and one that strips the count takes a file whose lines are of two turns.
#[test]
fn a_file_of_the_planned_turn_reads_with_each_line_s_waits_and_with_no_other_added_member() {
    let golden = golden();
    let ending = "\"writes_failed\":0}";
    assert_eq!(golden.matches(ending).count(), 5, "the five phase lines");
    let waited = golden.replace(ending, "\"waits\":3,\"writes_failed\":0}");
    let read = Composed::read(sealed(&waited).as_bytes()).unwrap();
    let plain = Composed::read(sealed(&golden).as_bytes()).unwrap();
    let mut unwaited = read.phases.clone();
    for phase in &mut unwaited {
        assert_eq!(phase.waits, [Some(3), None, None], "{:?}", phase.name);
        phase.waits = [None; 3];
    }
    assert_eq!(unwaited, plain.phases, "the count changes no other member");
    assert!(read.waited() && !plain.waited());
    let both = golden.replace(
        ending,
        "\"waits\":3,\"record_waits\":1,\"writes_failed\":0}",
    );
    let read = Composed::read(sealed(&both).as_bytes()).unwrap();
    assert!((read.phases.iter()).all(|phase| phase.waits == [Some(3), Some(1), None]));
    let unmeant = golden.replace(
        ending,
        "\"unmeant_misses\":0,\"waits\":3,\"record_waits\":1,\"writes_failed\":0}",
    );
    let read = Composed::read(sealed(&unmeant).as_bytes()).unwrap();
    assert!((read.phases.iter()).all(|phase| phase.waits == [Some(3), Some(1), Some(0)]));

    let steady = "\"rows\":7,\"waits\":3,\"writes_failed\":0}";
    for other in [
        "\"rows\":7,\"waits\":\"3\",\"writes_failed\":0}",
        "\"rows\":7,\"waits\":null,\"writes_failed\":0}",
        "\"rows\":7,\"waited\":3,\"writes_failed\":0}",
        "\"rows\":7,\"waits\":3,\"waits\":3,\"writes_failed\":0}",
        "\"rows\":7,\"record_waits\":3,\"writes_failed\":0}",
        "\"rows\":7,\"waits\":3,\"record_waits\":\"1\",\"writes_failed\":0}",
    ] {
        assert_eq!(
            refusal(&changed(&waited, steady, other)),
            "line 10",
            "{other}"
        );
    }
    let alone = changed(&golden, "\"held\":3,", "\"waits\":3,");
    assert_eq!(refusal(&alone), "line 10", "waits in the place of held");
    let two = "the phase line states waits, record_waits or unmeant_misses where a phase line ahead of it states none, or none where one does: a file holds the phase lines of one turn";
    let one = changed(
        &golden,
        "\"rows\":7,\"writes_failed\":0}",
        "\"rows\":7,\"waits\":3,\"writes_failed\":0}",
    );
    assert_eq!(refusal(&one), format!("line 10: {two}"));
    let fewer = changed(&waited, steady, "\"rows\":7,\"writes_failed\":0}");
    assert_eq!(refusal(&fewer), format!("line 10: {two}"));
}

const FILLS_LOAD: &str = include_str!("fixtures/fills-load.jsonl");
const FILLS_READS: &str = include_str!("fixtures/fills-reads.jsonl");

fn behind(text: &str, line: usize, added: &str) -> String {
    let mut lines = String::new();
    for (at, held) in text.split_inclusive('\n').enumerate() {
        lines.push_str(held);
        if at + 1 == line {
            lines.push_str(added);
        }
    }
    lines
}

#[test]
fn a_phase_of_fills_reads_behind_the_load_and_behind_the_saturation_with_its_causes_by_name() {
    let golden = golden();
    let both = behind(&behind(&golden, 11, FILLS_READS), 2, FILLS_LOAD);
    let read = Composed::read(sealed(&both).as_bytes()).unwrap();
    let names: Vec<_> = read.phases.iter().map(|phase| phase.name).collect();
    assert_eq!(names, PHASES);
    let rows: Vec<usize> = read.phases.iter().map(|phase| phase.rows.len()).collect();
    assert_eq!(rows, [0, 7, 0, 8, 0]);
    let [load, reads] = &read.fills[..] else {
        panic!("two phases of fills: {:?}", read.fills);
    };
    assert_eq!(
        (load.name, load.issued, load.acked, load.refused),
        (FillsName::Load, 903, 900, 3)
    );
    assert_eq!((load.restarted, load.caused, load.evicted), (62, 65, 880));
    assert_eq!(
        (load.fill_bytes, load.elapsed_us),
        (61_430_400, Some(120_004_512))
    );
    assert_eq!((load.writes_failed, load.maintain_us), (0, 41_000));
    let causes: Vec<(&str, u64)> = (load.causes.iter())
        .map(|(cause, count)| (cause.as_str(), *count))
        .collect();
    assert_eq!(
        causes,
        [
            ("reserve CleanReserve", 40),
            ("reserve ObjectSlotsFull", 2),
            ("reserve PayloadFull", 7),
            ("reserve RetiredPressure", 11),
            ("unrepeated", 5)
        ]
    );
    assert_eq!(
        (reads.name, reads.issued, reads.acked, reads.refused),
        (FillsName::Reads, 250, 250, 0)
    );
    assert_eq!(reads.causes, [("reserve RetiredPressure".to_owned(), 4)]);
    assert_eq!((reads.fill_bytes, reads.evicted), (17_062_400, 245));

    let sampled = changed(
        &golden,
        "\"phase\":\"restart\",\"refused\":{}",
        "\"phase\":\"restart\",\"refused\":{\"begin InProgress\":2,\"revoked\":3}",
    );
    let restart = &Composed::read(sealed(&sampled).as_bytes()).unwrap().phases[3];
    assert_eq!(
        restart.causes,
        [
            ("begin InProgress".to_owned(), 2),
            ("revoked".to_owned(), 3)
        ]
    );
    assert_eq!((restart.refused, restart.revoked), (5, 3));

    let three: String = golden.split_inclusive('\n').take(11).collect();
    for (text, fills) in [(three.clone(), 0), (format!("{three}{FILLS_READS}"), 1)] {
        let read = Composed::read(sealed(&text).as_bytes()).unwrap();
        let names: Vec<_> = read.phases.iter().map(|phase| phase.name).collect();
        assert_eq!(names, PHASES[..3], "a file that ends behind the saturation");
        assert_eq!(read.fills.len(), fills);
    }
}

#[test]
fn a_phase_of_fills_at_another_place_a_second_time_behind_a_row_or_of_another_form_is_refused() {
    let golden = golden();
    let order = |line: usize| format!("line {line}: the phase stands out of its order");
    let row = "[5023500,5024250,5026500,\"replace\",0,4096,\"acked\"]\n";
    let back = changed(FILLS_LOAD, "\"fills-load\"", "\"fills-back\"");
    for (line, added, refused) in [
        (10, FILLS_LOAD.to_owned(), order(11)),
        (11, FILLS_LOAD.to_owned(), order(12)),
        (2, FILLS_READS.to_owned(), order(3)),
        (10, FILLS_READS.to_owned(), order(11)),
        (20, FILLS_READS.to_owned(), order(21)),
        (21, FILLS_READS.to_owned(), order(22)),
        (2, format!("{FILLS_LOAD}{FILLS_LOAD}"), order(4)),
        (11, format!("{FILLS_READS}{FILLS_READS}"), order(13)),
        (11, format!("{FILLS_READS}{FILLS_LOAD}"), order(13)),
        (2, format!("{row}{FILLS_LOAD}"), "line 4".to_owned()),
        (2, back.clone(), order(3)),
        (10, back.clone(), order(11)),
        (2, format!("{FILLS_LOAD}{back}{back}"), order(5)),
        (2, format!("{back}{FILLS_LOAD}"), order(3)),
    ] {
        let placed = behind(&golden, line, &added);
        assert_eq!(refusal(&placed), refused, "behind line {line}");
    }
    let led = behind(&golden, 2, &format!("{FILLS_LOAD}{back}"));
    let read = Composed::read(sealed(&led).as_bytes()).unwrap();
    let names: Vec<_> = read.fills.iter().map(|fills| fills.name).collect();
    assert_eq!(names, [FillsName::Load, FillsName::Back]);
    let ahead = format!("{}{}", FILLS_LOAD, golden.split_once('\n').unwrap().1);
    let first = golden.split_inclusive('\n').next().unwrap();
    assert_eq!(refusal(&format!("{first}{ahead}")), order(2));
    let counted_row = changed(FILLS_LOAD, "\"rows\":0", "\"rows\":1");
    let with_its_row = behind(&golden, 2, &format!("{row}{counted_row}"));
    assert_eq!(refusal(&with_its_row), "line 4", "a row the line counts");

    for (from, to) in [
        ("\"fill_bytes\":61430400,", ""),
        ("\"fill_bytes\":61430400,", "\"fill_bytes\":\"61430400\","),
        (
            "\"fill_bytes\":61430400,",
            "\"fill_bytes\":61430400,\"filled\":1,",
        ),
        ("\"restarted\":62,", ""),
        ("\"open\":0,", "\"open\":1,"),
        ("\"rows\":0,", "\"rows\":1,"),
        ("\"held\":0,", "\"held\":1,"),
        ("\"history\":0,", "\"history\":1,"),
        ("{\"absent\":0,", "{\"absent\":1,"),
        ("\"fill\":903,\"get\":0,", "\"fill\":903,\"get\":1,"),
        (
            "\"invalidate\":0,\"replace\":0}",
            "\"invalidate\":1,\"replace\":0}",
        ),
        (
            "\"invalidate\":0,\"replace\":0}",
            "\"invalidate\":0,\"replace\":1}",
        ),
        ("\"acked\":900,\"error\":0,", "\"acked\":900,\"error\":1,"),
        (
            "\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":3}",
            "\"hit\":1,\"mismatched\":0,\"miss\":0,\"refused\":3}",
        ),
        (
            "\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":3}",
            "\"hit\":0,\"mismatched\":1,\"miss\":0,\"refused\":3}",
        ),
        (
            "\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":3}",
            "\"hit\":0,\"mismatched\":0,\"miss\":1,\"refused\":3}",
        ),
        (
            "\"refused\":3},\"get\":{\"acked\":0,",
            "\"refused\":3},\"get\":{\"acked\":1,",
        ),
        ("\"unrepeated\":5}", "\"unrepeated\":\"5\"}"),
        ("\"phase\":\"fills-load\"", "\"phase\":\"fills\""),
    ] {
        let other = behind(&golden, 2, &changed(FILLS_LOAD, from, to));
        assert_eq!(refusal(&other), "line 3", "{to}");
    }
    let sampled = changed(
        &golden,
        "\"evicted\":0,\"held\":3,",
        "\"evicted\":0,\"fill_bytes\":0,\"held\":3,",
    );
    assert_eq!(
        refusal(&sampled),
        "line 10",
        "a sampled phase with fill_bytes"
    );
    let null = changed(
        FILLS_LOAD,
        "\"elapsed_us\":120004512",
        "\"elapsed_us\":null",
    );
    let read = Composed::read(sealed(&behind(&golden, 2, &null)).as_bytes()).unwrap();
    assert_eq!(read.fills[0].elapsed_us, None);
}
