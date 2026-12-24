//! The golden tape reads whole, and each malformed copy of it is refused.

use super::ops::Op;
use super::phases_tests::{TAPE, lines_of};
use super::tape::Tape;

#[test]
fn a_malformed_tape_is_refused() {
    let tape = Tape::parse(TAPE).unwrap();
    for (section, rows) in [
        ("load", tape.load()),
        ("open", tape.open()),
        ("saturation", tape.saturation()),
    ] {
        let read: Vec<_> = (rows.iter())
            .map(|row| {
                let op = match row.request.op {
                    Op::Fill => "fill",
                    Op::Get => "get",
                    Op::Invalidate => "invalidate",
                    Op::Replace => "replace",
                };
                let request = row.request;
                serde_json::json!([
                    row.offset_us,
                    op,
                    request.key,
                    request.class,
                    request.version
                ])
            })
            .collect();
        assert!(!read.is_empty());
        assert_eq!(read, lines_of(TAPE, section), "{section}");
    }
    let rate = lines_of(TAPE, "open").len() as u64 / 3;
    assert_eq!(tape.rate(), rate);

    let at = |start: &str| {
        TAPE.lines()
            .position(|line| line.starts_with(start))
            .unwrap()
            + 1
    };
    let load = at("{\"section\":\"load\"");
    let open = at("{\"section\":\"open\"");
    let saturation = at("{\"section\":\"saturation\"");
    let lines = TAPE.lines().count();
    let cut = |lines: usize| -> String { TAPE.split_inclusive('\n').take(lines).collect() };
    let rated = format!(",\"rate\":{rate}}}");
    let row = format!("line {}: a row", load + 1);
    let opening = format!("line {open}: the opening of section open");
    for (changed, refusal) in [
        (
            TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"fill\",0,1,1 ]", 1),
            row.clone(),
        ),
        (
            TAPE.replacen("[null,\"fill\",0,1,1]", "[0,\"fill\",0,1,1]", 1),
            row,
        ),
        (
            TAPE.replacen("\"get\"", "\"put\"", 1),
            format!("line {}: a row", open + 1),
        ),
        (
            TAPE.replacen("\"rows\":8}", "\"rows\":9}", 1),
            format!("line {open}: a row"),
        ),
        (
            TAPE.replacen("\"form\":1", "\"form\":2", 1),
            "line 1: the tape's header".to_owned(),
        ),
        (
            format!("{TAPE}[null,\"get\",0,1,1]\n"),
            format!("line {}: a line behind the last section", lines + 1),
        ),
        (
            TAPE.trim_end().to_owned(),
            "the tape ends with no line feed".to_owned(),
        ),
        (String::new(), "the tape is empty".to_owned()),
        (TAPE.replacen(&rated, "}", 1), opening.clone()),
        (TAPE.replacen(&rated, ",\"rate\":0}", 1), opening),
        (
            TAPE.replacen("\"rows\":8}", &format!("\"rows\":8{rated}"), 1),
            format!("line {load}: the opening of section load"),
        ),
        (cut(lines - 1), "section saturation is short".to_owned()),
        (
            cut(saturation - 1),
            "section saturation is absent".to_owned(),
        ),
    ] {
        assert_ne!(changed, TAPE);
        assert_eq!(Tape::parse(&changed).unwrap_err(), refusal, "{changed}");
    }
}

fn refusal(text: &str) -> String {
    Tape::parse(text).unwrap_err()
}

struct Counted<'t> {
    left: &'t [u8],
    consumed: usize,
}

impl std::io::Read for Counted<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = self.left.read(into)?;
        self.consumed += read;
        Ok(read)
    }
}

impl std::io::BufRead for Counted<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        Ok(self.left)
    }

    fn consume(&mut self, read: usize) {
        self.left = &self.left[read..];
        self.consumed += read;
    }
}

