//! The command on what a driver's file states at each phase's two bounds and on the cap of its
//! throughput lines: the record's two readings of the port's six counts with each count's
//! difference, the note on the client's GET retries beside each latency line, the earlier
//! form of the file, the flag of the client class's sustained rate, the two caps and the
//! figure ahead of the cap in the record, and a header that names the count of the poll's
//! turns.

use std::fs;

use super::super::super::fixtures::{
    CLASS, Desk, SUSTAINED, WIDE, WORKLOAD, driver, earlier, gate, held, noted, recorded, retried,
    rows, text,
};
use super::super::super::rows::ROWS;
use super::{figures, kind_rows, targets};
use crate::json::Value;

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
/// stands ahead of every refusal of the file's content. Beside the hit gate's file, whose form
/// holds no throughput row, the flag is taken and changes no line, no note and no byte of the
/// record. A value of the flag that is no whole number above 0 is a usage fault at exit 2, and
/// so is the flag given twice; the least whole number above 0, a rate of 1, is taken. A rate
/// whose product with the mix's body bytes leaves 128 bits gives no cap, and the file is
/// refused.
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

    // A workload file bounds a size by 64 bits alone: beside a mix of two objects of the
    // greatest size, the greatest rate times the mix's body bytes does not stand in 128 bits.
    // The command refuses the file by name, prints no line and creates no record.
    let greatest = u64::MAX.to_string();
    let sizes = [
        ("[8192, 15743, 241011, 8076]", format!("[{greatest}]")),
        ("[48, 48, 48, 0]", "[0]".to_owned()),
        ("[1, 1, 1, 1]", "[2]".to_owned()),
        (
            "\"large_object_bytes\": 241011",
            format!("\"large_object_bytes\": {greatest}"),
        ),
    ];
    let mix = sizes.iter().fold(WORKLOAD.to_owned(), |text, (from, to)| {
        stating(&text, from, to)
    });
    let desk = Desk::new();
    desk.put("workload.json", &mix);
    let words = [
        SUSTAINED,
        greatest.as_str(),
        "--record",
        record.to_str().expect("UTF-8"),
    ];
    let ended = desk.lines(&driver(), &words);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let unbounded = format!(
        "measure-pair: {:?}: the product of {greatest} bits a second and the body bytes of the \
         workload's mix does not stand in 128 bits",
        desk.path("samples.jsonl")
    );
    assert_eq!(ended.err, [unbounded]);
    let entry = fs::symlink_metadata(&record).expect_err("a refused input creates no record");
    assert_eq!(entry.kind(), std::io::ErrorKind::NotFound, "{entry}");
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
