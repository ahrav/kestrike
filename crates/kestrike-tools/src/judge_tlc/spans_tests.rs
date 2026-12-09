//! Each case builds coverage reports as `tlc.log` text, reads them with [`tla_check::listed`] and asserts
//! one rule of [`unreached`] with a control arm in which the rule's outcome differs.

use super::{CONTAINS_CALLS, unreached};
use crate::json::Integer;
use crate::tla_check::{self, Location, Section};

/// A span's first line, first column, last line and last column.
type At = (usize, usize, usize, usize);

fn report(blocks: &[String]) -> String {
    format!(
        "The coverage statistics at 2026-11-20 08:18:21\n{}End of statistics.\n",
        blocks.concat()
    )
}

/// A header of the section `name` whose second count, the states generated, is `generated`.
fn header(name: &str, generated: u64) -> String {
    format!("<{name} line 10, col 1 to line 10, col 3 of module M>: 1:{generated}\n")
}

fn span(depth: usize, module: &str, (first, start, last, end): At, count: u64) -> String {
    format!(
        "  {}line {first}, col {start} to line {last}, col {end} of module {module}: {count}\n",
        "|".repeat(depth)
    )
}

fn at(module: &str, (first, start, last, end): At) -> Location {
    Location {
        module: module.to_owned(),
        first: (Integer::from(first), Integer::from(start)),
        last: (Integer::from(last), Integer::from(end)),
    }
}

fn entry(name: &str, module: &str, place: At) -> (String, Location) {
    (name.to_owned(), at(module, place))
}

fn listing(log: &str) -> Vec<Section> {
    match tla_check::listed(log) {
        Ok(listing) => listing,
        Err(error) => panic!("the report does not list: {error}"),
    }
}

/// The unreached spans of one model whose cases' logs are `logs`.
fn unreached_of(logs: &[String]) -> Vec<(String, Location)> {
    let listings: Vec<Vec<Section>> = logs.iter().map(|log| listing(log)).collect();
    let borrowed: Vec<&[Section]> = listings.iter().map(Vec::as_slice).collect();
    unreached(&borrowed)
}

const STALE: At = (333, 27, 333, 41);

fn stale(generated: u64, count: u64) -> String {
    report(&[
        header("CReturnStale", generated),
        span(0, "Identity", (331, 8, 331, 26), 9),
        span(0, "Identity", STALE, count),
        span(0, "Identity", (333, 48, 333, 88), 9),
    ])
}

#[test]
fn a_span_is_unreached_unless_positive_in_a_case_that_ran_its_section() {
    let found = vec![entry("CReturnStale", "Identity", STALE)];
    assert_eq!(
        unreached_of(&[stale(2, 0), stale(40, 0), stale(0, 0)]),
        found
    );
    assert_eq!(
        unreached_of(&[stale(2, 0), stale(40, 0), stale(0, 5)]),
        found,
        "a positive count in a case that did not run the section evaluates nothing"
    );
    assert_eq!(
        unreached_of(&[stale(2, 0), stale(40, 5), stale(0, 0)]),
        [],
        "a positive count in a second case that ran the section evaluates the span"
    );
}

#[test]
fn a_section_that_ran_in_a_case_takes_no_span_from_a_case_where_it_did_not_run() {
    let idle = report(&[
        header("CReturnStale", 0),
        span(0, "Identity", (40, 1, 40, 5), 0),
    ]);
    assert_eq!(unreached_of(&[stale(2, 5), idle.clone()]), []);
    assert_eq!(
        unreached_of(&[stale(0, 5), idle]),
        [entry("CReturnStale", "Identity", (40, 1, 40, 5))],
        "where no case ran the section, each span it lists is a candidate"
    );
}

const PARTS: [At; 4] = [
    (255, 8, 255, 41),
    (255, 46, 255, 84),
    (256, 8, 256, 43),
    (256, 48, 256, 83),
];