#[test]
fn a_section_that_declares_another_count_than_the_workload_s_is_refused_ahead_of_its_rows() {
    let whole = Tape::parse(TAPE).unwrap();
    assert_eq!(Tape::read(TAPE.as_bytes(), [8, 9, 8]), Ok(whole));
    let offset = |section: &str| {
        let opening = TAPE.find(&format!("{{\"section\":\"{section}\"")).unwrap();
        opening + TAPE[opening..].find('\n').unwrap() + 1
    };
    for (rows, section, line, declared, given) in [
        ([7, 9, 8], "load", 2, 8, 7),
        ([9, 9, 8], "load", 2, 8, 9),
        ([8, 8, 8], "open", 11, 9, 8),
        ([8, 9, 7], "saturation", 21, 8, 7),
    ] {
        let mut counted = Counted {
            left: TAPE.as_bytes(),
            consumed: 0,
        };
        let refused = Tape::read(&mut counted, rows).unwrap_err();
        let named = format!(
            "line {line}: section {section} declares {declared} rows, and the workload gives {given}"
        );
        assert_eq!(refused, named);
        assert_eq!(counted.consumed, offset(section), "{section}");
    }
}

#[test]
fn a_row_of_another_operation_version_or_offset_is_refused() {
    let tape = Tape::parse(TAPE).unwrap();
    let rate = u128::from(tape.rate());
    for (at, row) in tape.open().iter().enumerate() {
        let due = at as u128 * 1_000_000 / rate;
        assert_eq!(row.offset_us.map(u128::from), Some(due));
    }
    let second = tape.open()[1];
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
        TAPE.replacen(
            &stands,
            &line(at, "get", &second, 1).replacen(&at.to_string(), "null", 1),
            1,
        ),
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
    assert_eq!(refusal("\n"), "line 1: the tape's header");
}

