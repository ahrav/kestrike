//! Expected spans are byte ranges into the unmodified source, including indentation.

use std::fs;
use std::ops::Range;

use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::rust_text;

use super::declarations::{inline_spans, nested};
use super::items::{attribute_run, header_end, headers, placed_functions, placed_items};
use super::recorded_tests::{array, checkout, field, number, object, plant, recorded, string};
use super::walk::constant_gate;
use super::{Reader, Start};

fn doc() -> Value {
    json::parse_unique(include_str!("item_recorded.json")).unwrap()
}
fn spans(v: &Value) -> Vec<Range<usize>> {
    array(v)
        .iter()
        .map(|r| {
            let [a, b] = array(r) else {
                panic!("bad range: {r:?}")
            };
            usize::try_from(number(a)).unwrap()..usize::try_from(number(b)).unwrap()
        })
        .collect()
}

#[test]
fn module_spans_follow_source_content_and_keep_nested_functions_out() {
    let d = doc();
    let samples = array(field(&d, "samples"));
    assert_eq!(samples.len(), 3);
    for sample in samples {
        let s = string(field(sample, "source"));
        assert_eq!(
            inline_spans(&rust_text::code(s)),
            spans(field(sample, "modules"))
        );
    }
}

#[test]
fn indexed_fn_headers_match_the_recorded_pattern() {
    let d = doc();
    for sample in array(field(&d, "samples")) {
        let s = string(field(sample, "source"));
        let code = rust_text::code(s);
        let rows = array(field(sample, "rows"));
        assert_eq!(rows.len(), 6);
        for row in rows {
            let [name, h] = array(row) else {
                panic!("bad sample row")
            };
            assert_eq!(headers(s, &code, string(name)), spans(h), "{row:?}");
        }
    }
}

/// The texts that the library's root and the binary's of `package` give for `id`, each once, and
/// whether one of the two declares it a test.
fn read(reader: &mut Reader<'_>, id: &str, package: &str) -> (Vec<String>, bool) {
    let (mut texts, mut test) = (Vec::new(), false);
    for start in [Start::Library, Start::Binary] {
        let text = reader.control_text_from(id, package.as_ref(), start);
        texts.push(text.unwrap());
        let declared = reader.declares_test_from(id, package.as_ref(), start);
        test |= declared.unwrap();
    }
    texts.retain(|text| !text.is_empty());
    texts.dedup();
    (texts, test)
}

/// Each row holds the text that the recorded program gave for an id, and in the tree of declarations
/// whether it named a test. That program searched both roots of a package, and under `*` each
/// package: the rows of `*` are of ids that `pkg` alone defines. It called a name of several
/// definitions a test and gave no text for it, where the lookup asks for one definition, so a row
/// with no text is no test here.
#[test]
fn a_test_id_selects_the_recorded_item() {
    let (d, shared) = (doc(), recorded());
    let trees = array(field(&d, "trees"));
    assert_eq!(trees.len(), 2);
    let (mut texts, mut empty) = (0, 0);
    for tree in trees {
        let fixture = object(tree).get("shared").map_or(tree, |key| {
            let mut trees = array(field(&shared, "trees")).iter();
            trees.find(|tree| field(tree, "tree") == key).unwrap()
        });
        let top = Scratch::new("test-item-text");
        plant(&top.0, fixture);
        let mut reader = Reader::new(&top.0);
        for row in array(field(tree, "rows")) {
            let [id, package, text, test @ ..] = array(row) else {
                panic!("bad control row")
            };
            let package = match string(package) {
                "*" => "pkg",
                package => package,
            };
            let (found, declared) = read(&mut reader, string(id), package);
            let expected = Some(string(text)).filter(|text| !text.is_empty());
            assert!(found.iter().map(String::as_str).eq(expected), "{row:?}");
            if let [test] = test {
                let test = test == &Value::Bool(true) && expected.is_some();
                assert_eq!(declared, test, "{row:?}");
            }
            texts += usize::from(expected.is_some());
            empty += usize::from(expected.is_none());
        }
    }
    assert_eq!((texts, empty), (20, 36));
}

#[test]
fn a_mod_rs_module_and_plain_mod_declarations_lead_to_their_files() {
    let mut reader = Reader::new(checkout());
    let mut read = |id: &str| read(&mut reader, id, "kestrike");
    for id in [
        "failover::zone_loop::tests::actuate::two_loops_racing_at_the_census_designate_one_host",
        "failover::report::status::tests::status_fields_and_fixtures",
        "failover::zone_loop::tests::tick::each_tick_builds_its_part_from_its_own_survey_rows",
    ] {
        let (parent, name) = id.rsplit_once("::").unwrap();
        let (texts, test) = read(id);
        assert!(texts[0].contains(&format!("fn {name}()")));
        assert!(test, "{id}");
        assert_eq!(read(&format!("{parent}::no_such_case")), (vec![], false));
    }
    let id = "tree::failover::report::status::tests::status_fields_and_fixtures";
    assert_eq!(read(id), (vec![], false));
}

#[test]
fn violation_text_binds_to_the_named_control_not_its_module() {
    let mut reader = Reader::new(checkout());
    let mut read = |id: &str| {
        let text = reader.control_text_from(id, "kestrike".as_ref(), Start::Library);
        text.unwrap()
    };
    let module = checkout().join("crates/kestrike/src/storage/lookup_model.rs");
    let module = fs::read_to_string(module).unwrap();
    assert!(module.contains("witness violated"));
    let id = "storage::lookup_model::negative_control_releasing_the_anchor_at_removal_fails";
    let item = read(id);
    assert!(item.contains("should_panic(expected = \"protection violated\")"));
    assert!(!item.contains("witness violated"));
    assert!(
        read(
            "oracle::history_tests::a_golden_with_zero_activations_of_its_declared_obligation_fails"
        )
        .contains("!verdict.satisfies")
    );
    assert!(read("storage::lookup_model::no_such_fn").is_empty());
    let census = fs::read_to_string(checkout().join("verification/atomics/census.json")).unwrap();
    let census = json::parse_unique(&census).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for surface in array(field(&census, "surfaces")) {
        if let Some(w) = object(surface).get("witness") {
            let id = string(field(w, "test"));
            let name = id.rsplit("::").next().unwrap();
            assert!(read(id).contains(&format!("fn {name}")), "{id}");
            ids.insert(id);
        }
    }
    assert!(ids.len() >= 17);
}

