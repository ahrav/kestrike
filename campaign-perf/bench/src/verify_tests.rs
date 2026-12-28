use std::io::Cursor;

use crate::inputs::Kind;
use crate::verify::{KEPT_LIMIT, LINE_LIMIT, LINES_LIMIT, Said, collected, said};

pub(crate) const RAN: &str = "verify: run check-7-8-000000009: KESTRIKE_CELL_COMMIT 0123456789abcdef0123456789abcdef01234567 is the Git tree id of the checkout's files\n\
\n\
running 1 test\n\
test storage::device::spdk::hardware_tests::cell::measure::measure has been running for over 60 seconds\n\
\n\
MEASURE {\"target\": \"ebs.hit-latency-p99\", \"value\": 1.081, \"low\": 1.060, \"high\": 1.122, \"members\": {\"warm_install_run\": 1048576}}\n\
\n\
MEASURE {\"target\": \"ebs.hit-throughput\", \"value\": 1052000849, \"low\": 1049531224, \"high\": 1053680042, \"members\": {\"warm_install_run\": 1048576}}\n\
\n\
MEASURE {\"target\": \"ebs.fill-throughput\", \"value\": 880321041, \"low\": 872847957, \"high\": 885643796, \"members\": {\"warm_install_run\": 1048576}}\n\
\n\
BUSY {\"busy_ns\":54668971000,\"busy_turns\":228128,\"cpu_ns\":60002553724,\"hits\":918106,\"idle_turns\":31795192,\"owner_cpu_ns\":60002522492,\"phase\":\"saturation\",\"span_us\":60000650}\n\
\n\
FILL-BUSY {\"busy_ns\":10500000000,\"busy_turns\":410022,\"cpu_ns\":15000200000,\"fills\":60000,\"idle_turns\":77001,\"made_ns\":3100000000,\"owner_cpu_ns\":15000100000,\"phase\":\"load\",\"span_us\":15000400}\n\
\n\
RECORD {\"exit\":0,\"run\":\"check-7-8-000000009\"}\n\
verify: run check-7-8-000000009: the saturation's 918106 get rows hold 918106 hits and no error row\n";

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn read(text: &str) -> Result<Said, String> {
    said(&lines(text), Kind::Ebs)
}

#[test]
fn a_verified_run_s_output_gives_the_run_the_counts_and_the_figures() {
    let found = read(RAN).expect("the output reads");
    let wanted = Said {
        run: "check-7-8-000000009".to_owned(),
        gets: 918_106,
        hits: 918_106,
        busy_ns: 54_668_971_000,
        busy_hits: 918_106,
        span_us: 60_000_650,
        cpu_ns: Some(60_002_553_724),
        fills: 60_000,
        fill_ns: 7_400_000_000,
        made_ns: 3_100_000_000,
        fill_span_us: 15_000_400,
        hit_throughput: 1_052_000_849,
        fill_throughput: 880_321_041,
    };
    assert_eq!(found, wanted);
    let of = |text: &str, kind: Kind| said(&lines(text), kind);
    let disk = RAN.replace("\"ebs.", "\"nvme.");
    assert_eq!(of(&disk, Kind::Nvme), Ok(wanted));
    let refusal = of(&disk, Kind::Ebs).expect_err("rows of another kind");
    assert!(
        refusal.contains("no MEASURE line of ebs.hit-throughput"),
        "{refusal}"
    );
    let unread = RAN.replace("\"cpu_ns\":60002553724", "\"cpu_ns\":null");
    assert_eq!(read(&unread).map(|found| found.cpu_ns), Ok(None));
    let other = RAN.replace("\"hits\":918106", "\"hits\":918105");
    assert_eq!(
        read(&other).map(|found| (found.hits, found.busy_hits)),
        Ok((918_106, 918_105))
    );
}

