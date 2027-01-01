use super::{Departed, Roles, held, noted, phase_of, printed};
use crate::measure::bounds::COUNT_MAX;
use crate::measure::judge::{self, MEASURES};
use crate::measure::samples::{Departure, PhaseName, Samples};
use crate::measure::workload::Workload;

const GOLDEN: &str = include_str!("../../../tests/measure/samples.jsonl");
const WORKLOAD: &str = include_str!("../../../tests/measure/workload.json");

/// The golden workload's count of loaded keys: a key at or above it is a miss of the tape.
const POPULATION: u64 = 8;

fn workload() -> Workload {
    Workload::read(WORKLOAD.as_bytes()).expect("the golden workload reads")
}

fn read(text: &str) -> Samples {
    Samples::read(text.as_bytes()).expect("the file reads")
}

fn roles(load: bool, steady: bool, shift: u64) -> Roles {
    Roles {
        load,
        steady,
        shift,
    }
}

/// The golden samples file with the rows of the phases `emptied` taken out, each by its word, and
/// with `shift` added to each key at or above [`POPULATION`]: one file of a run that writes a
/// file a span.
fn of_roles(emptied: &[&str], shift: u64) -> String {
    let mut inside = false;
    let mut kept = String::new();
    for line in GOLDEN.lines() {
        if !line.starts_with('[') {
            let opens = |phase: &&str| line.starts_with(&format!("{{\"phase\":\"{phase}\",\"b"));
            inside = emptied.iter().any(opens);
            kept.push_str(&format!("{line}\n"));
            continue;
        }
        if inside {
            continue;
        }
        let mut fields: Vec<String> = line.split(',').map(str::to_owned).collect();
        let key: u64 = fields[4].parse().expect("a row's key");
        if key >= POPULATION {
            fields[4] = (key + shift).to_string();
        }
        kept.push_str(&format!("{}\n", fields.join(",")));
    }
    kept
}

/// The file of the load and the first span, and the file of a second span whose two misses stand
/// two above the tape's keys 8 and 9. Its lines: the header, the load's two, the steady's opening
/// line, a hit on line 5, the first miss on line 6 and that miss's fill on line 7, three hits,
/// and the second miss on line 11.
fn spans() -> (String, String) {
    let first = of_roles(&["saturation", "restart", "refill"], 0);
    let second = of_roles(&["load", "saturation", "restart", "refill"], 2);
    (first, second)
}

/// A run that writes a file a span leaves the phases it did not make with no row, and the second
/// span's misses take keys above the first's. `taped` refuses such a file: the restart of the
/// first holds no row, and the second lacks the load and holds other miss keys than the tape's.
/// `held` holds each file to the rows of its roles: the first as the load and the steady rows
/// with the tape's own keys, the second as the steady rows with each miss key two above the
/// tape's. It refuses the second file under a lower shift at its first miss, as no row of the
/// tape, and under a higher one as a key that the shift gives no row; the first file, whose
/// misses state the tape's own keys, under a shift above 0; a file read with a role it does not
/// hold at the tape's first row of that role; and a row in a phase that the roles do not name at
/// its line. A hold that read the roles and held no phase to the tape would pass each of those,
/// and one that left a key below the shift as it stands would pass the first file under a shift.
#[test]
fn a_file_of_one_span_is_held_to_the_rows_of_its_roles_and_to_no_row_elsewhere() {
    let workload = workload();
    let (first, second) = spans();
    let (first, second) = (read(&first), read(&second));
    let unrestarted = Departure::Missing {
        phase: PhaseName::Restart,
        section: "open",
        row: 0,
        key: 4,
    };
    assert_eq!(first.taped(&workload), Err(unrestarted), "premise");
    let unloaded = Departure::Missing {
        phase: PhaseName::Load,
        section: "load",
        row: 0,
        key: 0,
    };
    assert_eq!(second.taped(&workload), Err(unloaded.clone()), "premise");
    assert_eq!(held(&workload, &first, roles(true, true, 0)), Ok(()));
    assert_eq!(held(&workload, &second, roles(false, true, 2)), Ok(()));

    let untaped = |line: usize| Err(Departed::Taped(Departure::Untaped { line }));
    for shift in [0, 1] {
        let lower = held(&workload, &second, roles(false, true, shift));
        assert_eq!(lower, untaped(6), "a shift of {shift}");
    }
    let unshifted = |line: usize| Err(Departed::Unshifted { line });
    let higher = held(&workload, &second, roles(false, true, 3));
    assert_eq!(higher, unshifted(6), "a shift of 3");
    // The first file's first miss stands on line 14, behind the load's ten lines and a hit.
    for shift in [1, 2] {
        let raised = held(&workload, &first, roles(true, true, shift));
        assert_eq!(raised, unshifted(14), "a shift of {shift}");
    }
    let with_load = held(&workload, &second, roles(true, true, 2));
    assert_eq!(with_load, Err(Departed::Taped(unloaded)));
    let unheld = |line: usize| Err(Departed::Unheld { line });
    assert_eq!(held(&workload, &first, roles(false, true, 0)), unheld(3));
    assert_eq!(held(&workload, &first, roles(true, false, 0)), unheld(13));
    let saturation = GOLDEN.lines().position(|line| line.contains("saturation"));
    let saturation = saturation.expect("the golden file opens its saturation") + 2;
    let whole = held(&workload, &read(GOLDEN), roles(true, true, 0));
    assert_eq!(whole, unheld(saturation));
    let text = Departed::Unheld { line: 3 }.to_string();
    assert_eq!(
        text,
        "line 3: is a row of a phase that the file's roles do not name, and such a phase holds no row"
    );
}

