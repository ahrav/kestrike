//! The samples reader tests use hand-built files in the writer's format and the writer's recorded file.

use crate::inputs::Kind;
use crate::samples::{Fault, LINE_LIMIT, Launched, Saturation, saturation};

const HEADER: &str =
    "{\"form\":1,\"kind\":\"ebs\",\"seed\":1,\"workload_sha256\":\"00\",\"run\":\"r\"}";

fn file(lines: &[&str]) -> String {
    let mut text = String::new();
    for line in std::iter::once(&HEADER).chain(lines) {
        text.push_str(line);
        text.push('\n');
    }
    text
}

fn launched() -> Launched {
    Launched {
        run: "r".to_owned(),
        kind: Kind::Ebs,
        seed: 1,
        workload_sha256: "00".to_owned(),
    }
}

fn read(text: &str) -> Result<Saturation, Fault> {
    saturation(text.as_bytes(), &launched())
}

const LOAD: [&str; 3] = [
    "{\"phase\":\"load\",\"begin_us\":10}",
    "[10,10,20,\"fill\",1,8192,\"acked\"]",
    "{\"phase\":\"load\",\"end_us\":30}",
];

const STEADY: [&str; 3] = [
    "{\"phase\":\"steady\",\"begin_us\":31}",
    "[32,32,33,\"get\",1,8192,\"hit\"]",
    "{\"phase\":\"steady\",\"end_us\":35}",
];

const SATURATION_END: &str = "{\"phase\":\"saturation\",\"end_us\":90}";

const LATER: [&str; 6] = [
    "{\"phase\":\"restart\",\"begin_us\":95,\"command_us\":96}",
    "[96,96,97,\"get\",1,8192,\"error\"]",
    "{\"phase\":\"restart\",\"end_us\":99}",
    "{\"phase\":\"refill\",\"begin_us\":100,\"command_us\":101}",
    "[101,101,102,\"fill\",1,8192,\"acked\"]",
    "{\"phase\":\"refill\",\"end_us\":103}",
];

/// `saturated` builds a complete five-phase file in writer order with `rows` in the saturation phase.
fn saturated(rows: &[&str]) -> String {
    let mut lines = LOAD.to_vec();
    lines.extend_from_slice(&STEADY);
    lines.push("{\"phase\":\"saturation\",\"begin_us\":40}");
    lines.extend_from_slice(rows);
    lines.push(SATURATION_END);
    lines.extend_from_slice(&LATER);
    file(&lines)
}

#[test]
fn a_clean_file_counts_its_saturation_gets_and_hits() {
    let text = saturated(&[
        "[41,41,45,\"get\",1,8192,\"hit\"]",
        "[42,42,46,\"get\",2,8192,\"miss\"]",
        "[46,47,50,\"fill\",2,8192,\"acked\"]",
        "[48,48,52,\"get\",1,8192,\"hit\"]",
    ]);
    let counted = Saturation {
        gets: 3,
        hits: 2,
        errors: 0,
        first_error: None,
        ..Saturation::default()
    };
    assert_eq!(read(&text), Ok(counted));
}

#[test]
fn an_error_get_row_of_the_saturation_is_counted_at_its_line() {
    let text = saturated(&[
        "[41,41,45,\"get\",1,8192,\"hit\"]",
        "[42,42,46,\"get\",3,8192,\"error\"]",
        "[43,43,47,\"get\",4,8192,\"error\"]",
    ]);
    let counted = read(&text).expect("the file reads");
    assert_eq!((counted.gets, counted.hits, counted.errors), (3, 1, 2));
    let line = text
        .lines()
        .position(|line| line.contains("3,8192,\"error\""))
        .unwrap()
        + 1;
    assert_eq!(counted.first_error, Some(line as u64));
}

#[test]
fn a_file_that_ends_before_its_fifth_phase_closes_is_refused() {
    assert_eq!(read(&file(&LOAD)), Err(Fault::Ends(1)));
    let whole = saturated(&["[41,41,45,\"get\",1,8192,\"hit\"]"]);
    let at = whole.find(SATURATION_END).expect("the saturation closes") + SATURATION_END.len() + 1;
    assert_eq!(read(&whole[..at]), Err(Fault::Ends(3)));
    let at = whole.find(LATER[2]).expect("the restart closes") + LATER[2].len() + 1;
    assert_eq!(read(&whole[..at]), Err(Fault::Ends(4)));
}