#[test]
fn an_output_of_another_form_is_refused_with_its_fault() {
    let busy = RAN
        .lines()
        .find(|line| line.starts_with("BUSY "))
        .expect("the BUSY line");
    let load = RAN
        .lines()
        .find(|line| line.starts_with("FILL-BUSY "))
        .expect("the FILL-BUSY line");
    let fill = RAN
        .lines()
        .find(|line| line.contains("fill-throughput"))
        .expect("its line");
    let first = RAN.lines().next().expect("a first line");
    let cases = [
        (
            first.to_owned(),
            "running".to_owned(),
            "first line names no run",
        ),
        (
            "check-7-8-000000009: KESTRIKE".to_owned(),
            "check-7/../8: KESTRIKE".to_owned(),
            "first line names no run",
        ),
        (
            "check-7-8-000000009: KESTRIKE".to_owned(),
            "run-7: KESTRIKE".to_owned(),
            "first line names no run",
        ),
        (
            "01234567 is".to_owned(),
            "0123456 is".to_owned(),
            "first line names no run",
        ),
        (
            "hits and no error row\n".to_owned(),
            "hits and no error row\nlate\n".to_owned(),
            "last line states no saturation count",
        ),
        (
            "918106 get rows".to_owned(),
            "0918106 get rows".to_owned(),
            "last line states no saturation count",
        ),
        (
            "check-7-8-000000009: the".to_owned(),
            "check-7-8-000000010: the".to_owned(),
            "name two runs",
        ),
        (
            "\nrunning 1 test".to_owned(),
            "\nverify: more".to_owned(),
            "3 lines of its own",
        ),
        (format!("{busy}\n"), String::new(), "0 BUSY lines"),
        (
            format!("{busy}\n"),
            format!("{busy}\n{busy}\n"),
            "2 BUSY lines",
        ),
        (
            "\"busy_ns\":54668971000".to_owned(),
            "\"busy_ns\":null".to_owned(),
            "busy_ns is no whole number",
        ),
        (
            "\"hits\":918106,".to_owned(),
            "\"hits\":918106.0,".to_owned(),
            "hits is no whole number",
        ),
        (
            "\"owner_cpu_ns\":60002522492".to_owned(),
            "\"owner_cpu_ns\":\"x\"".to_owned(),
            "owner_cpu_ns is no whole number",
        ),
        (
            "\"phase\":\"saturation\"".to_owned(),
            "\"phase\":\"steady\"".to_owned(),
            "a phase other than saturation",
        ),
        (
            "\"busy_ns\":54668971000".to_owned(),
            "\"busy_ns\":60000651000".to_owned(),
            "in a span of 60000650 microseconds",
        ),
        (
            "\"busy_ns\":54668971000".to_owned(),
            "\"busy_ns\":54668971001".to_owned(),
            "no whole count of microseconds",
        ),
        (
            "\"busy_turns\":228128".to_owned(),
            "\"busy_turns\":0".to_owned(),
            "in no busy turn",
        ),
        (
            ",\"span_us\":60000650".to_owned(),
            String::new(),
            "members are not exactly",
        ),
        (
            ",\"span_us\":60000650".to_owned(),
            ",\"span_us\":60000650,\"more\":1".to_owned(),
            "members are not exactly",
        ),
        (
            ",\"span_us\":60000650".to_owned(),
            ",\"span_us\":1,\"span_us\":2".to_owned(),
            "stands twice",
        ),
        (format!("{load}\n"), String::new(), "0 FILL-BUSY lines"),
        (
            format!("{load}\n"),
            format!("{load}\n{load}\n"),
            "2 FILL-BUSY lines",
        ),
        (
            "\"phase\":\"load\"".to_owned(),
            "\"phase\":\"refill\"".to_owned(),
            "the FILL-BUSY line: a phase other than load",
        ),
        (
            "\"fills\":60000".to_owned(),
            "\"hits\":60000".to_owned(),
            "the FILL-BUSY line: an object whose members are not exactly",
        ),
        (
            "\"made_ns\":3100000000,".to_owned(),
            String::new(),
            "the FILL-BUSY line: an object whose members are not exactly",
        ),
        (
            "\"made_ns\":3100000000".to_owned(),
            "\"made_ns\":null".to_owned(),
            "made_ns is no whole number",
        ),
        (
            "\"made_ns\":3100000000".to_owned(),
            "\"made_ns\":3100000001".to_owned(),
            "made_ns is 3100000001, which is no whole count of microseconds",
        ),
        (
            "\"made_ns\":3100000000".to_owned(),
            "\"made_ns\":10500001000".to_owned(),
            "10500001000 ns of making in 10500000000 ns of busy turns",
        ),
        (
            "\"busy_ns\":10500000000".to_owned(),
            "\"busy_ns\":15000401000".to_owned(),
            "in a span of 15000400 microseconds",
        ),
        (
            format!("{fill}\n"),
            String::new(),
            "no MEASURE line of ebs.fill-throughput",
        ),
        (
            format!("{fill}\n"),
            format!("{fill}\n{fill}\n"),
            "two MEASURE lines of ebs.fill-throughput",
        ),
        (
            "\"value\": 1052000849,".to_owned(),
            "\"value\": 1052000849.5,".to_owned(),
            "no MEASURE line of ebs.hit-throughput",
        ),
        (
            "\"value\": 1.081,".to_owned(),
            "\"value\": 1.081".to_owned(),
            "a MEASURE line",
        ),
    ];
    for (from, to, fault) in cases {
        assert!(RAN.contains(&from), "{from}");
        let refusal = read(&RAN.replacen(&from, &to, 1)).expect_err("the output is refused");
        assert!(refusal.contains(fault), "{from} -> {to}: {refusal}");
    }
    assert!(read("").is_err());
}