fn split(generated: u64) -> String {
    let mut blocks = vec![
        header("SBegin", generated),
        span(0, "Lifecycle", (254, 8, 254, 55), 5255),
    ];
    blocks.extend(PARTS.iter().map(|&part| span(0, "Lifecycle", part, 0)));
    report(&blocks)
}

#[test]
fn a_zero_span_inside_a_span_positive_in_another_case_is_evaluated() {
    let merged = report(&[
        header("SBegin", 7292),
        span(0, "Lifecycle", (255, 8, 255, 84), 7292),
        span(0, "Lifecycle", (256, 8, 256, 43), 7292),
        span(1, "Lifecycle", (256, 15, 256, 43), 7292),
        span(0, "Lifecycle", (256, 48, 256, 83), 7292),
    ]);
    assert_eq!(unreached_of(&[split(3), merged.clone()]), []);
    assert_eq!(unreached_of(&[split(0), merged]), []);
    let alone: Vec<_> = PARTS
        .iter()
        .map(|&part| entry("SBegin", "Lifecycle", part))
        .collect();
    assert_eq!(unreached_of(&[split(3)]), alone);
}

#[test]
fn a_helper_body_positive_at_one_call_is_evaluated_and_reported_once_when_zero_at_each() {
    let body = (175, 8, 175, 76);
    let helper = |second| {
        report(&[
            header("OFail", 9989),
            span(0, "Lifecycle", (223, 8, 223, 41), 54258),
            span(0, "Lifecycle", body, 0),
            span(0, "Lifecycle", (226, 29, 226, 47), 13544),
            span(0, "Lifecycle", body, second),
            span(0, "Lifecycle", (228, 11, 228, 16), 5498),
            span(0, "Lifecycle", body, 0),
        ])
    };
    assert_eq!(unreached_of(&[helper(2548)]), []);
    assert_eq!(
        unreached_of(&[helper(0)]),
        [entry("OFail", "Lifecycle", body)]
    );
}

#[test]
fn a_section_that_ran_in_no_case_reports_only_spans_no_section_evaluates() {
    let shape = |planted: &str| {
        report(&[
            "<Next line 368, col 1 to line 368, col 4 of module Identity (376 28 376 55)>: 1124:37980\n"
                .to_owned(),
            span(0, "Identity", (74, 12, 74, 30), 37980),
            span(1, "Identity", (74, 19, 74, 30), 37980),
            span(0, "Identity", (260, 8, 260, 42), 37980),
            "<Next line 368, col 1 to line 368, col 4 of module Identity (376 62 376 88)>: 0:0\n"
                .to_owned(),
            span(0, "Identity", (74, 12, 74, 30), 0),
            span(0, "Identity", (260, 8, 260, 42), 0),
            planted.to_owned(),
        ])
    };
    assert_eq!(unreached_of(&[shape("")]), []);
    assert_eq!(
        unreached_of(&[shape(&span(0, "Identity", (377, 1, 377, 9), 0))]),
        [entry("Next (376 62 376 88)", "Identity", (377, 1, 377, 9))]
    );
}

#[test]
fn an_occurrence_is_the_innermost_line_that_contains_the_span() {
    let outer = (333, 48, 333, 88);
    let with = |elsewhere: u64| {
        report(&[
            header("CReturnStale", 2),
            span(0, "Identity", outer, 2118850),
            span(1, "Identity", outer, 0),
            span(0, "Identity", (334, 8, 334, 120), 2118850),
            span(0, "Identity", outer, elsewhere),
        ])
    };
    assert_eq!(
        unreached_of(&[with(0)]),
        [entry("CReturnStale", "Identity", outer)]
    );
    assert_eq!(
        unreached_of(&[with(7)]),
        [],
        "a line of the span with no nested line that contains it is an occurrence"
    );
}

