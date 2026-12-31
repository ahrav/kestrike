//! The command on what a driver's file states at each phase's two bounds and on the cap of its
//! throughput lines: the record's two readings of the port's six counts with each count's
//! difference, the note on the client's GET retries beside each latency line, the earlier
//! form of the file, the flag of the client class's sustained rate, the two caps and the
//! figure ahead of the cap in the record, also where a row gives no line, the bound of a
//! driven workload's sizes, and a header that names the count of the poll's
//! turns.

use std::fs;

use super::super::super::fixtures::{
    CLASS, Desk, SEED, SUSTAINED, WIDE, WORKLOAD, admitted, driver, driver_for, earlier, errored,
    gate, gate_of, held, noted, recorded, retried, rows, text,
};
use super::super::super::rows::ROWS;
use super::{figures, kind_rows, targets};
use crate::json::Value;
use crate::measure::workload::{WEIGHT_SUM_MAX, Workload};
use crate::tools::measure_drive::Plan;

/// `line`, a phase line of the fixture, with `to` in the place of its one `from`.
fn stating(line: &str, from: &str, to: &str) -> String {
    assert_eq!(line.matches(from).count(), 1, "{from} in {line}");
    line.replace(from, to)
}

/// The record of a driver's file holds, for each of its three phases, the port's six counts as
/// the phase's opening line states them, as its closing line does, and each count's
/// difference. The fixture's port counts 7 more of its second count over the load, 2 more of
/// its sixth over the steady phase and 3 more of its first over the saturation, and moves no
/// other count. The load runs at the workload's concurrency of 4, and the record states that
/// count beside the phase's readings. The read-back's two lines and the client's own counters
/// of a phase line enter no member of the record.
///
/// A count that one line states as `null` is missing by itself: the record states `null` for
/// it and for its difference and each other count as before. A count that stands lower behind
/// the phase than ahead of it has no difference either, and neither has one that is missing
/// ahead. None of these moves a line, a note or another member of the record but the digest of
/// the file's bytes.
#[test]
fn the_record_holds_each_phase_s_two_readings_of_the_port_and_each_count_s_difference() {
    let desk = Desk::new();
    let driver = driver();
    let (base, record) = recorded(&desk, &driver, "base.json");
    let counters = concat!(
        r#"{"load": {"begin": [0, 0, 0, 0, 0, 0], "end": [0, 7, 0, 0, 0, 0], "#,
        r#""difference": [0, 7, 0, 0, 0, 0]}, "#,
        r#""steady": {"begin": [0, 7, 0, 0, 0, 0], "end": [0, 7, 0, 0, 0, 2], "#,
        r#""difference": [0, 0, 0, 0, 0, 2]}, "#,
        r#""saturation": {"begin": [0, 7, 0, 0, 0, 2], "end": [3, 7, 0, 0, 0, 2], "#,
        r#""difference": [3, 0, 0, 0, 0, 0]}}"#,
    );
    assert_eq!(held(&record, &["counters"]), counters);
    assert_eq!(held(&record, &["in_flight", "load"]), "4");
    let Value::Object(members) = &record else {
        panic!("{record:?} is no object");
    };
    let named = |name: &str| members.iter().any(|(key, _)| *key == name);
    assert!(!named("handle_counters") && !named("read_back") && !named("poll_turns"));
    let unread = "\"the owner's port is not read in a driven run: an owner reports no counters to \
                  a client, and the members of the run's order stand for the owner's side\"";
    assert_eq!(held(&record, &["owner_port"]), unread);

    let (load, steady, saturation) = (
        rows(&driver, "load"),
        rows(&driver, "steady"),
        rows(&driver, "saturation"),
    );
    // One count missing by itself on the steady phase's closing line; one count that falls
    // over the saturation; one count missing on the load's opening line.
    let changes = [
        (steady.end, "[0,7,0,0,0,2]", "[0,7,null,0,0,2]"),
        (saturation.end, "[3,7,0,0,0,2]", "[3,6,0,0,0,2]"),
        (load.start - 1, "[0,0,0,0,0,0]", "[null,0,0,0,0,0]"),
    ];
    let mut lines = driver.clone();
    for (at, from, to) in changes {
        lines[at] = stating(&lines[at], from, to);
    }
    let (ended, changed) = recorded(&desk, &lines, "changed.json");
    assert_eq!((&ended.out, &ended.err), (&base.out, &base.err));
    let counters = concat!(
        r#"{"load": {"begin": [null, 0, 0, 0, 0, 0], "end": [0, 7, 0, 0, 0, 0], "#,
        r#""difference": [null, 7, 0, 0, 0, 0]}, "#,
        r#""steady": {"begin": [0, 7, 0, 0, 0, 0], "end": [0, 7, null, 0, 0, 2], "#,
        r#""difference": [0, 0, null, 0, 0, 2]}, "#,
        r#""saturation": {"begin": [0, 7, 0, 0, 0, 2], "end": [3, 6, 0, 0, 0, 2], "#,
        r#""difference": [3, null, 0, 0, 0, 0]}}"#,
    );
    assert_eq!(held(&changed, &["counters"]), counters);
    assert_eq!(held(&changed, &["in_flight", "load"]), "4");
    // No other member of the record moves but the digest of the file's bytes.
    let (Value::Object(record), Value::Object(changed)) = (record, changed) else {
        panic!("a record is no object");
    };
    let differing = record
        .iter()
        .zip(changed.iter())
        .filter(|(one, other)| one != other);
    let differing: Vec<String> = differing.map(|((key, _), _)| key.to_string()).collect();
    assert_eq!(differing, ["samples_sha256", "counters"]);
    assert_eq!(record.len(), changed.len());
}