#[test]
fn the_collector_gives_each_line_and_echoes_every_byte() {
    let mut echo = Vec::new();
    let found = collected(Cursor::new("one\n\ntwo"), &mut echo).expect("collected");
    assert_eq!(found, ["one", "", "two"]);
    assert_eq!(echo, b"one\n\ntwo");
    assert_eq!(collected(Cursor::new(""), &mut echo), Ok(Vec::new()));
}

#[test]
fn the_collector_refuses_lines_that_together_pass_the_kept_limit_and_reads_to_the_end() {
    let count = KEPT_LIMIT / LINE_LIMIT;
    let within = format!("{}\n", "x".repeat(LINE_LIMIT)).repeat(count);
    assert_eq!(
        collected(Cursor::new(&within), std::io::sink()).map(|lines| lines.len()),
        Ok(count)
    );
    let past = format!("{within}y\ntail\n");
    let mut echo = Vec::new();
    let refusal = collected(Cursor::new(&past), &mut echo).expect_err("refused");
    assert!(refusal.contains("passes 16777216 bytes"), "{refusal}");
    assert_eq!(echo.len(), past.len());
}

#[test]
fn the_collector_refuses_a_long_line_a_non_utf8_line_and_too_many_lines_and_reads_to_the_end() {
    let long = format!("head\n{}\ntail\n", "x".repeat(LINE_LIMIT + 1));
    let mut echo = Vec::new();
    let refusal = collected(Cursor::new(&long), &mut echo).expect_err("refused");
    assert!(refusal.contains("passes 1048576 bytes"), "{refusal}");
    assert_eq!(echo.len(), long.len());
    let whole = format!("{}\n", "x".repeat(LINE_LIMIT));
    assert_eq!(
        collected(Cursor::new(&whole), std::io::sink()).map(|lines| lines.len()),
        Ok(1)
    );
    let mut echo = Vec::new();
    let refusal = collected(Cursor::new(b"a\n\xff\nb\n"), &mut echo).expect_err("refused");
    assert!(refusal.contains("not UTF-8"), "{refusal}");
    assert_eq!(echo, b"a\n\xff\nb\n");
    let many = "\n".repeat(LINES_LIMIT + 1);
    let refusal = collected(Cursor::new(&many), std::io::sink()).expect_err("refused");
    assert!(refusal.contains("passes 65536 lines"), "{refusal}");
    let most = "\n".repeat(LINES_LIMIT);
    assert_eq!(
        collected(Cursor::new(&most), std::io::sink()).map(|lines| lines.len()),
        Ok(LINES_LIMIT)
    );
}
