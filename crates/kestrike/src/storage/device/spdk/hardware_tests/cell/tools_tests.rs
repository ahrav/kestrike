//! `relayed` preserves the judge's printed `MEASURE` lines byte for byte.

use super::tools::relayed;

fn line(target: &str, value: &str, low: &str, high: &str) -> String {
    format!(
        "MEASURE {{\"target\": \"{target}\", \"value\": {value}, \"low\": {low}, \"high\": {high}}}"
    )
}

/// `relayed` preserves integer counts, three-decimal latencies, and six-decimal times byte for byte. Bounds are inclusive. Empty input yields `Ok(Vec::new())`.
#[test]
fn the_judges_three_printed_forms_are_relayed() {
    let lines = [
        line("made.fill-throughput", "1048576", "0", "2097152"),
        line("made.hit-latency-p99", "1.250", "1.000", "12.000"),
        line(
            "made.first-recovered-hit",
            "0.000123",
            "0.000123",
            "0.000123",
        ),
        line(
            "made.origin-load",
            "340282366920938463463374607431768211455",
            "0",
            "340282366920938463463374607431768211455",
        ),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(relayed(&text, "made"), Ok(lines.to_vec()));
    assert_eq!(relayed("", "made"), Ok(Vec::new()));
}

/// A line outside the judge's printed form makes `relayed` return `Err` for the entire input, even after a valid line. A measure name on two lines yields an `Err` that names it.
#[test]
fn a_line_outside_the_judges_form_is_refused() {
    let valid = line("made.origin-load", "2", "1", "3");
    assert_eq!(relayed(&valid, "made"), Ok(vec![valid.clone()]));
    let id = "\"target\": \"made.origin-load\"";
    for refused in [
        format!("MEASURE {{{id}, \"value\": 2, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"low\": 1, \"high\": 3}}"),
        "MEASURE {\"value\": 2, \"low\": 1, \"high\": 3}".to_owned(),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"value\": 2, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"high\": 3, \"high\": 3}}"),
        format!("MEASURE {{{id}, {id}, \"value\": 2, \"low\": 1, \"high\": 3}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"high\": 3, \"unit\": 1}}"),
        format!("MEASURE {{{id}, \"value\": 2, \"low\": 1, \"upper\": 3}}"),
        line("made.origin-load", "2", "\"1\"", "3"),
        line("made.origin-load", "2", "null", "3"),
        line("made.origin-load", "2", "1", "true"),
        line("made.origin-load", "two", "1", "3"),
        line("made.origin-load", "2", "1e0", "3"),
        line("made.origin-load", "2", "-1", "3"),
        line("made.origin-load", "2", "01", "3"),
        line("made.origin-load", "2", "", "3"),
        line("made.origin-load", "2", "1", "3.5"),
        line("made.origin-load", "2", "3", "3"),
        line("made.origin-load", "2", "1", "1"),
        line("made.origin-load", "2", "3", "1"),
        line("made.hit-latency-p99", "2.000", "2.001", "3.000"),
        line("made.hit-latency-p99", "2.000", "1.000", "1.999"),
        line("made.hit-latency-p99", "2.000", "1", "3.000"),
        line("made.hit-latency-p99", "2.000", "1.000", "3.000000"),
        line("made.hit-latency-p99", "2.000", "1.000", "3.00"),
        line("made.hit-latency-p99", ".500", "0.000", "3.000"),
        line("ebs.origin-load", "2", "1", "3"),
        line("made", "2", "1", "3"),
        line("made.", "2", "1", "3"),
        line("made.Origin Load", "2", "1", "3"),
        line("made-origin-load", "2", "1", "3"),
        valid.replace(": ", ":"),
        valid.replace(", ", ","),
        valid.replace("MEASURE ", "MEASURE  "),
        format!(" {valid}"),
        format!("{valid} "),
        format!("{valid}}}"),
        valid.trim_end_matches('}').to_owned(),
        "MEASURE {}".to_owned(),
        "RECORD {}".to_owned(),
        format!("\n{valid}"),
    ] {
        assert!(relayed(&refused, "made").is_err(), "{refused}");
        let behind = format!("{valid}\n{refused}\n");
        assert!(relayed(&behind, "made").is_err(), "{refused}");
    }
    let twice = format!("{valid}\n{}\n", line("made.origin-load", "4", "4", "4"));
    let refused = relayed(&twice, "made").unwrap_err();
    assert_eq!(refused, "measure-judge printed origin-load twice");
    let other = line("made.refill-time", "4.000000", "4.000000", "4.000000");
    let two = format!("{valid}\n{other}\n");
    assert_eq!(relayed(&two, "made"), Ok(vec![valid, other]));
}