/// Beside each latency line it prints from a driver's file the command gives one note on
/// standard error, behind its other notes, that names the row and the steady phase and states
/// how far the client's counter `fetch.get_retries` rose over that phase: the closing line's
/// reading less the opening line's, 3 in the fixture. The note stands for a printed latency
/// line alone: beside a targets file of one latency row and one throughput row it is given
/// once. A rise of 0 is stated as 0. The rise is unknown, and stated in that word, where the
/// closing line or the opening line does not name the counter and where the later reading is
/// the lower: a count that was not read is never 0. No such change moves a line
/// or another note.
#[test]
fn a_latency_line_s_note_states_the_rise_of_the_client_s_get_retries_or_that_it_is_unknown() {
    let desk = Desk::new();
    let driver = driver();
    let base = desk.lines(&driver, &[]);
    assert_eq!(targets(&base.out), kind_rows(&ROWS));
    let others = noted(&base);
    assert_eq!(base.err[others.len()..], retried(&ROWS[..5], "is 3"));

    let two = r#"{"kind":"io2-served","targets":[{"id":"io2-served.hit-latency-p99"},{"id":"io2-served.fill-throughput"}]}"#;
    let targets_file = desk.put("targets.json", two);
    let selected = desk.lines(
        &driver,
        &["--targets", targets_file.to_str().expect("UTF-8")],
    );
    assert_eq!(selected.code, 0, "{:?}", selected.err);
    let retries = selected
        .err
        .iter()
        .filter(|note| note.contains("fetch.get_retries"));
    let retries: Vec<&String> = retries.collect();
    assert_eq!(
        retries,
        retried(&[ROWS[2]], "is 3").iter().collect::<Vec<_>>()
    );

    let steady = rows(&driver, "steady");
    let (opening, closing) = (steady.start - 1, steady.end);
    let named = "\"fetch.get_retries\":";
    for (at, from, to, rise) in [
        (
            closing,
            "\"fetch.get_retries\":3,",
            "\"fetch.get_retries\":0,",
            "is 0",
        ),
        (closing, "\"fetch.get_retries\":3,", "", "is unknown"),
        (opening, "\"fetch.get_retries\":0,", "", "is unknown"),
        (
            opening,
            "\"fetch.get_retries\":0,",
            "\"fetch.get_retries\":4,",
            "is unknown",
        ),
        (closing, named, "\"fetch.put_retries\":", "is unknown"),
    ] {
        let mut lines = driver.clone();
        lines[at] = stating(&lines[at], from, to);
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, &ended.out), (0, &base.out), "{to}");
        let notes: Vec<String> = others
            .iter()
            .cloned()
            .chain(retried(&ROWS[..5], rise))
            .collect();
        assert_eq!(ended.err, notes, "{from} to {to:?}");
    }
}

/// A driver's file of the earlier form, whose phase lines state a stamp alone and which holds
/// no line of the read-back, reads as that form: the command prints the lines it prints from
/// the same rows in the form that states counters, the record's `counters` is `null` where the
/// other record states the port's readings, and each latency line's note states the rise of
/// the GET retries as unknown. The two records differ in no other member but the digest of
/// the file's bytes.
#[test]
fn a_driver_s_file_of_the_earlier_form_gives_the_same_lines_and_states_no_counters() {
    let desk = Desk::new();
    let driver = driver();
    let (base, stated) = recorded(&desk, &driver, "stated.json");
    let unstated = earlier(&driver);
    assert_eq!(
        unstated.len() + 2,
        driver.len(),
        "the read-back's two lines"
    );
    assert!(!text(&unstated).contains("counters"), "a stamp alone");
    let (ended, record) = recorded(&desk, &unstated, "unstated.json");
    assert_eq!(ended.out, base.out);
    let others = noted(&base);
    let notes: Vec<String> = others
        .into_iter()
        .chain(retried(&ROWS[..5], "is unknown"))
        .collect();
    assert_eq!(ended.err, notes);
    assert_eq!(held(&record, &["counters"]), "null");
    let (Value::Object(stated), Value::Object(record)) = (stated, record) else {
        panic!("a record is no object");
    };
    let differing = stated
        .iter()
        .zip(record.iter())
        .filter(|(one, other)| one != other);
    let differing: Vec<String> = differing.map(|((key, _), _)| key.to_string()).collect();
    assert_eq!(differing, ["samples_sha256", "counters"]);
    assert_eq!(stated.len(), record.len());
    // The cap holds the lines of the earlier form as it holds the other's: at the kind's rate
    // both files print the same lines, the fill line at its cap of 453,357,029.
    let capped = desk.lines(&driver, &[SUSTAINED, CLASS]);
    let earlier_capped = desk.lines(&unstated, &[SUSTAINED, CLASS]);
    assert_eq!(earlier_capped.out, capped.out);
    assert_eq!(line_of(&earlier_capped.out, ROWS[6])[0], 453_357_029.0);
}