#[test]
fn a_header_holds_its_kind_and_its_digest_to_the_workload_s_forms() {
    let rest = TAPE.split_once('\n').unwrap().1;
    let digest = "0123456789abcdef".repeat(4);
    let header = |kind: &str, digest: &str| {
        format!(
            "{{\"form\":1,\"kind\":\"{kind}\",\"seed\":7,\"workload_sha256\":\"{digest}\"}}\n{rest}"
        )
    };
    let longest = "a-1".repeat(10) + "zz";
    for kind in ["a", "made-warm", "0-9", longest.as_str()] {
        let tape = Tape::parse(&header(kind, &digest)).unwrap();
        assert_eq!((tape.header().kind.as_str(), tape.header().seed), (kind, 7));
        assert_eq!(tape.header().workload_sha256, digest);
    }
    let long = longest.clone() + "z";
    let spelled = "a\\u0009";
    for kind in [
        "",
        long.as_str(),
        "Made",
        "a b",
        "a_b",
        "a\\t",
        spelled,
        "\u{e9}",
    ] {
        let refused = refusal(&header(kind, &digest));
        assert_eq!(refused, "line 1: the tape's header", "{kind:?}");
    }
    let upper = digest.to_uppercase();
    let other = digest.replacen('0', "g", 1);
    for digest in [
        "ab",
        &digest[1..],
        &format!("{digest}0"),
        &upper,
        &other,
        "",
    ] {
        let refused = refusal(&header("made", digest));
        assert_eq!(refused, "line 1: the tape's header", "{digest:?}");
    }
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

const COMPOSED_TAPE: &str = include_str!("fixtures/composed-tape.jsonl");
const COMPOSED_WORKLOAD: &str = include_str!("fixtures/composed-workload.json");

#[test]
fn the_writer_s_composed_tape_reads_with_both_words_in_its_open_section_and_a_replace_above_version_1()
 {
    let tape = Tape::parse(COMPOSED_TAPE).unwrap();
    let digest = super::tools::sha256_of(COMPOSED_WORKLOAD.as_bytes());
    assert_eq!(tape.header().workload_sha256, digest);
    let words = |rows: &[super::timed::Row]| -> Vec<Op> {
        let mut words: Vec<Op> = rows.iter().map(|row| row.request.op).collect();
        words.dedup();
        words
    };
    assert_eq!(words(tape.load()), [Op::Fill]);
    assert_eq!(words(tape.saturation()), [Op::Get]);
    let mut counts = [0; 3];
    for (at, row) in tape.open().iter().enumerate() {
        let (word, version) = match row.request.op {
            Op::Get => (0, 1),
            Op::Invalidate => (1, 1),
            Op::Replace => (2, at as u64 + 2),
            Op::Fill => panic!("open row {at} is a fill"),
        };
        counts[word] += 1;
        assert_eq!(row.request.version, version, "open row {at}");
    }
    assert_eq!(counts, [10, 3, 5]);
    let workload = super::inputs::Workload::parse(COMPOSED_WORKLOAD.as_bytes()).unwrap();
    let plan = workload.plan("made-run-1", 1 << 30, u64::MAX);
    let sized = workload.sized(&plan, &tape).unwrap();
    assert_eq!(sized.shape.keys, 8 + 3);
}

#[test]
fn an_invalidate_or_a_replace_outside_the_open_section_or_at_another_version_is_refused() {
    let replace = "[0,\"replace\",0,0,2]\n";
    let invalidate = "[166666,\"invalidate\",5,1,1]\n";
    for row in [replace, invalidate] {
        assert_eq!(COMPOSED_TAPE.matches(row).count(), 1, "{row}");
    }
    let changed = |from: &str, to: &str| COMPOSED_TAPE.replacen(from, to, 1);
    for admitted in [
        changed(replace, "[0,\"replace\",0,0,3]\n"),
        changed(replace, "[0,\"replace\",0,0,18446744073709551615]\n"),
        changed(replace, "[0,\"invalidate\",0,0,1]\n"),
        changed(replace, "[0,\"get\",0,0,1]\n"),
    ] {
        assert!(Tape::parse(&admitted).is_ok(), "{admitted}");
    }
    for refused in [
        changed(replace, "[0,\"replace\",0,0,1]\n"),
        changed(replace, "[0,\"replace\",0,0,0]\n"),
        changed(invalidate, "[166666,\"invalidate\",5,1,2]\n"),
        changed(invalidate, "[166666,\"invalidate\",5,1,0]\n"),
        changed(invalidate, "[166666,\"invalidated\",5,1,1]\n"),
        changed(replace, "[0,\"fill\",0,0,2]\n"),
        changed("[null,\"fill\",0,0,1]\n", "[null,\"replace\",0,0,2]\n"),
        changed("[null,\"fill\",0,0,1]\n", "[null,\"invalidate\",0,0,1]\n"),
        changed("[null,\"get\",6,0,1]\n", "[null,\"replace\",6,0,2]\n"),
        changed("[null,\"get\",6,0,1]\n", "[null,\"invalidate\",6,0,1]\n"),
    ] {
        assert_ne!(refused, COMPOSED_TAPE);
        assert!(refusal(&refused).ends_with(": a row"), "{refused}");
    }
}

#[test]
fn a_replace_at_or_below_an_earlier_replace_of_its_key_in_the_open_section_is_refused() {
    let first = "[666666,\"replace\",2,0,6]\n";
    let second = "[1833333,\"replace\",2,0,13]\n";
    for row in [first, second] {
        assert_eq!(COMPOSED_TAPE.matches(row).count(), 1, "{row}");
    }
    let at = |version: u64| {
        let row = format!("[1833333,\"replace\",2,0,{version}]\n");
        COMPOSED_TAPE.replacen(second, &row, 1)
    };
    assert!(Tape::parse(&at(7)).is_ok(), "version 7 behind version 6");
    for version in [2, 5, 6] {
        let refused = format!(
            "line 23: a replace of key 2 at version {version} behind its replace at version 6"
        );
        assert_eq!(refusal(&at(version)), refused);
    }
    let other = "[2833333,\"replace\",1,1,19]\n";
    assert_eq!(COMPOSED_TAPE.matches(other).count(), 1);
    let lower = COMPOSED_TAPE.replacen(other, "[2833333,\"replace\",1,1,2]\n", 1);
    assert!(
        Tape::parse(&lower).is_ok(),
        "key 1's first replace stands below the other keys' versions"
    );
}