/// The recording pins four counts per script, functions, assignments, classes and lines, and each pin
/// holds a digest of 64 lowercase hexadecimal digits; the case checks them from the recording alone.
#[test]
fn the_item_recording_names_its_script_its_commit_and_its_pinned_texts() {
    let d = doc();
    let header = field(&d, "item_recording");
    let verifier = "scripts/verify-receipts.py";
    assert_eq!(string(field(header, "script")), verifier);
    let texts = field(header, "texts");
    assert_eq!(field(header, "commit"), field(texts, "commit"));
    for (path, counts) in [
        (verifier, [25, 10, 2, 8]),
        ("scripts/judge-rc11.py", [1, 2, 0, 1]),
    ] {
        let pins = field(texts, path);
        for (member, count) in ["functions", "assignments", "classes", "lines"]
            .into_iter()
            .zip(counts)
        {
            let digests = object(field(pins, member));
            assert_eq!(digests.len(), count, "{path} {member}");
            for (name, digest) in digests.iter() {
                assert!(
                    crate::measure::sha256::is_hex(string(digest)),
                    "{path}: {name:?}"
                );
            }
        }
    }
}

/// `at_every_line` runs the header pattern at every line start of `code` behind the last header's
/// end, with no skip of a line start.
fn at_every_line(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
    let word = !name.is_empty() && name.chars().all(crate::classes::is_word);
    let mut ranges = Vec::new();
    let mut ended = 0;
    for start in std::iter::once(0).chain(code.match_indices('\n').map(|(at, _)| at + 1)) {
        if start < ended {
            continue;
        }
        if let Some(offset) = header_end(&source[start..], &code[start..], name, word) {
            ended = start + offset;
            ranges.push(start..ended);
        }
    }
    ranges
}

/// A header opens, behind spaces and tabs, with an attribute line, `pub`, `async` or `fn`. `headers`
/// finds a header at each such line start, as the pattern run at every line start does, and none
/// at a line that opens with another word.
#[test]
fn a_header_opens_with_an_attribute_line_pub_async_or_fn_behind_spaces_and_tabs() {
    let source = concat!(
        "fn a() {}\n",
        " \tfn a() {}\n",
        "pub fn a() {}\n",
        "\tpub(crate) fn a() {}\n",
        "async fn a() {}\n",
        "  pub async fn a() {}\n",
        "#[test]\nfn a() {}\n",
        "  #[cfg(test)]\n  #[test]\n  pub fn a() {}\n",
        "let fn a = 1;\n",
        "xfn a() {}\n",
        "fn b() {}\n",
    );
    let code = rust_text::code(source);
    let found = headers(source, &code, "a");
    assert_eq!(found, at_every_line(source, &code, "a"));
    let starts: Vec<&str> = found
        .iter()
        .map(|header| source[header.start..].split('\n').next().unwrap())
        .collect();
    assert_eq!(
        starts,
        [
            "fn a() {}",
            " \tfn a() {}",
            "pub fn a() {}",
            "\tpub(crate) fn a() {}",
            "async fn a() {}",
            "  pub async fn a() {}",
            "#[test]",
            "  #[cfg(test)]",
        ]
    );
}

#[test]
fn an_attribute_of_a_placed_read_ends_its_line_at_a_carriage_return_and_a_line_feed() {
    let source = "#[test]\r\n#[should_panic(\r\n    expected = \"x\"\r\n)] \t\r\nfn t() {}\r\n";
    let code = rust_text::code(source);
    let gate = &mut constant_gate;
    let functions = placed_functions(source, &code, &inline_spans(&code), &nested(&code));
    let items = placed_items(source, &code, &functions, "t", gate);
    let items = items.expect("the run is one the reader owns");
    assert_eq!(items.len(), 1);
    assert!(items[0].test);
    assert_eq!(&source[items[0].span.clone()], source.trim_end());
}

/// A run holds whole lines, each an attribute that opens behind spaces and tabs and ends its line
/// with its bracket. An attribute over several lines, one with a token, a blank or a comment behind
/// its bracket, and one with no line feed behind it end the run ahead of them.
#[test]
fn an_attribute_run_holds_each_attribute_that_ends_the_line_it_opens_on() {
    for (run, rest) in [
        (
            "#[test]\n",
            "#[should_panic(\n    expected = \"a] b\"\n)]\nfn t() {}\n",
        ),
        ("#[doc = stringify!([x]\n", ")]\nfn t() {}\n"),
        ("#[test]\n", "#[allow(\n    dead_code\n)] fn t() {}\n"),
        ("", "  #[test] \n\t#[ignore]\nfn t() {}\n"),
        ("", "#[test] // note\nfn t() {}\n"),
        ("\t#[ignore]\n  #[test]\n", "fn t() {}\n"),
        ("#[test]\n", ""),
        ("", "#[test]"),
        ("", "\n#[test]\nfn t() {}\n"),
        ("", "fn t() {}\n"),
        ("", ""),
    ] {
        let code = rust_text::code(&format!("{run}{rest}"));
        assert_eq!(attribute_run(&code), run.len(), "{run:?} {rest:?}");
    }
}