/// The command refuses a driver's file by its count of the poll's turns, one fault of each
/// kind: the count taken off the load's opening line, the count taken off the steady phase's
/// closing line, and the saturation's closing count, 7,000 in the fixture, set one under its
/// opening line's 6,000. Each call ends at exit 1 with one sentence on standard error that
/// names the file, the line, the phase and the fault, an empty standard output and no entry at
/// the record's path, with `--record` and without it. The fixture itself, whose eight phase lines each state a count that
/// rises by a thousand, gives its seven lines and its record; so does the file whose
/// saturation closes on the count it opened with, since a count that does not fall is taken.
///
/// The case rejects a command that reads the count for nothing, which gives each of the three
/// files its seven lines at exit 0.
#[test]
fn the_command_refuses_a_driver_s_file_by_its_count_of_the_poll_s_turns() {
    let desk = Desk::new();
    let driver = driver();
    let (base, _) = recorded(&desk, &driver, "counted.json");
    assert_eq!(base.out.lines().count(), 7, "{}", base.out);
    let (load, steady, saturation) = (
        rows(&driver, "load"),
        rows(&driver, "steady"),
        rows(&driver, "saturation"),
    );
    let path = desk.path("samples.jsonl");
    let record = desk.path("refused.json");
    let recorded_at = ["--record", record.to_str().expect("UTF-8")];
    // The place of the changed phase line, the count it states in the fixture, what the case
    // puts in its place, and the fault; the line's number is the place counted from 1.
    let faults = [
        (
            load.start - 1,
            ",\"poll_turns\":0}",
            "}",
            "is the opening line of the phase load and states no poll_turns",
        ),
        (
            steady.end,
            ",\"poll_turns\":3000}",
            "}",
            "is the closing line of the phase steady and states no poll_turns",
        ),
        (
            saturation.end,
            ",\"poll_turns\":7000}",
            ",\"poll_turns\":5999}",
            "is the closing line of the phase saturation whose poll_turns, 5999, stands under the \
             6000 of its opening line",
        ),
    ];
    for (at, from, to, fault) in faults {
        let mut lines = driver.clone();
        lines[at] = stating(&lines[at], from, to);
        let line = at + 1;
        let refusal = format!("measure-pair: {path:?}: line {line}: {fault}");
        for words in [&[][..], &recorded_at[..]] {
            let ended = desk.lines(&lines, words);
            assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
            assert_eq!(ended.err, std::slice::from_ref(&refusal));
            let entry =
                fs::symlink_metadata(&record).expect_err("a refused input creates no record");
            assert_eq!(entry.kind(), std::io::ErrorKind::NotFound, "{entry}");
        }
    }
    let mut level = driver.clone();
    let closing = saturation.end;
    level[closing] = stating(
        &level[closing],
        ",\"poll_turns\":7000}",
        ",\"poll_turns\":6000}",
    );
    let (ended, _) = recorded(&desk, &level, "level.json");
    assert_eq!(ended.out, base.out);
}

/// The hit gate's file is the comparison arm's, and the kind's rule asks no count of the
/// poll's turns of it: the file's form holds no phase line and states no such count. The
/// command reads it as it did, its four hit-latency lines at exit 0 and its record, with and
/// without a rate, so the rule on a driver's counts stands behind the choice of the file's
/// form.
///
/// The case rejects a command that holds a file to a driver's counts ahead of that choice,
/// which refuses the hit gate's file.
#[test]
fn the_hit_gate_s_file_states_no_count_and_gives_its_lines_and_its_record() {
    let desk = Desk::new();
    let gate = text(&gate());
    assert!(!gate.contains("poll_turns") && !gate.contains("\"phase\""));
    let record = desk.path("gate.json");
    let recorded_at = ["--record", record.to_str().expect("UTF-8")];
    let ended = desk.given(gate.as_bytes(), &recorded_at);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS[..4]));
    let written = fs::read_to_string(&record).expect("the record stands");
    assert!(written.starts_with("{\"form\": \"hit-gate\""), "{written}");
    assert_eq!(
        desk.given(gate.as_bytes(), &[SUSTAINED, CLASS]).out,
        ended.out
    );
}

/// The value, the low and the high of the line of `row` in `out`.
fn line_of(out: &str, row: &str) -> [f64; 3] {
    let target = format!("io2-served.{row}");
    let found = out.lines().map(figures).find(|(found, _)| *found == target);
    found
        .unwrap_or_else(|| panic!("{out} holds no line of {row}"))
        .1
}