#[test]
fn a_nested_zero_span_is_reported_once_by_its_outermost_span_of_the_same_module() {
    let nested = |module: &str| {
        report(&[
            header("CReturnStale", 2),
            span(0, "Identity", STALE, 0),
            span(1, module, (333, 27, 333, 35), 0),
            span(0, "Identity", (333, 48, 333, 88), 9),
        ])
    };
    assert_eq!(
        unreached_of(&[nested("Identity"), stale(0, 0)]),
        [entry("CReturnStale", "Identity", STALE)]
    );
    assert_eq!(
        unreached_of(&[nested("IdentityMC"), stale(0, 0)]),
        [
            entry("CReturnStale", "Identity", STALE),
            entry("CReturnStale", "IdentityMC", (333, 27, 333, 35)),
        ],
        "a span of another module with the same lines lies inside no span of this one"
    );
}

#[test]
fn a_helper_listed_apart_with_zero_and_merged_with_a_count_is_evaluated() {
    let parts = [
        span(0, "M", (11, 8, 11, 20), 5),
        span(1, "M", (20, 8, 20, 12), 0),
        span(1, "M", (20, 17, 20, 30), 0),
    ];
    let merged = |count| {
        [
            span(0, "M", (12, 8, 12, 20), 5),
            span(1, "M", (20, 8, 20, 30), count),
        ]
    };
    let act = |generated, merged: &[String]| {
        let mut blocks = vec![header("Act", generated)];
        blocks.extend(parts.iter().cloned());
        blocks.extend(merged.iter().cloned());
        report(&blocks)
    };
    assert_eq!(unreached_of(&[act(2, &merged(4))]), []);
    let other = report(&[[header("Other", 2)].as_slice(), &merged(4)].concat());
    assert_eq!(unreached_of(&[act(0, &[]), other]), []);
    assert_eq!(
        unreached_of(&[act(2, &merged(0))]),
        [entry("Act", "M", (20, 8, 20, 30))],
        "with the merged count at 0 the body is reported once, by the merged span"
    );
}

#[test]
fn a_helper_body_folded_into_an_evaluated_call_is_reported_where_listed_at_zero() {
    let body = (75, 13, 75, 50);
    let wrong = |listed: &[String]| {
        let mut blocks = vec![
            header("WrongOp", 514380),
            span(0, "Identity", (183, 8, 183, 21), 514380),
        ];
        blocks.extend(listed.iter().cloned());
        report(&blocks)
    };
    let conflict = report(&[
        header("Conflict", 0),
        span(0, "Identity", (192, 8, 192, 37), 25978770),
        span(0, "Identity", body, 0),
        span(0, "Identity", (208, 8, 208, 77), 0),
    ]);
    assert_eq!(
        unreached_of(&[wrong(&[]), conflict.clone()]),
        [
            entry("Conflict", "Identity", body),
            entry("Conflict", "Identity", (208, 8, 208, 77)),
        ]
    );
    assert_eq!(
        unreached_of(&[wrong(&[span(1, "Identity", body, 9)]), conflict]),
        [entry("Conflict", "Identity", (208, 8, 208, 77))],
        "a section of another case that lists the body with a count evaluates it"
    );
}

#[test]
fn sections_compare_apart_and_entries_sort_by_location_then_section() {
    let inner = |count| span(0, "M", (20, 8, 20, 30), count);
    let log = report(&[
        header("Aa", 2),
        inner(4),
        header("Bb", 2),
        inner(0),
        header("Cc", 2),
        span(0, "M", (18, 1, 22, 40), 0),
        header("Dd", 2),
        inner(0),
    ]);
    assert_eq!(
        unreached_of(&[log]),
        [
            entry("Cc", "M", (18, 1, 22, 40)),
            entry("Bb", "M", (20, 8, 20, 30)),
            entry("Dd", "M", (20, 8, 20, 30)),
        ]
    );
}

#[test]
fn an_occurrence_ends_where_the_next_line_at_its_depth_starts() {
    let log = |sibling: &str| {
        report(&[
            header("Act", 2),
            span(0, "M", (20, 8, 20, 30), 4),
            sibling.to_owned(),
            span(1, "M", (20, 8, 20, 30), 0),
        ])
    };
    assert_eq!(unreached_of(&[log(&span(0, "M", (11, 8, 11, 20), 5))]), []);
    assert_eq!(
        unreached_of(&[log("")]),
        [entry("Act", "M", (20, 8, 20, 30))],
        "without the sibling the nested line with 0 is the positive line's occurrence"
    );
}