/// A file of roles is held to the body size of each row. Every key of the golden workload is of
/// the class of 1,048,576 bytes. A row of a named phase that states the other class's size,
/// 4,096 bytes, is refused at its line: a fill of the load, and in the second span's file a hit,
/// a miss and the fill of that miss, whose key stands two above the tape's. `taped`, the rule of
/// the whole run's file, holds a row's key and not its size, and passes the whole golden file
/// with its first fill resized. A shift is taken off the keys that the file states, so no file
/// passes under a shift that raises a miss key of the tape past the largest key: a file whose two
/// misses both state the largest key is refused under the largest shift and the one below it, at
/// its first miss, and under the shift that gives its first miss the tape's key 8 at its second,
/// which the tape gives key 9. A hold that held a row's key alone would pass each resized row,
/// and the judge would print the rate of other bytes than the tape's; a hold that added the shift
/// to the tape's keys and stopped the sum at the largest key would pass the last file under each
/// of the three shifts.
#[test]
fn a_file_of_roles_is_held_to_each_row_s_size_and_passes_under_no_shift_past_the_largest_key() {
    let workload = workload();
    let resized = |text: &str, line: usize| {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let row = &mut lines[line - 1];
        assert!(
            row.contains(",1048576,"),
            "premise: a row of the class: {row}"
        );
        *row = row.replacen(",1048576,", ",4096,", 1);
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };
    let (first, second) = spans();
    let sized = |line: usize| Err(Departed::Sized { line });
    let load_and_steady = roles(true, true, 0);
    let other = held(&workload, &read(&resized(&first, 3)), load_and_steady);
    assert_eq!(other, sized(3));
    for line in [5, 6, 7] {
        let other = read(&resized(&second, line));
        assert_eq!(held(&workload, &other, roles(false, true, 2)), sized(line));
    }
    let whole = read(&resized(GOLDEN, 3));
    assert_eq!(
        whole.taped(&workload),
        Ok(()),
        "premise: the whole run's rule"
    );
    let text = Departed::Sized { line: 3 }.to_string();
    assert_eq!(
        text,
        "line 3: states another body size than the class of its tape's key holds, and a file of roles holds each row to that size"
    );

    let largest = u64::MAX.to_string();
    let at_largest = second
        .replace(",10,", &format!(",{largest},"))
        .replace(",11,", &format!(",{largest},"));
    assert_ne!(
        at_largest, second,
        "premise: the misses state the largest key"
    );
    let at_largest = read(&at_largest);
    let under = |shift: u64| held(&workload, &at_largest, roles(false, true, shift));
    for shift in [u64::MAX, u64::MAX - 1] {
        assert_eq!(
            under(shift),
            Err(Departed::Unshifted { line: 6 }),
            "{shift}"
        );
    }
    let untaped = |line: usize| Err(Departed::Taped(Departure::Untaped { line }));
    assert_eq!(under(u64::MAX - 8), untaped(11), "the second miss");
    assert_eq!(under(u64::MAX - 9), untaped(6), "the first miss");
}