/// Beside a driver's file the command is given the client class's sustained rate, and each
/// throughput line prints the lesser of its phase's figure and the row's cap for its value,
/// its low and its high. At 3,750,000,000 bits a second and the kind's four classes, which the
/// fixture workload holds, the caps are 454,865,233 bytes a second for hits and 453,357,029
/// for fills, as the rule's text works them. The fixture's load carries its 64 fills in 670
/// microseconds, a figure far above the fill cap in each tenth of its span, so
/// `fill-throughput` prints the cap for its value, its low and its high; its saturation
/// carries 392 hits in a second, a figure under the hit
/// cap, so `hit-throughput` prints as it does beside a rate that caps nothing. The record
/// states the rate as given and, for each of the three phases in the file's order, the
/// applicable cap and the phase's figure ahead of the cap: for the load and the saturation the
/// row's cap and the value the line prints beside the wide rate, and for the steady phase,
/// which gives no throughput line, the hits' cap and the body bytes a second of its hits. The
/// fixture's steady phase holds 2,401 hits, 514 of 8,192 bytes, 740 of 15,743, 675 of 241,011
/// and 472 of 8,076, which are 182,354,805 body bytes over its span of 8,050,000
/// microseconds: 22,652,770 bytes a second, rounded down. No latency line and no note moves
/// with the rate.
///
/// The caps follow the rate: at twice the kind's rate they are 909,730,466 and 906,714,058,
/// and the fill line prints the second; at 8,000,000 bits a second they are 970,379 and
/// 967,161, under every figure of both lines, and both lines print their caps. Four rates
/// made from the fixture's own figures put one cap between two figures of one line: the hits'
/// cap between the hit line's value and its high and between its low and its value, and the
/// fills' cap in the same two places of the fill line. Each figure of a line is held to the
/// cap by itself: a line whose high alone stands above the cap keeps its value and its low.
#[test]
fn each_throughput_line_prints_the_lesser_of_its_figure_and_its_cap_with_the_figure_in_the_record()
{
    let desk = Desk::new();
    let driver = driver();
    let (wide, record) = recorded(&desk, &driver, "wide.json");
    let (hit, fill) = (line_of(&wide.out, ROWS[5]), line_of(&wide.out, ROWS[6]));
    assert_eq!(held(&record, &["sustained_bits_per_second"]), WIDE);
    // The steady phase's hits stand under the hits' cap, as the saturation's do.
    let throughput = |load: u64, hits: u64| {
        format!(
            "{{\"load\": {{\"cap\": {load}, \"uncapped\": {}}}, \
             \"steady\": {{\"cap\": {hits}, \"uncapped\": 22652770}}, \
             \"saturation\": {{\"cap\": {hits}, \"uncapped\": {}}}}}",
            fill[0], hit[0]
        )
    };
    // At the wide rate of 10^12 bits a second the caps are 125,000,000,000 * 273,022 / 281,356
    // and / 282,292, above every figure of the fixture.
    let stated = throughput(120_895_207_799, 121_297_395_470);
    assert_eq!(held(&record, &["throughput"]), stated);

    // Four rates more, each made from the fixture's own figures so that one cap stands between
    // two figures of one line, with both caps by the rule's two wire costs of the kind's mix,
    // 281,356 and 282,292 bytes for 273,022 of body: the rate that puts the cap of the wire
    // cost `wire` midway between `one` and `other`.
    let placed = |one: f64, other: f64, wire: u128| {
        let between = (one as u128 + other as u128) / 2;
        let rate = between * 8 * wire / 273_022 + 8;
        let by_rule = |wire: u128| (rate * 273_022 / (8 * wire)) as u64;
        (rate.to_string(), by_rule(281_356), by_rule(282_292))
    };
    assert!(hit[1] < hit[0] && hit[0] < hit[2], "{hit:?}");
    assert!(fill[1] < fill[0] && fill[0] < fill[2], "{fill:?}");
    let hit_high = placed(hit[0], hit[2], 281_356);
    let hit_value = placed(hit[1], hit[0], 281_356);
    let fill_value = placed(fill[1], fill[0], 282_292);
    let fill_high = placed(fill[0], fill[2], 282_292);
    // Each cap stands where its rate was made to put it.
    let within = |cap: u64, low: f64, high: f64| low < cap as f64 && (cap as f64) < high;
    assert!(within(hit_high.1, hit[0], hit[2]), "{hit_high:?}");
    assert!(within(hit_value.1, hit[1], hit[0]), "{hit_value:?}");
    assert!(within(fill_value.2, fill[1], fill[0]), "{fill_value:?}");
    assert!(within(fill_high.2, fill[0], fill[2]), "{fill_high:?}");
    let rates = [
        (CLASS.to_owned(), 454_865_233u64, 453_357_029u64),
        ("7500000000".to_owned(), 909_730_466, 906_714_058),
        ("8000000".to_owned(), 970_379, 967_161),
        hit_high,
        hit_value,
        fill_value,
        fill_high,
    ];
    // The rates put a cap in each of its places against each line: above the line's high,
    // where the line prints as it does uncapped; between its value and its high, where the
    // high alone prints the cap; between its low and its value, where the value and the high
    // print the cap and the low its own figure; and under its low, where all three print the
    // cap.
    assert!(
        hit[2] < 454_865_233.0 && fill[1] > 453_357_029.0,
        "{hit:?} {fill:?}"
    );
    assert!(hit[1] > 970_379.0, "{hit:?}");
    for (rate, hit_cap, fill_cap) in rates {
        let rate = rate.as_str();
        let path = desk.path(&format!("capped-{rate}.json"));
        let words = [SUSTAINED, rate, "--record", path.to_str().expect("UTF-8")];
        let ended = desk.lines(&driver, &words);
        assert_eq!((ended.code, &ended.err), (0, &wide.err), "{rate}");
        assert_eq!(targets(&ended.out), kind_rows(&ROWS), "{rate}");
        let (hit_cap, fill_cap) = (hit_cap as f64, fill_cap as f64);
        let capped = |line: [f64; 3], cap: f64| line.map(|figure| figure.min(cap));
        assert_eq!(line_of(&ended.out, ROWS[5]), capped(hit, hit_cap), "{rate}");
        assert_eq!(
            line_of(&ended.out, ROWS[6]),
            capped(fill, fill_cap),
            "{rate}"
        );
        let latency = |out: &str| out.lines().take(5).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(latency(&ended.out), latency(&wide.out), "{rate}");
        let record = fs::read_to_string(&path).expect("the record stands");
        let record = crate::json::parse_unique(&record).expect("the record is JSON");
        assert_eq!(held(&record, &["sustained_bits_per_second"]), rate);
        let stated = throughput(fill_cap as u64, hit_cap as u64);
        assert_eq!(held(&record, &["throughput"]), stated, "{rate}");
    }
}