#[test]
fn a_nested_line_that_contains_the_span_decides_after_one_that_does_not() {
    let log = |elsewhere: u64| {
        report(&[
            header("Act", 2),
            span(0, "M", (20, 1, 20, 40), 4),
            span(1, "M", (20, 1, 20, 5), 3),
            span(1, "M", (20, 8, 20, 30), 0),
            span(0, "M", (20, 8, 20, 30), elsewhere),
        ])
    };
    assert_eq!(
        unreached_of(&[log(0)]),
        [entry("Act", "M", (20, 8, 20, 30))]
    );
    assert_eq!(
        unreached_of(&[log(6)]),
        [],
        "a positive occurrence of the span at depth 0 evaluates it"
    );
}

#[test]
fn a_zero_span_with_a_smaller_positive_span_inside_it_is_evaluated() {
    let inside = report(&[
        header("CReturnStale", 2),
        span(0, "Identity", (331, 8, 331, 26), 9),
        span(0, "Identity", STALE, 0),
        span(1, "Identity", (333, 37, 333, 41), 3),
        span(0, "Identity", (333, 48, 333, 88), 9),
    ]);
    assert_eq!(unreached_of(&[inside]), []);
    assert_eq!(
        unreached_of(&[stale(2, 0)]),
        [entry("CReturnStale", "Identity", STALE)]
    );
}

/// `nested_calls` counts the `contains` calls that `unreached` makes on one section of `lines` spans,
/// one per depth. Each span encloses the next; the innermost has count 0 and all others count 5.
fn nested_calls(lines: usize) -> u64 {
    let mut blocks = vec![header("Act", 2)];
    blocks.extend((0..lines).map(|at| {
        let count = if at + 1 == lines { 0 } else { 5 };
        span(at, "M", (100, 1 + at, 100, 1000 - at), count)
    }));
    let listing = listing(&report(&blocks));
    assert_eq!(listing[0].spans.len(), lines);
    CONTAINS_CALLS.set(0);
    let found = unreached(&[&listing]);
    let calls = CONTAINS_CALLS.get();
    assert_eq!(found, [entry("Act", "M", (100, lines, 100, 1001 - lines))]);
    calls
}

/// `spread_calls` counts the `contains` calls that `unreached` makes on one section of `lines` zero
/// spans and one positive span, all at depth 0: half nest outward around line 1000, half nest inward
/// on line 1000, and the positive span 2000:1-2000:2 lies apart. The section ran where `generated` is
/// positive.
fn spread_calls(lines: usize, generated: u64) -> u64 {
    let half = lines / 2;
    let mut blocks = vec![header("Act", generated)];
    blocks.extend((0..half).map(|at| span(0, "M", (999 - at, 1, 1001 + at, 9), 0)));
    blocks.extend((0..half).map(|at| span(0, "M", (1000, 1 + at, 1000, lines - at), 0)));
    blocks.push(span(0, "M", (2000, 1, 2000, 2), 3));
    let listing = listing(&report(&blocks));
    assert_eq!(listing[0].spans.len(), lines + 1);
    CONTAINS_CALLS.set(0);
    let found = unreached(&[&listing]);
    let calls = CONTAINS_CALLS.get();
    assert_eq!(found, [entry("Act", "M", (1000 - half, 1, 1000 + half, 9))]);
    calls
}

#[test]
fn the_rule_s_work_grows_with_the_square_of_the_span_lines() {
    let (small, large) = (nested_calls(64), nested_calls(128));
    assert!(small > 64, "{small} calls for 64 nested lines");
    assert!(
        large <= 5 * small,
        "{large} calls for 128 nested lines, {small} for 64"
    );
    for generated in [2, 0] {
        let (small, large) = (spread_calls(64, generated), spread_calls(128, generated));
        assert!(small > 64, "{small} calls for 64 lines");
        assert!(
            large <= 5 * small,
            "{large} calls for 128 lines, {small} for 64"
        );
    }
}
