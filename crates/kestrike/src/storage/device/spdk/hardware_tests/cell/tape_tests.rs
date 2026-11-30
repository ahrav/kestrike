//! The golden tape reads whole, and each malformed copy of it is refused.

use super::phases_tests::TAPE;
use super::tape::Tape;

/// The golden tape reads with its 8 load rows and `rate * 3` open rows; a changed row, a short section, another form, a line behind the last section, a missing last line feed and an empty tape are each refused.
#[test]
fn a_malformed_tape_is_refused() {
    let rows = Tape::parse(TAPE).unwrap();
    assert_eq!(rows.load.len(), 8);
    assert_eq!(rows.open.len() as u64, rows.rate * 3);
    for changed in [
        TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"fill\",0,1,1 ]", 1),
        TAPE.replacen("[null,\"fill\",0,1,1]", "[0,\"fill\",0,1,1]", 1),
        TAPE.replacen("\"get\"", "\"put\"", 1),
        TAPE.replacen(
            "{\"section\":\"load\",\"rows\":8}",
            "{\"section\":\"load\",\"rows\":9}",
            1,
        ),
        TAPE.replacen("\"form\":1", "\"form\":2", 1),
        format!("{TAPE}[null,\"get\",0,1,1]\n"),
        TAPE.trim_end().to_owned(),
        String::new(),
    ] {
        assert!(Tape::parse(&changed).is_err(), "{changed}");
    }
}

fn refusal(text: &str) -> String {
    Tape::parse(text).unwrap_err()
}

#[test]
fn a_row_of_another_operation_version_or_offset_is_refused() {
    let tape = Tape::parse(TAPE).unwrap();
    let rate = u128::from(tape.rate);
    for (at, row) in tape.open.iter().enumerate() {
        let due = at as u128 * 1_000_000 / rate;
        assert_eq!(row.offset_us.map(u128::from), Some(due));
    }
    let (first, second) = (tape.open[0], tape.open[1]);
    let line = |offset: u64, op: &str, row: &super::timed::Row, version: u64| {
        let (key, class) = (row.request.key, row.request.class);
        format!("\n[{offset},\"{op}\",{key},{class},{version}]\n")
    };
    let at = second.offset_us.unwrap();
    let stands = line(at, "get", &second, 1);
    assert!(TAPE.contains(&stands));
    for changed in [
        TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"get\",0,1,1]", 1),
        TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"fill\",0,1,2]", 1),
        TAPE.replacen(&stands, &line(at, "fill", &second, 1), 1),
        TAPE.replacen(&stands, &line(at, "get", &second, 2), 1),
        TAPE.replacen(&stands, &line(at + 1, "get", &second, 1), 1),
        TAPE.replacen(&stands, &line(u64::MAX, "get", &second, 1), 1),
        TAPE.replacen(&stands, &line(0, "get", &second, 1), 1),
    ] {
        assert_ne!(changed, TAPE);
        assert!(refusal(&changed).ends_with(": a row"), "{changed}");
    }
    let behind = TAPE.rfind("[null,\"get\"").unwrap();
    let swapped = format!(
        "{}{}",
        &TAPE[..behind],
        TAPE[behind..].replacen("get", "fill", 1)
    );
    assert!(refusal(&swapped).ends_with(": a row"));
    assert_eq!(first.offset_us, Some(0));
    assert_eq!(refusal(""), "the tape is empty");
    assert_eq!(refusal("\n"), "line 1: the tape's header");
}

#[test]
fn a_header_reads_in_the_generator_spelling_of_control_characters() {
    let rest = TAPE.split_once('\n').unwrap().1;
    let header = |kind: &str| {
        format!("{{\"form\":1,\"kind\":\"{kind}\",\"seed\":7,\"workload_sha256\":\"ab\"}}\n{rest}")
    };
    let spelled = "a\\u0009\\u000a\\u0001\\u000d\\u0008\\u000c\\\"\\\\n";
    let tape = Tape::parse(&header(spelled)).unwrap();
    assert_eq!(tape.header.kind, "a\t\n\u{1}\r\u{8}\u{c}\"\\n");
    assert_eq!(refusal(&header("a\\t")), "line 1: the tape's header");
}

#[test]
fn a_load_key_out_of_sequence_or_a_saturation_section_off_the_population_is_refused() {
    let saturation = "{\"section\":\"saturation\",\"rows\":8}";
    let last = "[null,\"get\",1,1,1]\n";
    assert!(TAPE.ends_with(last) && TAPE.contains(saturation));
    let short = TAPE.strip_suffix(last).unwrap();
    for (changed, refused) in [
        (
            TAPE.replacen("[null,\"fill\",3,1,1]", "[null,\"fill\",4,1,1]", 1),
            "line 6: a row".to_owned(),
        ),
        (
            TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"fill\",1,1,1]", 1),
            "line 3: a row".to_owned(),
        ),
        (
            TAPE.replacen("[null,\"get\",7,1,1]", "[null,\"get\",8,1,1]", 1),
            "line 22: a row".to_owned(),
        ),
        (
            short.replacen(saturation, &saturation.replace('8', "7"), 1),
            "line 21: the opening of section saturation".to_owned(),
        ),
        (
            format!("{TAPE}{last}").replacen(saturation, &saturation.replace('8', "9"), 1),
            "line 21: the opening of section saturation".to_owned(),
        ),
    ] {
        assert_ne!(changed, TAPE);
        assert_eq!(refusal(&changed), refused, "{changed}");
    }
}