/// A driver's file is read beside the sustained rate alone: without the flag it is refused by
/// its path at exit 1, with standard output empty and no record created, and the refusal
/// stands ahead of every refusal of the lines behind the file's header. Beside the hit gate's
/// file, whose form
/// holds no throughput row, the flag is taken and changes no line, no note and no byte of the
/// record. A value of the flag that is no whole number above 0 is a usage fault at exit 2, and
/// so is the flag given twice; the least whole number above 0, a rate of 1, is taken.
#[test]
fn a_driver_s_file_without_the_sustained_rate_is_refused_and_the_gate_s_file_takes_the_flag() {
    let desk = Desk::new();
    let path = desk.path("samples.jsonl");
    let refusal = format!(
        "measure-pair: {path:?}: a driver's file is read beside --sustained-bits-per-second, \
         the client class's sustained rate, and the words give none"
    );
    let record = desk.path("refused.json");
    let recorded_at = ["--record", record.to_str().expect("UTF-8")];
    let mut unread = driver();
    unread[1] = "{}".to_owned();
    for lines in [driver(), unread, earlier(&driver())] {
        for words in [&[][..], &recorded_at[..]] {
            let ended = desk.given(text(&lines).as_bytes(), words);
            assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
            assert_eq!(ended.err, std::slice::from_ref(&refusal));
        }
        let entry = fs::symlink_metadata(&record).expect_err("a refused input creates no record");
        assert_eq!(entry.kind(), std::io::ErrorKind::NotFound, "{entry}");
    }

    let gate = text(&gate());
    let plain = desk.given(gate.as_bytes(), &[]);
    assert_eq!(plain.code, 0, "{:?}", plain.err);
    assert_eq!(desk.given(gate.as_bytes(), &[SUSTAINED, CLASS]), plain);
    // The bound of the flag's value is 0 itself: a rate of 1 is no usage fault.
    assert_eq!(desk.given(gate.as_bytes(), &[SUSTAINED, "1"]), plain);
    let records = [
        ("gate-plain.json", &[][..]),
        ("gate-rate.json", &[SUSTAINED, CLASS][..]),
    ];
    let records = records.map(|(name, rate)| {
        let path = desk.path(name);
        let words = [rate, &["--record", path.to_str().expect("UTF-8")][..]].concat();
        assert_eq!(desk.given(gate.as_bytes(), &words), plain, "{name}");
        fs::read_to_string(&path).expect("the record stands")
    });
    assert_eq!(records[0], records[1]);

    let takes = "measure-pair: --sustained-bits-per-second takes a whole number above 0\n";
    for value in [
        "0",
        "+5",
        "-1",
        "1.5",
        "3750000000b",
        "",
        "18446744073709551616",
    ] {
        let ended = desk.given(gate.as_bytes(), &[SUSTAINED, value]);
        assert_eq!((ended.code, ended.out.as_str()), (2, ""), "{value:?}");
        assert!(
            ended.err[0].starts_with(takes),
            "{value:?}: {:?}",
            ended.err
        );
        // The usage behind the fault names the flag.
        let synopsis = "[--sustained-bits-per-second N]";
        assert!(
            ended.err[0].contains(synopsis),
            "{value:?}: {:?}",
            ended.err
        );
    }
    let twice = desk.given(gate.as_bytes(), &[SUSTAINED, CLASS, SUSTAINED, CLASS]);
    assert_eq!((twice.code, twice.out.as_str()), (2, ""));
    let repeats = "measure-pair: \"--sustained-bits-per-second\" repeats\n";
    assert!(twice.err[0].starts_with(repeats), "{:?}", twice.err);
}

/// [`WORKLOAD`] with `objects` and `metadata` as the two lists of its classes' sizes and
/// `weights` as their weights, and the third class's body as its large object's size.
fn sized(objects: [u64; 4], metadata: [u64; 4], weights: [u64; 4]) -> String {
    // Each list is named by its member, so a list that reads as another's replaces its own.
    let listed = |name: &str, sizes: [u64; 4]| format!("\"{name}\": {sizes:?}");
    let changes = [
        (
            "\"object_bytes\": [8192, 15743, 241011, 8076]",
            listed("object_bytes", objects),
        ),
        (
            "\"metadata_bytes\": [48, 48, 48, 0]",
            listed("metadata_bytes", metadata),
        ),
        ("\"weights\": [1, 1, 1, 1]", listed("weights", weights)),
        (
            "\"large_object_bytes\": 241011",
            format!("\"large_object_bytes\": {}", objects[2]),
        ),
    ];
    changes
        .iter()
        .fold(WORKLOAD.to_owned(), |text, (from, to)| {
            stating(&text, from, to)
        })
}