/// The lines and the notes of a file of roles are those of its roles' phases alone, each line as
/// the judge renders it. The file holds the golden load and a steady of 400 hits and 400 filled
/// misses, which gives every steady measure its line, and no row in the last three phases, for
/// which the judge still renders first-recovered-hit. Under `steady` the five steady measures are
/// printed, under `load` the rate alone, under both the six, and each name of the judge's measures
/// has its phase. A selection that kept every line would print first-recovered-hit for a restart
/// that the run did not make, and one that took a steady measure for the load's would print it
/// under `load`.
#[test]
fn the_lines_and_the_notes_of_a_file_of_roles_are_those_of_its_roles_phases_alone() {
    let workload = workload();
    let mut lines: Vec<String> = GOLDEN.lines().take(12).map(str::to_owned).collect();
    assert!(
        lines[11].starts_with("{\"phase\":\"steady\",\"begin_us\":6000000}"),
        "premise"
    );
    for at in 0..400u64 {
        let due = 6_000_000 + at * 10;
        lines.push(format!(
            "[{due},{due},{},\"get\",0,1048576,\"hit\"]",
            due + 100 + at
        ));
        let key = POPULATION + at;
        lines.push(format!(
            "[{due},{due},{},\"get\",{key},1048576,\"miss\"]",
            due + 5
        ));
        let (start, end) = (due + 5, due + 55 + at);
        lines.push(format!(
            "[{due},{start},{end},\"fill\",{key},1048576,\"acked\"]"
        ));
    }
    lines.push("{\"phase\":\"steady\",\"end_us\":7000000}".to_owned());
    for (phase, command) in [
        ("saturation", ""),
        ("restart", ",\"command_us\":7000000"),
        ("refill", ",\"command_us\":7000000"),
    ] {
        lines.push(format!(
            "{{\"phase\":\"{phase}\",\"begin_us\":7000000{command}}}"
        ));
        lines.push(format!("{{\"phase\":\"{phase}\",\"end_us\":7000000}}"));
    }
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let verdict = judge::judge(&workload, &read(&text)).expect("the file is judged");
    let of_steady = [
        "hit-latency-p50",
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
    ];
    let rendered = verdict.text();
    let line_of = |name: &str| {
        let target = format!("\"made.{name}\"");
        let found = rendered.lines().find(|line| line.contains(&target));
        format!(
            "{}\n",
            found.unwrap_or_else(|| panic!("premise: the judge renders {name}"))
        )
    };
    assert!(
        rendered.contains("\"made.first-recovered-hit\""),
        "premise: {rendered}"
    );
    let steady: String = of_steady.iter().map(|name| line_of(name)).collect();
    let rate = line_of("fill-throughput");
    assert_eq!(printed(&verdict, roles(false, true, 0)), steady);
    assert_eq!(printed(&verdict, roles(true, false, 0)), rate);
    let both = printed(&verdict, roles(true, true, 0));
    assert_eq!(both.lines().count(), 6, "{both}");
    assert!(
        both.contains(rate.as_str()) && of_steady.iter().all(|name| both.contains(&line_of(name)))
    );
    assert!(
        MEASURES.iter().all(|name| phase_of(name).is_some()),
        "{MEASURES:?}"
    );
    assert_eq!(phase_of("another"), None);

    let notes: Vec<&String> = noted(&verdict, roles(false, true, 0)).collect();
    let counted = "phase steady: 0 refused and 0 error rows count for no measure";
    assert_eq!(notes, [counted], "the steady's notes");
    let notes: Vec<&String> = noted(&verdict, roles(true, false, 0)).collect();
    assert_eq!(
        notes,
        ["phase load: 0 refused and 0 error rows count for no measure"]
    );
    let unnamed = verdict
        .notes()
        .iter()
        .filter(|note| note.contains("restart"));
    assert!(unnamed.count() > 0, "premise: the judge notes the restart");
}

/// A file of the role `steady` alone is held behind a load that the tool makes of the tape, one
/// row a key, and a workload whose load holds more rows than one measure counts is refused for
/// that role ahead of the making. A hold that made the load whatever its length would write a
/// text of some 2^32 rows for the largest workload.
#[test]
fn a_load_longer_than_one_measure_counts_is_made_for_no_file_of_the_steady_alone() {
    let population = COUNT_MAX + 1;
    let stated = "\"population_objects\": 8";
    assert_eq!(WORKLOAD.matches(stated).count(), 1, "premise");
    let text = WORKLOAD.replacen(stated, &format!("\"population_objects\": {population}"), 1);
    let populous = Workload::read(text.as_bytes()).expect("the workload reads");
    let (_, second) = spans();
    let refused = held(&populous, &read(&second), roles(false, true, 2));
    assert_eq!(refused, Err(Departed::Populous { population }));
    let text = Departed::Populous { population }.to_string();
    assert!(
        text.contains("holds 33554433 rows, above the 33554432 of one measure"),
        "{text}"
    );
}
