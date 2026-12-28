use std::collections::HashMap;

use super::{Admission, Entry, Finding, Mark, findings, marked_lines, tree_entries};
use crate::text::Text;

/// The tests assemble attributes at run time, so no source line of this file opens with one the scan
/// refuses.
const HASH: &str = "#";

fn record(head: &str, path: &[u8], number: &str, line: &[u8]) -> Vec<u8> {
    let mut bytes = format!("{head}:").into_bytes();
    bytes.extend_from_slice(path);
    bytes.push(0);
    bytes.extend_from_slice(number.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(line);
    bytes.push(b'\n');
    bytes
}

fn lines(found: &[Finding]) -> Vec<String> {
    found.iter().map(Finding::line).collect()
}

fn attribute_lines(records: &[u8], head: &str) -> Result<HashMap<Vec<u8>, String>, usize> {
    marked_lines(records, head).map(|marked| {
        marked
            .into_iter()
            .map(|(path, mark)| (path, mark.detail))
            .collect()
    })
}

fn judged(paths: &[Vec<u8>], marked: &HashMap<Vec<u8>, String>) -> Vec<Finding> {
    let entries: Vec<Entry> = paths
        .iter()
        .map(|path| Entry {
            path: path.clone(),
            regular: true,
            id: None,
            size: None,
        })
        .collect();
    let marked = marked
        .iter()
        .map(|(path, detail)| {
            let detail = detail.clone();
            let mark = Mark {
                detail,
                credited: false,
            };
            (path.clone(), mark)
        })
        .collect();
    findings(&entries, &marked, &[], &[], false)
}

#[test]
fn a_listing_record_without_a_tab_names_the_empty_path_and_an_empty_record_names_none() {
    let listing = b"100644 blob 1      12\ta/b.rs\0\0no tab\x00040000 tree 2       -\tc\td\0\
                    160000 commit 3 -\tm\x00100755 blob 4     BAD\tx\x00100664 blob 5 7\ty\0";
    let found = tree_entries(listing);
    assert_eq!(
        found
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec![
            b"a/b.rs".to_vec(),
            Vec::new(),
            b"c\td".to_vec(),
            b"m".to_vec(),
            b"x".to_vec(),
            b"y".to_vec()
        ]
    );
    assert_eq!(
        found
            .iter()
            .map(|entry| (entry.regular, entry.id.clone(), entry.size))
            .collect::<Vec<_>>(),
        vec![
            (true, Some(b"1".to_vec()), Some(12)),
            (false, None, None),
            (false, Some(b"2".to_vec()), None),
            (false, Some(b"3".to_vec()), None),
            (true, Some(b"4".to_vec()), None),
            (true, Some(b"5".to_vec()), Some(7)),
        ]
    );
}

#[test]
fn white_space_of_python_s_class_opens_an_attribute_line() {
    let bench = format!("\u{1f}{HASH}\u{1c}[ bench\u{1d}]");
    let feature = format!("{HASH}![feature(\u{1f}test\u{1e})]");
    let mut records = record("abc", b"a.rs", "4", bench.as_bytes());
    records.extend(record("abc", b"b.rs", "9", feature.as_bytes()));
    let wide = format!("{HASH}\u{a0}[bench]");
    let ideographic = format!("\u{3000}{HASH}![feature(\u{2003}test)]");
    let spaced = format!("{HASH}\u{1c}!\u{1d}[\u{1e}feature\u{1f}( \u{1f}test\u{1c} , x)]");
    records.extend(record("abc", b"c.rs", "2", wide.as_bytes()));
    records.extend(record("abc", b"d.rs", "3", ideographic.as_bytes()));
    records.extend(record("abc", b"e.rs", "5", spaced.as_bytes()));
    let found = attribute_lines(&records, "abc").expect("the records are well formed");
    assert_eq!(found[&b"a.rs".to_vec()], "line 4 holds #[bench]");
    assert_eq!(found[&b"b.rs".to_vec()], "line 9 holds #![feature(test)]");
    assert_eq!(found[&b"c.rs".to_vec()], "line 2 holds #[bench]");
    assert_eq!(found[&b"d.rs".to_vec()], "line 3 holds #![feature(test)]");
    assert_eq!(found[&b"e.rs".to_vec()], "line 5 holds #![feature(test)]");
}

#[test]
fn a_byte_that_is_no_utf8_behind_an_attribute_leaves_the_line_counted() {
    let bench = [HASH.as_bytes(), b"[bench] \xff"].concat();
    let feature = [HASH.as_bytes(), b"![feature(test)] \xc3"].concat();
    let mut records = record("abc", b"a.rs", "1", &bench);
    records.extend(record("abc", b"b.rs", "2", &feature));
    let found = attribute_lines(&records, "abc").expect("the records are well formed");
    assert_eq!(found[&b"a.rs".to_vec()], "line 1 holds #[bench]");
    assert_eq!(found[&b"b.rs".to_vec()], "line 2 holds #![feature(test)]");
}

#[test]
fn the_first_attribute_line_of_a_rust_path_counts_and_other_paths_pass() {
    let bench = format!("{HASH}[bench]");
    let near = format!("{HASH}![feature(tests, test_2018)]");
    let mut records = record("abc", b"a.rs", "1", near.as_bytes());
    records.extend(record("abc", b"a.rs", "2", bench.as_bytes()));
    records.extend(record("abc", b"a.rs", "3", bench.as_bytes()));
    records.extend(record("abc", b"notes.md", "1", bench.as_bytes()));
    records.extend(record("abc", b"x.rsx", "1", bench.as_bytes()));
    let found = attribute_lines(&records, "abc").expect("the records are well formed");
    assert_eq!(
        found,
        HashMap::from([(b"a.rs".to_vec(), "line 2 holds #[bench]".to_owned())])
    );
}

#[test]
fn a_path_may_hold_a_line_feed_and_a_line_a_nul() {
    let line = format!("{HASH}[bench] \0 after a NUL");
    let records = record("abc", b"two\nlines.rs", "7", line.as_bytes());
    let found = attribute_lines(&records, "abc").expect("the records are well formed");
    assert_eq!(found[&b"two\nlines.rs".to_vec()], "line 7 holds #[bench]");
}

#[test]
fn a_record_of_no_form_git_writes_names_its_first_byte() {
    let bench = format!("{HASH}[bench]");
    let good = record("abc", b"a.rs", "1", b"fn f() {}");
    let mut records = good.clone();
    records.extend(b"abc:b.rs\x001");
    assert_eq!(attribute_lines(&records, "abc"), Err(good.len()));
    let mut records = good.clone();
    records.extend(b"abc:b.rs with no NUL\n");
    assert_eq!(attribute_lines(&records, "abc"), Err(good.len()));
    let mut records = good.clone();
    records.extend(b"abc:b.rs\x001\x00no line feed");
    assert_eq!(attribute_lines(&records, "abc"), Err(good.len()));
    let mut records = good.clone();
    records.extend(record("abc", b"c.rs", "1x", bench.as_bytes()));
    assert_eq!(attribute_lines(&records, "abc"), Err(good.len()));
    let mut records = good;
    records.extend(record("abc", b"c.rs", "1x", b"fn g() {}"));
    assert_eq!(
        attribute_lines(&records, "abc").map(|found| found.len()),
        Ok(0)
    );
    for number in ["", "-", "+1", "--1", "1-"] {
        let records = record("abc", b"c.rs", number, bench.as_bytes());
        assert_eq!(attribute_lines(&records, "abc"), Err(0), "{number:?}");
    }
}

#[test]
fn a_line_number_past_i32_max_takes_the_sign_git_writes() {
    let bench = format!("{HASH}[bench]");
    let feature = format!("{HASH}![feature(test)]");
    let mut records = record("abc", b"a.rs", "-2147483648", bench.as_bytes());
    records.extend(record("abc", b"b.rs", "-2147483648", feature.as_bytes()));
    records.extend(record("abc", b"c.rs", "-1", bench.as_bytes()));
    let marked = attribute_lines(&records, "abc").expect("the records are of Git's form");
    let paths = [
        b"a.rs".to_vec(),
        b"b.rs".to_vec(),
        b"c.rs".to_vec(),
        b"perf.data".to_vec(),
    ];
    assert_eq!(
        lines(&judged(&paths, &marked)),
        [
            "refuses bench-line:a.rs line -2147483648 holds #[bench]\n",
            "refuses bench-line:b.rs line -2147483648 holds #![feature(test)]\n",
            "refuses bench-line:c.rs line -1 holds #[bench]\n",
            "refuses profile-output:perf.data is named as perf data\n",
        ]
    );
}

#[test]
fn each_class_judges_a_path_by_whole_components() {
    let paths: Vec<Vec<u8>> = [
        "crates/a/benches/hot.rs",
        "crates/a/benches",
        "src/bench/mod.rs",
        "docs/benchmarks",
        "src/workbench/mod.rs",
        "crates/a/bench.rs",
        "perf.data",
        "x/perf.data.old",
        "perf.database",
    ]
    .iter()
    .map(|path| path.as_bytes().to_vec())
    .collect();
    assert_eq!(
        lines(&judged(&paths, &HashMap::new())),
        [
            "refuses bench-path:docs/benchmarks has a component named benchmarks\n",
            "refuses bench-path:src/bench/mod.rs has a component named bench\n",
            "refuses benches-path:crates/a/benches/hot.rs lies under a benches directory\n",
            "refuses profile-output:perf.data is named as perf data\n",
            "refuses profile-output:x/perf.data.old is named as perf data\n",
        ]
    );
}

#[test]
fn a_byte_that_is_no_utf8_is_one_character_of_a_profiler_s_name_and_sorts_as_a_surrogate() {
    let paths = vec![
        b"bad\xff.folded".to_vec(),
        "benches/\u{1f600}.rs".as_bytes().to_vec(),
        b"benches/\xff.rs".to_vec(),
        b"heaptrack.\xff.gz".to_vec(),
    ];
    assert_eq!(
        lines(&judged(&paths, &HashMap::new())),
        [
            "refuses benches-path:'benches/\\udcff.rs' lies under a benches directory\n",
            "refuses benches-path:benches/\u{1f600}.rs lies under a benches directory\n",
            "refuses profile-output:'bad\\udcff.folded' is named as folded stacks\n",
            "refuses profile-output:'heaptrack.\\udcff.gz' is named as a heaptrack record\n",
        ]
    );
}

#[test]
fn each_wildcard_of_a_profiler_s_name_takes_a_byte_that_is_no_utf8() {
    let rows: [(&[u8], &str); 8] = [
        (b"\xffflamegraph.svg", "a flame graph"),
        (b"\xff.folded", "folded stacks"),
        (b"callgrind.out.\xff", "Callgrind output"),
        (b"cachegrind.out.\xff", "Cachegrind output"),
        (b"massif.out.\xff", "Massif output"),
        (b"dhat.out.\xff", "DHAT output"),
        (b"heaptrack.\xff.zst", "a heaptrack record"),
        (b"\xff.profraw", "an LLVM profile"),
    ];
    for (name, kind) in rows {
        let found = judged(&[name.to_vec()], &HashMap::new());
        let details: Vec<&str> = found
            .iter()
            .map(|finding| finding.detail.as_str())
            .collect();
        assert_eq!(details, [format!("is named as {kind}")], "{kind}");
        assert_eq!(found[0].class, "profile-output");
    }
}

#[test]
fn a_name_two_profiler_rows_match_gives_a_line_for_each() {
    assert_eq!(
        lines(&judged(
            &[b"callgrind.out.folded".to_vec()],
            &HashMap::new()
        )),
        [
            "refuses profile-output:callgrind.out.folded is named as Callgrind output\n",
            "refuses profile-output:callgrind.out.folded is named as folded stacks\n",
        ]
    );
}

#[test]
fn a_line_feed_ends_no_profiler_s_name_and_a_path_that_holds_one_prints_quoted() {
    let paths = vec![b"a\nb.folded".to_vec(), b"benches/a\nb".to_vec()];
    let found = judged(&paths, &HashMap::new());
    assert_eq!(
        lines(&found),
        ["refuses benches-path:'benches/a\\nb' lies under a benches directory\n"]
    );
    assert_eq!(found[0].path, Text::from("benches/a\nb"));
}

#[test]
fn one_path_refused_by_several_classes_gives_a_line_for_each() {
    let path = b"src/bench/benchmarks/benches/callgrind.out.rs".to_vec();
    let marked = HashMap::from([(path.clone(), "line 1 holds #[bench]".to_owned())]);
    assert_eq!(
        lines(&judged(&[path], &marked)),
        [
            "refuses bench-line:src/bench/benchmarks/benches/callgrind.out.rs line 1 holds #[bench]\n",
            "refuses bench-path:src/bench/benchmarks/benches/callgrind.out.rs has a component named bench\n",
            "refuses bench-path:src/bench/benchmarks/benches/callgrind.out.rs has a component named benchmarks\n",
            "refuses benches-path:src/bench/benchmarks/benches/callgrind.out.rs lies under a benches directory\n",
            "refuses profile-output:src/bench/benchmarks/benches/callgrind.out.rs is named as Callgrind output\n",
        ]
    );
}

fn credited(line: &str) -> bool {
    let records = record("abc", b"a.rs", "1", line.as_bytes());
    let marked = marked_lines(&records, "abc").expect("the record is of Git's form");
    marked[&b"a.rs".to_vec()].credited
}

#[test]
fn credit_falls_to_a_line_ascii_through_its_keyword_behind_ascii_white_space() {
    for prefix in ["", " ", "\t", "\u{b}", "\u{c}", "\r", " \t"] {
        assert!(credited(&format!("{prefix}{HASH}[bench]")), "{prefix:?}");
        assert!(
            credited(&format!("{prefix}{HASH}![feature(test)]")),
            "{prefix:?}"
        );
    }
    assert!(credited(&format!("{HASH}[bench] \u{a0}")));
    for line in [
        format!(" \u{1f}{HASH}[bench]"),
        format!("\u{3000}{HASH}[bench]"),
        format!("{HASH}[\u{2002}bench]"),
        format!("{HASH}\u{a0}[bench]"),
        format!("{HASH}!\u{3000}[feature(test)]"),
    ] {
        assert!(!credited(&line), "{line:?}");
    }
}

/// `marked_lines` validates a later crediting line's number and preserves the first matching line's
/// detail; it skips number validation for later lines that earn no credit.
#[test]
fn a_later_crediting_line_has_its_number_checked_and_a_later_plain_one_is_skipped() {
    let first = record(
        "abc",
        b"a.rs",
        "2",
        format!("\u{1f}{HASH}[bench]").as_bytes(),
    );
    let mut records = first.clone();
    records.extend(record(
        "abc",
        b"a.rs",
        "3x",
        format!(" {HASH}[bench]").as_bytes(),
    ));
    assert_eq!(marked_lines(&records, "abc").err(), Some(first.len()));
    let mut records = first.clone();
    records.extend(record(
        "abc",
        b"a.rs",
        "3x",
        format!("\u{3000}{HASH}[bench]").as_bytes(),
    ));
    let marked = marked_lines(&records, "abc").expect("the plain line is skipped");
    let mark = &marked[&b"a.rs".to_vec()];
    assert_eq!(
        (mark.detail.as_str(), mark.credited),
        ("line 2 holds #[bench]", false)
    );
    let mut records = first;
    records.extend(record(
        "abc",
        b"a.rs",
        "3",
        format!(" {HASH}[bench]").as_bytes(),
    ));
    let marked = marked_lines(&records, "abc").expect("the records are of Git's form");
    let mark = &marked[&b"a.rs".to_vec()];
    assert_eq!(
        (mark.detail.as_str(), mark.credited),
        ("line 2 holds #[bench]", true)
    );
}

/// A covered path counts as a file where any of its records is regular; a path listed as a link
/// alone triggers both a `bench-path` finding and a `stale-admission` finding for its path
/// admission.
#[test]
fn a_path_listed_as_a_link_and_as_a_file_is_covered_as_a_file() {
    let record = |regular| Entry {
        path: b"bench/a.txt".to_vec(),
        regular,
        id: None,
        size: None,
    };
    let admitted = [Admission::Path(Text::from("bench/a.txt"))];
    for both in [[false, true], [true, false]] {
        let entries = both.map(record);
        assert!(
            findings(&entries, &HashMap::new(), &admitted, &[], false).is_empty(),
            "{both:?}"
        );
    }
    assert_eq!(
        lines(&findings(
            &[record(false)],
            &HashMap::new(),
            &admitted,
            &[],
            false
        )),
        [
            "refuses bench-path:bench/a.txt has a component named bench\n",
            "refuses stale-admission:bench/a.txt admits no path the scan refuses\n",
        ]
    );
}