/// Beside a driver's file each size of the workload file is held to the bound of a driver's
/// plan, 4,294,967,296 bytes, 2^32, for a body and for a metadata alike, whether or not the
/// command is given a plan. A workload file whose third class holds a body of exactly that
/// many bytes is taken, with a driver's file of its tape, and so is one whose third class
/// holds that much metadata; with `--plan` each is taken the same way, its plan held. One
/// byte more in either field is refused by the samples file's path at exit 1, with the field
/// named, standard output empty and no record created, and the refusal is the same beside a
/// plan file, which is not read for it, beside a plan's path that holds no file, and where
/// the file's second line is no line of its form. It stands behind the two refusals that the
/// command's words decide beside a driver's header: with `--member` the command refuses the
/// flag, and with no sustained rate the missing rate, whatever the workload's sizes.
///
/// The bound holds every class, whatever its weight: a plan holds one size for each class of
/// the workload file, so no driver ran a workload whose class of weight 0 stands past the
/// bound. With the fourth class at weight 0, which no request of the tape draws and which is
/// not the large one, the same four files are taken and refused the same way.
///
/// The bound is of a driver's file alone. The hit gate's cell runs no plan, and beside the
/// hit gate's file of each of these workloads, those past the bound among them, the command
/// prints the gate's four latency lines at exit 0.
///
/// The case rejects a bound that is held only where `--plan` is given, which takes both files
/// past the bound without the flag; a bound of one field alone; a bound that stands a
/// byte off; a bound held behind the plan file's read or behind the reader of the
/// file's lines; a bound held ahead of the refusal of `--member` or of the missing rate; a
/// bound held for the classes of positive weight alone; and a bound held ahead of the
/// reading of the file's form, which refuses the hit gate's file.
#[test]
fn a_driven_workload_s_sizes_are_held_to_the_plan_s_bound_with_a_plan_and_without_one() {
    const BOUND: u64 = 4_294_967_296;
    let (objects, metadata) = ([8192, 15743, 241_011, 8076], [48, 48, 48, 0]);
    let with = |mut sizes: [u64; 4], class: usize, size: u64| {
        sizes[class] = size;
        sizes
    };
    let planned = |objects: [u64; 4], metadata: [u64; 4], digest: &str| {
        let joined = |sizes: [u64; 4]| sizes.map(|size| size.to_string()).join(" ");
        format!(
            "run fixture\nobject_bytes {}\nmetadata_bytes {}\nconcurrency 4\nsteady_s 8\n\
             saturation_s 1\nworkload_sha256 {digest}\n",
            joined(objects),
            joined(metadata)
        )
    };
    // The third class, the large one, at weight 1, and the fourth at weight 0.
    let classes = [(2, [1, 1, 1, 1]), (3, [1, 1, 1, 0])];
    let sizes = classes.iter().flat_map(|&(class, weights)| {
        [
            (with(objects, class, BOUND), metadata, None),
            (
                with(objects, class, BOUND + 1),
                metadata,
                Some("object_bytes"),
            ),
            (objects, with(metadata, class, BOUND), None),
            (
                objects,
                with(metadata, class, BOUND + 1),
                Some("metadata_bytes"),
            ),
        ]
        .map(|(objects, metadata, field)| (objects, metadata, weights, field))
    });
    for (objects, metadata, weights, field) in sizes {
        let desk = Desk::new();
        let file = sized(objects, metadata, weights);
        desk.put("workload.json", &file);
        let workload = Workload::read(file.as_bytes()).expect("the workload file reads");
        let gated = desk.lines(&gate_of(&workload, SEED), &[]);
        assert_eq!(gated.code, 0, "{objects:?} {metadata:?}: {:?}", gated.err);
        assert_eq!(
            targets(&gated.out),
            kind_rows(&ROWS[..4]),
            "{:?}",
            gated.err
        );
        let lines = driver_for(&workload, SEED);
        let plan = desk.put("plan.txt", &planned(objects, metadata, workload.sha256()));
        let plan = ["--plan", plan.to_str().expect("UTF-8")];
        let (bare, beside) = (desk.lines(&lines, &[]), desk.lines(&lines, &plan));
        let Some(field) = field else {
            assert_eq!(bare.code, 0, "{objects:?} {metadata:?}: {:?}", bare.err);
            assert_eq!(targets(&bare.out), kind_rows(&ROWS), "{:?}", bare.err);
            assert_eq!(beside, bare, "{objects:?} {metadata:?}");
            continue;
        };
        let low = u64::from(field == "object_bytes");
        let samples = desk.path("samples.jsonl");
        let refusal = format!(
            "measure-pair: {samples:?}: the workload file holds a class that no plan of a \
             driver holds: {field} holds a value outside {low} to 4294967296"
        );
        assert_eq!((bare.code, bare.out.as_str()), (1, ""), "{:?}", bare.err);
        assert_eq!(bare.err, std::slice::from_ref(&refusal));
        assert_eq!(beside, bare, "{field}: beside a plan");
        let absent = desk.path("absent.txt");
        let absent = ["--plan", absent.to_str().expect("UTF-8")];
        assert_eq!(desk.lines(&lines, &absent), bare, "{field}: no plan file");
        let mut unformed = lines.clone();
        unformed[1] = "{}".to_owned();
        assert_eq!(desk.lines(&unformed, &[]), bare, "{field}: line 2");
        desk.unrecorded(&text(&lines), &bare);
        // The two refusals of the command's words stand ahead of the bound.
        let membered = desk.lines(&lines, &["--member", "burst=64"]);
        let flag = format!(
            "measure-pair: {samples:?}: --member stands beside a driver's file, whose header \
             names its members"
        );
        assert_eq!((membered.code, membered.out.as_str()), (1, ""), "{field}");
        assert_eq!(membered.err, [flag], "{field}");
        let unrated = desk.given(text(&lines).as_bytes(), &[]);
        let rate = format!(
            "measure-pair: {samples:?}: a driver's file is read beside \
             --sustained-bits-per-second, the client class's sustained rate, and the words give \
             none"
        );
        assert_eq!((unrated.code, unrated.out.as_str()), (1, ""), "{field}");
        assert_eq!(unrated.err, [rate], "{field}");
    }
}

