//! Expected spans are byte ranges into the unmodified source, including indentation.

use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;

use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::rust_text;

use super::declarations::inline_spans;
use super::items::{direct_items, fn_spans, header_end, headers};
use super::recorded_tests::{array, checkout, field, number, object, plant, recorded, string};
use super::{control_text, module_scopes};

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
        for row in array(field(sample, "rows")) {
            let [name, _, _, items] = array(row) else {
                panic!("bad sample row")
            };
            let expected: Vec<_> = array(items).iter().map(string).collect();
            for _ in 0..2 {
                assert_eq!(direct_items(s, string(name)), expected, "{row:?}");
            }
        }
    }
}

#[test]
fn indexed_fn_headers_and_brace_spans_match_the_regex_and_depth_count() {
    let d = doc();
    for sample in array(field(&d, "samples")) {
        let s = string(field(sample, "source"));
        let code = rust_text::code(s);
        let rows = array(field(sample, "rows"));
        assert_eq!(rows.len(), 6);
        for row in rows {
            let [name, h, f, _] = array(row) else {
                panic!("bad sample row")
            };
            assert_eq!(headers(s, &code, string(name)), spans(h), "{row:?}");
            assert_eq!(fn_spans(s, &code, string(name)), spans(f), "{row:?}");
        }
    }
}

fn declares(top: &Path, id: &str, package: &str) -> bool {
    let name = id.rsplit("::").next().unwrap();
    module_scopes(top, id, package.as_ref())
        .unwrap()
        .iter()
        .any(|s| {
            direct_items(&s.text, name).iter().any(|item| {
                headers(item, item, name)
                    .first()
                    .is_some_and(|h| h.start == 0)
                    && item
                        .split('\n')
                        .map(|l| l.trim_start_matches([' ', '\t']))
                        .take_while(|l| l.starts_with("#[") && l.ends_with(']'))
                        .any(|l| l == "#[test]")
            })
        })
}

fn check_tree(tree: &Value, shared: &[Value]) {
    let top = Scratch::new("test-item-text");
    let fixture = object(tree).get("shared").map_or(tree, |key| {
        shared.iter().find(|t| field(t, "tree") == key).unwrap()
    });
    plant(&top.0, fixture);
    if let Some(cases) = object(tree).get("first_scopes") {
        for row in array(cases) {
            let [id, package, first, left] = array(row) else {
                panic!("bad first scope row")
            };
            let id = string(id);
            let scopes = module_scopes(&top.0, id, string(package).as_ref()).unwrap();
            let (body, suffix) = match scopes.first() {
                Some(s) => (s.text.as_str(), Vec::new()),
                None => ("", id.split("::").take(id.matches("::").count()).collect()),
            };
            assert_eq!(body, string(first), "{row:?}");
            assert_eq!(
                suffix,
                array(left).iter().map(string).collect::<Vec<_>>(),
                "{row:?}"
            );
        }
    }
    for row in array(field(tree, "rows")) {
        let [id, package, same, rest @ ..] = array(row) else {
            panic!("bad control row")
        };
        let (id, package) = (string(id), string(package));
        let diff = object(tree)
            .get("differences")
            .and_then(|ds| object(ds).get(&format!("{id}|{package}")));
        let expected = match diff.map(array) {
            Some([reason, alt]) if string(reason) == "native link limit" => {
                match top.0.join("crates/tree/src/part0").canonicalize() {
                    Ok(_) => same,
                    Err(e) => {
                        assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
                        alt
                    }
                }
            }
            Some([reason, alt])
                if matches!(
                    string(reason),
                    "root read" | "single name" | "Unicode table" | "literal selector"
                ) =>
            {
                alt
            }
            None => same,
            _ => panic!("unknown difference: {diff:?}"),
        };
        let actual = control_text(&top.0, id, package.as_ref());
        if let Value::String(s) = expected {
            assert_eq!(actual.unwrap(), s.to_str().unwrap(), "{row:?}");
        } else {
            let fault = actual.unwrap_err();
            assert_eq!(fault.path(), top.0.join(string(field(expected, "path"))));
            let kind = match string(field(expected, "error")) {
                "InvalidData" => ErrorKind::InvalidData,
                "InvalidInput" => ErrorKind::InvalidInput,
                k => panic!("{k}"),
            };
            assert_eq!(fault.error().kind(), kind);
        }
        if object(tree).get("shared").is_some() || string(field(tree, "tree")) == "raw-headers" {
            assert_eq!(
                rest,
                [Value::Bool(declares(&top.0, id, package))],
                "{row:?}"
            );
        } else {
            assert!(rest.is_empty());
        }
    }
}

