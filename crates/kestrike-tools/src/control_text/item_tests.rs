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
use super::{Reader, control_text, declares_test, module_scopes};
use crate::ownership::PathError;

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

fn declares(reader: &mut Reader<'_>, top: &Path, id: &str, package: &str) -> bool {
    let free = declares_test(top, id, package.as_ref()).unwrap();
    for _ in 0..2 {
        let cached = reader.declares_test(id, package.as_ref()).unwrap();
        assert_eq!(cached, free, "{id} in {package}");
    }
    free
}

fn check_tree(tree: &Value, shared: &[Value]) {
    let top = Scratch::new("test-item-text");
    let mut reader = Reader::new(&top.0);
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
                [Value::Bool(declares(&mut reader, &top.0, id, package))],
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

/// One reader of a recorded tree gives, for each recorded id in the rows' order, the answer of
/// the free function: the item's text, the empty text of an id with no unique definition, or
/// the fault's path and kind. The empty id alone is exempt: the reader gives it no text. The
/// trees hold several packages and roots, so an item's scope is
/// often not the first the id reaches.
#[test]
fn a_reader_gives_the_free_function_s_answer_for_each_recorded_id() {
    let d = doc();
    let shared = recorded();
    let (mut texts, mut empty) = (0, 0);
    for tree in array(field(&d, "trees")) {
        let top = Scratch::new("reader-item-text");
        let fixture = object(tree).get("shared").map_or(tree, |key| {
            let trees = array(field(&shared, "trees")).iter();
            trees.into_iter().find(|t| field(t, "tree") == key).unwrap()
        });
        plant(&top.0, fixture);
        let mut reader = Reader::new(&top.0);
        for row in array(field(tree, "rows")) {
            let [id, package, ..] = array(row) else {
                panic!("bad control row")
            };
            let (id, package) = (string(id), string(package).as_ref());
            let answer = |read: Result<String, PathError>| {
                read.map_err(|fault| (fault.path().to_owned(), fault.error().kind()))
            };
            let free = answer(control_text(&top.0, id, package));
            let read = answer(reader.control_text(id, package));
            // The empty id names no function in the reader, and the free lookup alone keeps
            // the matcher's answer for it. Both refuse an id that ends at a separator, so
            // such an id is compared as every other is.
            if id.is_empty() {
                assert_eq!(read, Ok(String::new()), "{row:?}");
            } else {
                assert_eq!(read, free, "{row:?}");
            }
            match free.as_deref() {
                Ok("") => empty += 1,
                Ok(_) => texts += 1,
                Err(_) => {}
            }
        }
    }
    assert!(texts >= 50 && empty >= 50, "{texts} texts, {empty} empty");
}

#[test]
fn a_mod_rs_module_and_plain_mod_declarations_lead_to_their_files() {
    let mut reader = Reader::new(checkout());
    let mut declares = |id: &str| declares(&mut reader, checkout(), id, "kestrike");
    for id in [
        "failover::zone_loop::tests::actuate::two_loops_racing_at_the_census_designate_one_host",
        "failover::report::status::tests::status_fields_and_fixtures",
        "failover::zone_loop::tests::tick::each_tick_builds_its_part_from_its_own_survey_rows",
    ] {
        let (parent, name) = id.rsplit_once("::").unwrap();
        let scopes = module_scopes(checkout(), id, "kestrike".as_ref()).unwrap();
        assert!(scopes[0].text.contains(&format!("fn {name}()")));
        assert!(declares(id), "{id}");
        assert!(!declares(&format!("{parent}::no_such_case")));
    }
    assert!(!declares(
        "tree::failover::report::status::tests::status_fields_and_fixtures"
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

#[test]
fn an_attribute_of_a_placed_read_ends_its_line_at_a_carriage_return_and_a_line_feed() {
    use super::declarations::nested;
    use super::items::{placed_functions, placed_items};
    use super::walk::constant_gate;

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

#[test]
fn the_end_of_an_attribute_run_is_the_line_behind_the_last_span_of_attributes() {
    use super::items::{attributes, run_end};

    let d = doc();
    let mut texts: Vec<String> = array(field(&d, "samples"))
        .iter()
        .map(|sample| string(field(sample, "source")).to_owned())
        .collect();
    texts.extend(
        [
            "#[test]\n#[should_panic(\n    expected = \"a] b\"\n)]\nfn t() {}\n",
            "#[doc = stringify!([x]\n)]\nfn t() {}\n",
            "#[test]\n#[allow(\n    dead_code\nfn t() {}\n",
            "#[test]\n#[allow(\n    dead_code\n)] fn t() {}\n",
            "#[test]\n#[allow(\n    dead_code\n)] // note\nfn t() {}\n",
            "  #[test] \n\t#[ignore]\nfn t() {}\n",
            "#[test]",
            "#[test]\n",
            "fn t() {}\n",
            "",
        ]
        .map(str::to_owned),
    );
    let mut runs = 0;
    for text in &texts {
        let code = rust_text::code(text);
        for start in std::iter::once(0).chain(code.match_indices('\n').map(|(at, _)| at + 1)) {
            let mask = &code[start..];
            let spans = attributes(mask);
            let end = spans.last().map_or(0, |last| last.end + 1);
            assert_eq!(run_end(mask), end, "{mask:?}");
            runs += usize::from(!spans.is_empty());
        }
    }
    assert!(runs >= 11, "{runs} runs");
}
