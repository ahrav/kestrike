use std::io::Cursor;

use crate::samples::{LINE_LIMIT, Samples, nearest_rank, read};

pub(crate) const CLEAN: &str = "{\"form\":1,\"kind\":\"ebs\",\"seed\":3,\"workload_sha256\":\"ab\",\"run\":\"check-1-2-3\"}\n\
{\"phase\":\"load\",\"begin_us\":1}\n\
[1,1,2,\"fill\",0,8192,\"acked\"]\n\
[1,1,2,\"fill\",1,15743,\"acked\"]\n\
{\"phase\":\"load\",\"end_us\":2}\n\
{\"phase\":\"steady\",\"begin_us\":3}\n\
[3,3,4,\"get\",0,8192,\"hit\"]\n\
[3,3,4,\"get\",7,8076,\"miss\"]\n\
[3,4,5,\"fill\",7,8076,\"acked\"]\n\
{\"phase\":\"steady\",\"end_us\":5}\n\
{\"phase\":\"saturation\",\"begin_us\":6}\n\
[6,6,16,\"get\",1,15743,\"hit\"]\n\
[6,7,10,\"get\",0,8192,\"hit\"]\n\
[7,8,9,\"get\",1,15743,\"hit\"]\n\
{\"phase\":\"saturation\",\"end_us\":20}\n\
{\"phase\":\"restart\",\"begin_us\":21,\"command_us\":22}\n\
[22,22,23,\"get\",0,8192,\"hit\"]\n\
{\"phase\":\"restart\",\"end_us\":24}\n\
{\"phase\":\"refill\",\"begin_us\":25,\"command_us\":26}\n\
[26,26,27,\"fill\",0,8192,\"acked\"]\n\
[26,26,27,\"fill\",1,15743,\"acked\"]\n\
{\"phase\":\"refill\",\"end_us\":28}\n";

pub(crate) fn samples(text: &str) -> Samples {
    read(Cursor::new(text)).expect("the samples file reads")
}

fn refused(text: impl AsRef<[u8]>) -> String {
    read(Cursor::new(text)).expect_err("the samples file is refused")
}

#[test]
fn a_clean_file_gives_its_header_its_distinct_rows_and_the_saturation_s_hits() {
    let found = samples(CLEAN);
    let header = &found.header;
    assert_eq!((header.kind.as_str(), header.seed), ("ebs", 3));
    assert_eq!(
        (header.workload_sha256.as_str(), header.run.as_str()),
        ("ab", "check-1-2-3")
    );
    assert_eq!(found.gets, 3);
    assert_eq!(found.hit_us, [10, 3, 1]);
    assert_eq!(found.hit_bytes, 15_743 + 8_192 + 15_743);
    assert_eq!((found.fills, found.span_us), (2, [1, 2, 14, 3, 3]));
    let counts = found.distinct.each_ref().map(|kinds| kinds.len());
    assert_eq!(counts, [2, 3, 2, 1, 2]);
    assert!(found.distinct[2].contains(&("get", 1, 15743, "hit")));
    assert!(found.distinct[1].contains(&("fill", 7, 8076, "acked")));
}

#[test]
fn a_saturation_get_that_is_no_hit_counts_as_a_get_alone() {
    let text = CLEAN.replace(
        "[6,7,10,\"get\",0,8192,\"hit\"]",
        "[6,7,10,\"get\",0,8192,\"miss\"]",
    );
    let found = samples(&text);
    assert_eq!((found.gets, found.hit_us.len()), (3, 2));
    assert_eq!(found.hit_bytes, 15_743 + 15_743, "the miss's 8,192 bytes");
    assert!(found.distinct[2].contains(&("get", 0, 8192, "miss")));
}

#[test]
fn saturation_hits_whose_bytes_sum_to_the_last_number_of_64_bits_or_past_it_are_refused() {
    let hit = "[6,7,10,\"get\",0,8192,\"hit\"]";
    assert_eq!(CLEAN.matches(hit).count(), 1);
    // The saturation's two other hits hold 15,743 bytes each, one ahead of this row and one behind it.
    let others = 2 * 15_743;
    let with = |bytes: u64| CLEAN.replace(hit, &format!("[6,7,10,\"get\",0,{bytes},\"hit\"]"));
    let below = u64::MAX - 1 - others;
    assert_eq!(samples(&with(below)).hit_bytes, u64::MAX - 1);
    let fault = "of the samples file: saturation hits of 18446744073709551615 bytes or more";
    for (bytes, line) in [(below + 1, 14), (u64::MAX - 15_743, 13), (u64::MAX, 13)] {
        assert_eq!(refused(with(bytes)), format!("line {line} {fault}"));
    }
}

#[test]
fn a_fill_of_the_load_that_is_not_acknowledged_is_left_out_of_the_fills() {
    let text = CLEAN.replace(
        "[1,1,2,\"fill\",0,8192,\"acked\"]",
        "[1,1,2,\"fill\",0,8192,\"refused\"]",
    );
    assert_eq!(samples(&text).fills, 1);
}