/// The greatest mix that the bound of a driver's plan takes has a cap at the greatest rate, so
/// the command refuses no driver's file for its cap. Four classes whose bodies and metadata
/// each hold 4,294,967,296 bytes, 2^32, at weights of 1,073,741,824 each, which sum to the
/// 2^32 a workload file allows: the mix holds 2^64 body bytes, and its product with a rate of
/// 2^64 - 1 bits a second is 2^128 - 2^64, inside 128 bits. An object of 2^33 bytes takes
/// 1,048,576 DATA datagrams, so it costs 8,589,934,592 + 1,048,576 * 234 = 8,835,301,376
/// bytes toward the client and 234 more from it. The caps are (2^64 - 1) * 2^64 over 8 * 2^32
/// times each of those: 1,120,903,508,870,079,566 bytes a second for hits and
/// 1,120,903,479,183,326,057 for fills, each rounded down. The command takes the file at exit
/// 0 and its record states both. With one byte more a body at the same weights and rate the
/// mix holds 2^64 + 2^32 body bytes and the product leaves 128 bits, so the rule gives no cap:
/// the command refuses that workload by its size, ahead of the rule, at exit 1 with standard
/// output empty and no record.
///
/// The case rejects a rule that takes its product in another order and leaves 128 bits for
/// the greatest mix, and a command that asks the rule for a cap ahead of the size bound, or
/// under a bound above the plan's, which meets a mix with no cap.
#[test]
fn the_greatest_mix_of_a_driver_s_plan_has_a_cap_at_the_greatest_rate() {
    const BOUND: u64 = 4_294_967_296;
    let desk = Desk::new();
    let file = sized([BOUND; 4], [BOUND; 4], [1_073_741_824; 4]);
    desk.put("workload.json", &file);
    let workload = Workload::read(file.as_bytes()).expect("the workload file reads");
    let lines = driver_for(&workload, SEED);
    let record = desk.path("greatest.json");
    let rate = u64::MAX.to_string();
    let words = [
        SUSTAINED,
        rate.as_str(),
        "--record",
        record.to_str().expect("UTF-8"),
    ];
    let ended = desk.lines(&lines, &words);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(targets(&ended.out), kind_rows(&ROWS), "{:?}", ended.err);
    let record = fs::read_to_string(&record).expect("the record stands");
    let record = crate::json::parse_unique(&record).expect("the record is JSON");
    assert_eq!(held(&record, &["sustained_bits_per_second"]), rate);
    let (hits, fills) = ("1120903508870079566", "1120903479183326057");
    assert_eq!(held(&record, &["throughput", "load", "cap"]), fills);
    assert_eq!(held(&record, &["throughput", "steady", "cap"]), hits);
    assert_eq!(held(&record, &["throughput", "saturation", "cap"]), hits);

    let file = sized([BOUND + 1; 4], [BOUND; 4], [1_073_741_824; 4]);
    desk.put("workload.json", &file);
    let workload = Workload::read(file.as_bytes()).expect("the workload file reads");
    let lines = driver_for(&workload, SEED);
    let past = desk.path("past.json");
    let words = [
        SUSTAINED,
        rate.as_str(),
        "--record",
        past.to_str().expect("UTF-8"),
    ];
    let ended = desk.lines(&lines, &words);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = format!(
        "measure-pair: {:?}: the workload file holds a class that no plan of a driver holds: \
         object_bytes holds a value outside 1 to 4294967296",
        desk.path("samples.jsonl")
    );
    assert_eq!(ended.err, [refusal]);
    let entry = fs::symlink_metadata(&past).expect_err("a refused input creates no record");
    assert_eq!(entry.kind(), std::io::ErrorKind::NotFound, "{entry}");
}

/// The command takes the rule's answer for a driven workload as a cap that stands, on two
/// bounds of other modules: the workload reader's bound of the weights' sum and the plan's
/// bound of a size, which the plan states through `Plan::classes` alone. The greatest size
/// the plan takes is 2^32 bytes, for a body and for a metadata, and the weights sum to 2^32
/// at the most, so a mix holds at most 2^64 body bytes and its product with the greatest
/// rate, 2^64 - 1 bits a second, stands in 128 bits.
///
/// The case rejects a raised bound of a size or of the weights' sum beside a command that
/// still takes the rule's answer as given: under either a run reaches a mix with no cap.
#[test]
fn the_bounds_of_a_driven_mix_keep_its_product_with_the_greatest_rate_inside_128_bits() {
    let size = 1u64 << 32;
    assert!(Plan::classes(usize::BITS, &[size], &[size]).is_ok());
    assert!(Plan::classes(usize::BITS, &[size + 1], &[0]).is_err());
    assert!(Plan::classes(usize::BITS, &[1], &[size + 1]).is_err());
    let mix = u128::from(WEIGHT_SUM_MAX) * u128::from(size);
    assert!(mix <= 1 << 64, "{mix}");
    assert!(mix.checked_mul(u128::from(u64::MAX)).is_some());
}