#[test]
fn a_test_id_selects_the_recorded_item_or_walk_fault() {
    let d = doc();
    let shared = recorded();
    let trees = array(field(&d, "trees"));
    assert_eq!(trees.len(), 7);
    for tree in trees {
        check_tree(tree, array(field(&shared, "trees")));
    }
}

#[test]
fn a_mod_rs_module_and_plain_mod_declarations_lead_to_their_files() {
    for id in [
        "failover::zone_loop::tests::actuate::two_loops_racing_at_the_census_designate_one_host",
        "failover::report::status::tests::status_fields_and_fixtures",
        "failover::zone_loop::tests::tick::each_tick_builds_its_part_from_its_own_survey_rows",
    ] {
        let (parent, name) = id.rsplit_once("::").unwrap();
        let scopes = module_scopes(checkout(), id, "kestrike".as_ref()).unwrap();
        assert!(scopes[0].text.contains(&format!("fn {name}()")));
        assert!(declares(checkout(), id, "kestrike"), "{id}");
        assert!(!declares(
            checkout(),
            &format!("{parent}::no_such_case"),
            "kestrike"
        ));
    }
    assert!(!declares(
        checkout(),
        "tree::failover::report::status::tests::status_fields_and_fixtures",
        "kestrike"
    ));
}

#[test]
fn violation_text_binds_to_the_named_control_not_its_module() {
    let read = |id| control_text(checkout(), id, "*".as_ref()).unwrap();
    let id = "storage::lookup_model::negative_control_releasing_the_anchor_at_removal_fails";
    let scopes = module_scopes(checkout(), id, "*".as_ref()).unwrap();
    assert!(scopes[0].text.contains("witness violated"));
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

#[test]
fn recorded_item_rows_bind_the_definitions_they_exercise() {
    let d = doc();
    let header = field(&d, "item_recording");
    use super::recorded_tests::{Pinned, pinned_text};
    let verifier = "scripts/verify-receipts.py";
    assert_eq!(string(field(header, "script")), verifier);
    let texts = field(header, "texts");
    assert_eq!(field(header, "commit"), field(texts, "commit"));
    for (path, counts, line_count) in [("scripts/judge-rc11.py", [1, 2, 0], 1)] {
        let source = fs::read_to_string(checkout().join(path)).unwrap();
        let pins = field(texts, path);
        let kinds = [
            ("functions", Pinned::Function),
            ("assignments", Pinned::Assignment),
            ("classes", Pinned::Class),
        ];
        for ((member, kind), count) in kinds.into_iter().zip(counts) {
            let digests = object(field(pins, member));
            assert_eq!(digests.len(), count);
            for (name, digest) in digests.iter() {
                let body = pinned_text(&source, kind, name.to_str().unwrap());
                assert_eq!(
                    crate::python::hexdigest(body.as_bytes()),
                    string(digest),
                    "{path}: {name}"
                );
            }
        }
        let lines = object(field(pins, "lines"));
        assert_eq!(lines.len(), line_count);
        for (line, digest) in lines.iter() {
            let expected = format!("{line}\n");
            let mut found = source.split_inclusive('\n').filter(|s| *s == expected);
            let bytes = found
                .next()
                .unwrap_or_else(|| panic!("missing {line} in {path}"));
            assert!(found.next().is_none(), "duplicate {line} in {path}");
            assert_eq!(
                crate::python::hexdigest(bytes.as_bytes()),
                string(digest),
                "{path}: {line}"
            );
        }
    }
}

/// `at_every_line` runs the header pattern at every line start of `code` behind the last header's
/// end, with no skip of a line start.
pub(super) fn at_every_line(source: &str, code: &str, name: &str) -> Vec<Range<usize>> {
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