#[test]
fn a_file_of_another_form_is_refused_by_the_line_and_its_fault() {
    let cases = [
        (
            "{\"form\":1,",
            "{\"form\":2,",
            "line 1 of the samples file: a header of another form",
        ),
        (
            ",\"run\":\"check-1-2-3\"}",
            ",\"run\":\"check-1-2-3\",\"more\":1}",
            "a header of another form",
        ),
        (
            "{\"phase\":\"steady\",\"begin_us\":3}\n",
            "",
            "line 6 of the samples file: a row outside a phase",
        ),
        (
            "{\"phase\":\"steady\",\"begin_us\":3}",
            "{\"phase\":\"restart\",\"begin_us\":3}",
            "out of the writer's order",
        ),
        (
            "{\"phase\":\"load\",\"end_us\":2}\n",
            "",
            "a phase that opens inside a phase",
        ),
        (
            "{\"phase\":\"load\",\"end_us\":2}",
            "{\"phase\":\"steady\",\"end_us\":2}",
            "a phase that is not open",
        ),
        (
            "{\"phase\":\"load\",\"end_us\":2}",
            "{\"phase\":\"load\",\"end_us\":2,\"more\":1}",
            "a phase line of no known form",
        ),
        (
            "{\"phase\":\"load\",\"end_us\":2}",
            "{\"phase\":\"load\",\"end_us\":0}",
            "line 5 of the samples file: a phase that ends before it begins",
        ),
        (
            "{\"phase\":\"load\",\"end_us\":2}",
            "{\"phase\":\"warm\",\"end_us\":2}",
            "a phase line of no known form",
        ),
        (
            "[1,1,2,\"fill\",0,8192,\"acked\"]",
            "[1,1,2,\"get\",0,8192,\"hit\"]",
            "a phase that holds fills alone",
        ),
        (
            "[26,26,27,\"fill\",0,8192,\"acked\"]",
            "[26,26,27,\"get\",0,8192,\"hit\"]",
            "a phase that holds fills alone",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,11,10,\"get\",0,8192,\"hit\"]",
            "a row that ends before it starts",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",0,8192]",
            "a line of no known form",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",0,8192,\"hit\",1]",
            "a line of no known form",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,07,10,\"get\",0,8192,\"hit\"]",
            "a line of no known form",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",0,8192,\"acked\"]",
            "a line of no known form",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"invalidate\",0,8192,\"acked\"]",
            "a line of no known form",
        ),
        (
            "[3,4,5,\"fill\",7,8076,\"acked\"]",
            "[3,4,5,\"fill\",7,8076,\"hit\"]",
            "a line of no known form",
        ),
        (
            "[3,4,5,\"fill\",7,8076,\"acked\"]",
            "[3,4,5,\"fill\",7,8076,\"mismatched\"]",
            "a line of no known form",
        ),
        (
            "{\"phase\":\"refill\",\"end_us\":28}\n",
            "{\"phase\":\"refill\",\"end_us\":28}",
            "a last line with no line feed",
        ),
        (
            "{\"phase\":\"refill\",\"end_us\":28}\n",
            "",
            "a phase still open at the end of the file",
        ),
    ];
    for (from, to, fault) in cases {
        assert!(CLEAN.contains(from), "{from}");
        let said = refused(CLEAN.replacen(from, to, 1));
        assert!(said.contains(fault), "{from} -> {to}: {said}");
    }
}

#[test]
fn a_file_that_ends_early_or_holds_a_long_or_non_utf8_line_is_refused() {
    assert_eq!(refused(""), "the samples file is empty");
    let (two, _) = CLEAN
        .split_once("{\"phase\":\"saturation\"")
        .expect("the saturation opens");
    assert_eq!(
        refused(two),
        "the samples file ends after 2 of its 5 phases"
    );
    let long = format!("{}\n", "1".repeat(LINE_LIMIT + 1));
    assert!(
        refused(CLEAN.replacen("[1,1,2,\"fill\",0,8192,\"acked\"]\n", &long, 1))
            .contains("a line above the limit")
    );
    let mut bytes = CLEAN.as_bytes().to_vec();
    let at = CLEAN.find("acked").expect("a fill row");
    bytes[at] = 0xff;
    assert!(refused(bytes).contains("line 3 of the samples file: bytes that are not UTF-8"));
}

#[test]
fn the_nearest_rank_counts_from_1_and_rounds_the_rank_up() {
    let ascending = |count: u64| (1..=count).rev().collect::<Vec<u64>>();
    assert_eq!(nearest_rank(&mut ascending(100), 99), Some(99));
    assert_eq!(nearest_rank(&mut ascending(101), 99), Some(100));
    assert_eq!(nearest_rank(&mut ascending(200), 99), Some(198));
    assert_eq!(nearest_rank(&mut ascending(1), 99), Some(1));
    assert_eq!(nearest_rank(&mut ascending(3), 100), Some(3));
    assert_eq!(nearest_rank(&mut [], 99), None);
    assert_eq!(nearest_rank(&mut [5, 1, 9], 50), Some(5));
}