/// The record states a phase's figure ahead of the cap from the file's rows, whatever line the
/// command prints. The steady phase gives no throughput line, and its `uncapped` counts every
/// hit of the phase: the fixture's 2,401 hits of a key of the population hold 182,354,805
/// body bytes. With the first steady GET of a key outside the population, a miss of 8,076
/// bytes, ended as a hit and its fill gone, the phase holds 182,362,881 body bytes of hits
/// over its span of 8,050,000 microseconds: 22,653,774 bytes a second, rounded down, where
/// the fixture's own figure is 22,652,770. No latency row counts that hit: the three hit rows
/// and the large row expect the GETs of a key of the population, and their lines stand as
/// they do in the fixture; the fills' row expects that GET to miss, so one of its 799
/// requests ended otherwise, above one in a thousand, and the row gives its note and no line.
/// The load's and the saturation's figures do not move: 4,856,991 body bytes of fills over
/// 670 microseconds, 7,249,240,298 bytes a second, and 27,968,457 of hits over one second.
///
/// The case rejects a record that takes the steady phase's figure from the samples of the
/// latency rows, which leave that hit out, and one that keeps the figure of the lines it
/// printed.
#[test]
fn the_record_s_uncapped_rate_counts_a_steady_hit_that_every_latency_row_leaves_out() {
    let desk = Desk::new();
    let driver = driver();
    let base = desk.lines(&driver, &[]);
    let steady = rows(&driver, "steady");
    let missed = steady.clone().find(|at| driver[*at].contains("\"miss\""));
    let missed = missed.expect("the steady phase holds a miss");
    let miss = ",\"get\",64,8076,\"miss\",null,";
    let hit = ",\"get\",64,8076,\"hit\",8076,";
    let mut lines = driver.clone();
    lines[missed] = stating(&lines[missed], miss, hit);
    let fill = lines.remove(missed + 1);
    assert!(fill.contains(",\"fill\",64,8076,\"acked\","), "{fill}");
    let closing = lines.len() - 1;
    let counts = "{\"hits\":2793,\"compared_bytes\":210431166,\"fills\":863,\"read_back\":799}";
    let moved = "{\"hits\":2794,\"compared_bytes\":210439242,\"fills\":862,\"read_back\":798}";
    lines[closing] = stating(&lines[closing], counts, moved);
    let lines = admitted(&lines);
    let (ended, record) = recorded(&desk, &lines, "left-out.json");
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[4]).collect();
    assert_eq!(targets(&ended.out), kind_rows(&printed), "{:?}", ended.err);
    let hit_rows = |out: &str| out.lines().take(4).map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(hit_rows(&ended.out), hit_rows(&base.out));
    let note = "measure-pair: fill-latency-p99: 1 of the 799 requests the row expects ended with \
                another outcome, above one in a thousand";
    assert!(ended.err.iter().any(|line| line == note), "{:?}", ended.err);
    let throughput = "{\"load\": {\"cap\": 120895207799, \"uncapped\": 7249240298}, \
                      \"steady\": {\"cap\": 121297395470, \"uncapped\": 22653774}, \
                      \"saturation\": {\"cap\": 121297395470, \"uncapped\": 27968457}}";
    assert_eq!(held(&record, &["throughput"]), throughput);
}

/// The record states a closed phase's figure ahead of the cap where the phase's throughput
/// row gives a note and no line. The fixture's saturation holds 392 hits, 112 of 8,192 bytes,
/// 104 of 15,743, 103 of 241,011 and 73 of 8,076, which are 27,968,457 body bytes over a span
/// of one second. With the first of its hits of 8,076 bytes ended in an error, one of that
/// record size's 73 requests ended otherwise, above one in a thousand: `hit-throughput` gives
/// its note and no line, and the record states the 27,960,381 body bytes a second of the 391
/// hits that are left, beside the hits' cap. The other six lines stand, and the load's and
/// the steady phase's figures do not move.
///
/// The case rejects a record that reads a phase's figure from its printed line, which states
/// none for the saturation here, or the fixture's 27,968,457 where it keeps an earlier one.
#[test]
fn the_record_s_uncapped_rate_stands_where_a_throughput_row_gives_a_note_and_no_line() {
    let desk = Desk::new();
    let driver = driver();
    let saturation = rows(&driver, "saturation");
    let small = |at: &usize| driver[*at].contains(",8076,\"hit\",");
    let failed = saturation.clone().find(small);
    let failed = failed.expect("the saturation holds a hit of 8,076 bytes");
    let lines = errored(&driver, failed);
    let (ended, record) = recorded(&desk, &lines, "withheld.json");
    let printed: Vec<&str> = ROWS.iter().copied().filter(|row| *row != ROWS[5]).collect();
    assert_eq!(targets(&ended.out), kind_rows(&printed), "{:?}", ended.err);
    let note = "measure-pair: hit-throughput: of the requests the phase saturation started, by \
                record size, 8076: 1 of 73, 8192: 0 of 112, 15743: 0 of 104, 241011: 0 of 103 \
                ended with another outcome, above one in a thousand of a record size or with \
                none started of a record size of positive weight";
    assert!(ended.err.iter().any(|line| line == note), "{:?}", ended.err);
    let throughput = "{\"load\": {\"cap\": 120895207799, \"uncapped\": 7249240298}, \
                      \"steady\": {\"cap\": 121297395470, \"uncapped\": 22652770}, \
                      \"saturation\": {\"cap\": 121297395470, \"uncapped\": 27960381}}";
    assert_eq!(held(&record, &["throughput"]), throughput);
}

/// The count of the poll's turns belongs to a phase's bound: a driver's file whose header's
/// `members` name `poll_turns` is refused by its path at exit 1, with standard output empty
/// and no record created, whatever number the member holds.
#[test]
fn a_header_whose_members_name_the_count_of_the_poll_s_turns_is_refused() {
    let desk = Desk::new();
    for number in [0, 1, 4_000] {
        let mut named = driver();
        let member = format!("\"members\":{{\"poll_turns\":{number}}}");
        named[0] = stating(&named[0], "\"members\":{}", &member);
        let ended = desk.lines(&named, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        let refusal = format!(
            "measure-pair: {:?}: line 1: is a header whose members name poll_turns, a member of \
             a phase line",
            desk.path("samples.jsonl")
        );
        assert_eq!(ended.err, [refusal]);
        desk.unrecorded(&text(&named), &ended);
    }
}