#[test]
fn a_phase_out_of_the_writer_s_order_is_refused_at_its_line() {
    let skipped = file(&[
        LOAD[0],
        LOAD[1],
        LOAD[2],
        "{\"phase\":\"saturation\",\"begin_us\":40}",
    ]);
    let what = "a phase that opens out of the writer's order";
    assert_eq!(read(&skipped), Err(Fault::Line(5, what)));
    let first = file(&[STEADY[0]]);
    assert_eq!(read(&first), Err(Fault::Line(2, what)));
}

#[test]
fn a_cut_or_malformed_file_is_refused_at_its_line() {
    let whole = saturated(&["[41,41,45,\"get\",1,8192,\"hit\"]"]);
    let cut = &whole[..whole.len() - 1];
    let last = whole.lines().count() as u64;
    assert_eq!(
        read(cut),
        Err(Fault::Line(last, "a last line with no line feed"))
    );
    let widest = format!("{whole}{}", " ".repeat(LINE_LIMIT));
    assert_eq!(
        read(&widest),
        Err(Fault::Line(last + 1, "a last line with no line feed"))
    );
    for row in [
        "[41,41,45,\"get\",1,8192,\"hits\"]",
        "[41,41,45,\"get\",1,8192]",
        "[041,41,45,\"get\",1,8192,\"hit\"]",
        "[41,41,45,\"get\",-1,8192,\"hit\"]",
        "[41,41,45,get,1,8192,\"hit\"]",
        "[41, 41,45,\"get\",1,8192,\"hit\"]",
        "[41,41,45,\"get\",1,18446744073709551616,\"hit\"]",
        "[41,41,45,\"get\",1,8192,\"hit\",1]",
    ] {
        let text = saturated(&[row]);
        let line = text.lines().position(|line| line == row).unwrap() as u64 + 1;
        assert_eq!(
            read(&text),
            Err(Fault::Line(line, "a line of no known form")),
            "{row}"
        );
    }
}

#[test]
fn a_row_outside_a_phase_and_a_phase_opened_twice_are_refused() {
    let outside = file(&["[41,41,45,\"get\",1,8192,\"hit\"]"]);
    assert_eq!(read(&outside), Err(Fault::Line(2, "a row outside a phase")));
    let twice = format!("{}{}\n", saturated(&[]), LOAD[0]);
    let line = twice.lines().count() as u64;
    let what = "a phase that opens out of the writer's order";
    assert_eq!(read(&twice), Err(Fault::Line(line, what)));
    let inside = file(&[LOAD[0], STEADY[0]]);
    let what = "a phase that opens inside a phase";
    assert_eq!(read(&inside), Err(Fault::Line(3, what)));
}

#[test]
fn a_header_of_another_form_and_a_line_above_the_limit_are_refused() {
    let text = saturated(&[]).replacen("{\"form\":1,", "{\"form\":2,", 1);
    assert_eq!(read(&text), Err(Fault::Line(1, "a header of another form")));
    let cut = saturated(&[]).replacen(&format!("{HEADER}\n"), "{\"form\":1,\"run\":\"r\"\n", 1);
    assert_eq!(read(&cut), Err(Fault::Line(1, "a header of another form")));
    let row = "[41,41,45,\"get\",1,8192,\"hit\"]";
    let widest = format!("{row}{}", " ".repeat(LINE_LIMIT - row.len()));
    let text = saturated(&[&widest]);
    let line = text.lines().position(|line| line == widest).unwrap() as u64 + 1;
    let what = "a line of no known form";
    assert_eq!(read(&text), Err(Fault::Line(line, what)));
    let long = format!("{widest} ");
    let text = saturated(&[&long]);
    assert_eq!(
        read(&text),
        Err(Fault::Line(line, "a line above the limit"))
    );
}

