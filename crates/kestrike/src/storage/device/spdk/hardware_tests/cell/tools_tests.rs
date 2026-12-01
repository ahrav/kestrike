//! `relayed` preserves the judge's printed `MEASURE` lines byte for byte.

use std::ffi::OsStr;

use super::inputs::Workload;
use super::measure_tests::{WORKLOAD, clock, inputs, stand_in};
use super::owner_tests::Scratch;
use super::phases_tests::TAPE;
use super::tape::Tape;
use super::tools::{relayed, taped, tool};

fn staged(scratch: &Scratch) -> Vec<String> {
    let entries = std::fs::read_dir(scratch.path()).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.starts_with('.')).collect()
}

#[test]
fn a_tool_that_prints_past_its_budget_is_ended_and_its_output_is_dropped() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let words: [&OsStr; 1] = ["word".as_ref()];
    let run = |body: &str, budget: u64, limit: u64| {
        stand_in(&inputs, body);
        tool(&inputs, &words, ("cell-out", budget), (&mut clock(), limit))
    };
    assert_eq!(
        run("printf 0123456789", 10, u64::MAX),
        Ok((0, "0123456789".to_owned()))
    );
    let over = Err("cell-out: printed more than 9 bytes".to_owned());
    assert_eq!(run("printf 0123456789", 9, u64::MAX), over);
    let pid = scratch.path().join("pid");
    let endless = format!(
        "echo $$ > {}; while :; do echo 0123456789; done",
        pid.display()
    );
    let over = Err("cell-out: printed more than 4096 bytes".to_owned());
    assert_eq!(run(&endless, 4096, 100_000), over);
    let child = std::fs::read_to_string(&pid).unwrap();
    let gone = !std::path::Path::new(&format!("/proc/{}", child.trim())).exists();
    assert!(gone, "{child}");
    assert_eq!(staged(&scratch), Vec::<String>::new());
    assert!(!scratch.path().join("cell-out").exists());
}

#[test]
fn the_tape_step_gives_the_generator_the_bytes_the_workload_bounds() {
    let workload = Workload::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(workload.tape_bytes(), 4096 + 64 * (8 + 9 + 8));
    assert!(TAPE.len() as u64 <= workload.tape_bytes());
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    std::fs::write(scratch.path().join("golden"), TAPE).unwrap();
    stand_in(&inputs, &format!("cat {}/golden", scratch.path().display()));
    let digest = Tape::parse(TAPE).unwrap().header.workload_sha256;
    let run = |budget: u64| taped(&inputs, ("made", &digest), budget, (&mut clock(), u64::MAX));
    assert_eq!(run(TAPE.len() as u64), Ok(Tape::parse(TAPE).unwrap()));
    let short = TAPE.len() as u64 - 1;
    let over = format!("cell-tape: printed more than {short} bytes");
    assert_eq!(run(short), Err(over));
}

#[test]
fn a_tape_line_above_4096_bytes_is_refused_ahead_of_the_tape_s_reader() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let digest = Tape::parse(TAPE).unwrap().header.workload_sha256;
    let mut lines = TAPE.splitn(3, '\n');
    let (header, section, rows) = (
        lines.next().unwrap(),
        lines.next().unwrap(),
        lines.next().unwrap(),
    );
    let golden = scratch.path().join("golden");
    stand_in(&inputs, &format!("cat {}", golden.display()));
    let run = |width: usize| {
        let wide = format!("[{}]", "0".repeat(width - 2));
        std::fs::write(&golden, format!("{header}\n{section}\n{wide}\n{rows}")).unwrap();
        let room = (TAPE.len() + width + 1) as u64;
        taped(&inputs, ("made", &digest), room, (&mut clock(), u64::MAX))
    };
    assert_eq!(run(4096), Err("line 3: a row".to_owned()));
    let above = "the tape: line 3 holds 4097 bytes, above 4096";
    assert_eq!(run(4097), Err(above.to_owned()));
}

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

/// `relayed` requires every line to match the judge's printed form and end with LF. A malformed line, CRLF terminator, or unterminated final line yields `Err` for the entire input. For a repeated measure name, `Err` identifies the name.
#[test]
fn a_line_outside_the_judges_form_is_refused() {
    let valid = line("made.origin-load", "2", "1", "3");
    let whole = format!("{valid}\n");
    assert_eq!(relayed(&whole, "made"), Ok(vec![valid.clone()]));
    let cut = "measure-judge printed a last line with no line feed";
    assert_eq!(relayed(&valid, "made").unwrap_err(), cut);
    assert_eq!(
        relayed(&format!("{whole}{valid}"), "made").unwrap_err(),
        cut
    );
    assert!(relayed(&format!("{valid}\r\n"), "made").is_err());
    assert!(relayed("\n", "made").is_err());
    assert!(relayed(&format!("{whole}\n"), "made").is_err());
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
        assert!(
            relayed(&format!("{refused}\n"), "made").is_err(),
            "{refused}"
        );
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
