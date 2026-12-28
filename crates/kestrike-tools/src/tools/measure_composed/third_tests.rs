use std::path::Path;

use super::{ACKED, Composed};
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

/// A reader that takes exactly the fourteen members refuses the first text, and one that takes any fifteenth member reads the last two.
#[test]
fn a_phase_line_of_the_planned_turn_reads_with_its_count_of_waits_and_with_no_other_fifteenth_member()
 {
    let golden = golden();
    let steady = "\"rows\":7,\"writes_failed\":0}";
    let waited = changed(
        &golden,
        steady,
        "\"rows\":7,\"waits\":3,\"writes_failed\":0}",
    );
    let read = Composed::read(sealed(&waited).as_bytes()).unwrap();
    let plain = Composed::read(sealed(&golden).as_bytes()).unwrap();
    assert_eq!(
        read.phases, plain.phases,
        "the count changes no other member"
    );
    for other in [
        "\"rows\":7,\"waits\":\"3\",\"writes_failed\":0}",
        "\"rows\":7,\"waits\":null,\"writes_failed\":0}",
        "\"rows\":7,\"waited\":3,\"writes_failed\":0}",
        "\"rows\":7,\"waits\":3,\"waits\":3,\"writes_failed\":0}",
    ] {
        assert_eq!(
            refusal(&changed(&golden, steady, other)),
            "line 10",
            "{other}"
        );
    }
    let alone = changed(&golden, "\"held\":3,", "\"waits\":3,");
    assert_eq!(refusal(&alone), "line 10", "waits in the place of held");
}