#[test]
fn a_header_of_another_run_kind_seed_or_workload_is_refused() {
    let clean = saturated(&[]);
    for (from, to) in [
        ("\"run\":\"r\"", "\"run\":\"s\""),
        ("\"kind\":\"ebs\"", "\"kind\":\"nvme\""),
        ("\"seed\":1", "\"seed\":2"),
        ("\"workload_sha256\":\"00\"", "\"workload_sha256\":\"01\""),
    ] {
        assert_eq!(clean.matches(from).count(), 1, "{from}");
        let what = "a header of another run, kind, seed or workload";
        let refused = read(&clean.replace(from, to));
        assert_eq!(refused, Err(Fault::Line(1, what)), "{to}");
    }
}

#[test]
fn the_writer_s_recorded_file_reads_with_its_saturation_counts() {
    let path = crate::custody_tests::repository()
        .join("crates/kestrike/src/storage/device/spdk/hardware_tests/cell/fixtures/merged.jsonl");
    let text = std::fs::read_to_string(path).expect("the recorded samples file reads");
    let text = text.replacen("\"kind\":\"made\"", "\"kind\":\"nvme\"", 1);
    let launched = Launched {
        run: "made-run-1".to_owned(),
        kind: Kind::Nvme,
        seed: 6,
        workload_sha256: "37bd711137ac7c49a1ef8d76651c215a12478f64e10f886a2c6677e0c63540fc"
            .to_owned(),
    };
    let counted = Saturation {
        gets: 20,
        hits: 18,
        errors: 0,
        first_error: None,
        ..Saturation::default()
    };
    assert_eq!(saturation(text.as_bytes(), &launched), Ok(counted));
}

#[test]
fn a_phase_open_at_the_end_or_closed_under_another_name_is_refused_at_its_line() {
    let mut open = LOAD.to_vec();
    open.push(STEADY[0]);
    let what = "a phase still open at the end of the file";
    assert_eq!(read(&file(&open)), Err(Fault::Line(5, what)));
    let other = file(&[LOAD[0], LOAD[1], "{\"phase\":\"steady\",\"end_us\":30}"]);
    let what = "a closing line of a phase that is not open";
    assert_eq!(read(&other), Err(Fault::Line(4, what)));
    let whole = saturated(&[]);
    let cut = whole.strip_suffix(&format!("{}\n", LATER[5]));
    let cut = cut.expect("the file ends with the refill's closing line");
    let last = cut.lines().count() as u64;
    let what = "a phase still open at the end of the file";
    assert_eq!(read(cut), Err(Fault::Line(last, what)));
}

#[test]
fn a_row_the_writer_never_writes_is_refused_at_its_line() {
    for row in [
        "[41,41,45,\"get\",1,8192,\"acked\"]",
        "[41,41,45,\"fill\",1,8192,\"hit\"]",
        "[41,41,45,\"fill\",1,8192,\"mismatched\"]",
        "[41,41,45,\"invalidate\",1,8192,\"acked\"]",
        "{\"phase\":\"warmup\",\"begin_us\":41}",
        "{\"phase\":\"restart\",\"begin_us\":x}",
        "{\"phase\":\"restart\",\"begin_us\":41,\"command_us\":x}",
        "{\"phase\":\"restart\",\"begin_us\":41,\"command_us\":042}",
        "{\"phase\":\"saturation\",\"end_us\":x}",
        "{\"phase\":\"saturation\",\"end_us\":}",
    ] {
        let text = saturated(&[row]);
        let line = text.lines().position(|line| line == row).unwrap() as u64 + 1;
        assert_eq!(
            read(&text),
            Err(Fault::Line(line, "a line of no known form")),
            "{row}"
        );
    }
    let get = "[11,11,12,\"get\",1,8192,\"hit\"]";
    let load = file(&[LOAD[0], get, LOAD[2]]);
    let what = "a get row in a phase that holds fills alone";
    assert_eq!(read(&load), Err(Fault::Line(3, what)));
    let refill = saturated(&[]).replacen(LATER[4], get, 1);
    let line = refill.lines().position(|line| line == get).unwrap() as u64 + 1;
    assert_eq!(read(&refill), Err(Fault::Line(line, what)));
}

#[test]
fn bytes_that_are_not_utf8_are_refused_at_their_line() {
    let mut bytes = file(&LOAD).into_bytes();
    bytes.extend_from_slice(b"[\xff]\n");
    let what = "bytes that are not UTF-8";
    assert_eq!(
        saturation(bytes.as_slice(), &launched()),
        Err(Fault::Line(5, what))
    );
}
