use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::{
    ANCHORS_ONLY, CITED, CITES, FRAGMENT_ANGLED, FRAGMENT_BARE, FRAGMENT_LEAD, LIFTED, Source,
    UNDERLINE, UNFORMED, WORD, WORDED, cited_anchors, cited_sections, fragments, rested_digest,
    section_spans, sectioned, unresolved,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::python;
use crate::readiness::documents_support::{self, admitted, text, text_of};

const VALUES: &str = include_str!("sections_recorded.json");
const ABSENT: &str = "the README does not hold";

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| admitted(VALUES).unwrap_or_else(|why| panic!("{why}")));

fn number(number: usize) -> Value {
    Value::Integer(number.into())
}

fn texts<'t>(items: impl IntoIterator<Item = &'t str>) -> Value {
    Value::Array(items.into_iter().map(text).collect())
}

fn bytes_text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or_else(|why| panic!("a section is UTF-8: {why}"))
}

/// A fault reads as null, the value a row records where the interpreter raises.
fn faulted(found: Result<Value, Refusal>) -> Value {
    found.unwrap_or_else(|refusal| {
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
        Value::Null
    })
}

fn sections_value((sections, missing): (Vec<Vec<u8>>, Vec<String>)) -> Value {
    Value::Array(vec![
        texts(sections.iter().map(|section| bytes_text(section))),
        texts(missing.iter().map(String::as_str)),
    ])
}

fn spans_value(readme: &str) -> Vec<Value> {
    let (spans, parts, ends) = section_spans(readme);
    let spans = spans
        .into_iter()
        .map(|(anchor, span)| {
            Value::Array(vec![text(&anchor), number(span.start), number(span.end)])
        })
        .collect();
    vec![Value::Array(spans), texts(parts), texts(ends)]
}

fn anchors(value: Option<&Value>) -> BTreeSet<String> {
    let Some(Value::Array(anchors)) = value else {
        panic!("a list of anchors, not {value:?}");
    };
    anchors
        .iter()
        .map(|anchor| {
            text_of(Some(anchor))
                .unwrap_or_else(|| panic!("an anchor, not {anchor:?}"))
                .to_owned()
        })
        .collect()
}

fn sources(value: &Value) -> Vec<Source> {
    let owned = |value: &Value| match value {
        Value::String(part) => part.clone(),
        other => panic!("a part of a source is text, not {other:?}"),
    };
    let Value::Array(sources) = value else {
        panic!("a list of sources, not {value:?}");
    };
    sources
        .iter()
        .map(|source| match source {
            Value::Array(source) if source.len() == 3 => {
                let Value::Array(pairs) = &source[1] else {
                    panic!("a source's pairs are a list: {source:?}");
                };
                let pairs = pairs
                    .iter()
                    .map(|pair| match pair {
                        Value::Array(pair) if pair.len() == 2 => (owned(&pair[0]), owned(&pair[1])),
                        other => panic!("a pair of an anchor and a symbol, not {other:?}"),
                    })
                    .collect();
                (owned(&source[0]), pairs, owned(&source[2]))
            }
            other => panic!("a source of a path, pairs and a digest, not {other:?}"),
        })
        .collect()
}

fn arguments(input: &str) -> Vec<Value> {
    match json::parse_unique(input) {
        Ok(Value::Array(arguments)) => arguments,
        other => panic!("the arguments {input:?} are a JSON list, not {other:?}"),
    }
}

fn readme_of(value: &Value) -> Option<&str> {
    match value {
        Value::Null => None,
        other => Some(text_of(Some(other)).unwrap_or_else(|| panic!("a README, not {other:?}"))),
    }
}

fn digest(data: &Value, sections: &Value, named: &Value) -> Value {
    let data = text_of(Some(data)).unwrap_or_else(|| panic!("runbook bytes, not {data:?}"));
    let Value::Array(sections) = sections else {
        panic!("a list of sections, not {sections:?}");
    };
    let sections: Vec<Vec<u8>> = sections
        .iter()
        .map(|section| {
            text_of(Some(section))
                .unwrap_or_else(|| panic!("a section is text, not {section:?}"))
                .as_bytes()
                .to_vec()
        })
        .collect();
    faulted(rested_digest(data.as_bytes(), &sections, &sources(named)).map(|found| text(&found)))
}

fn used(used: &str, input: &str) -> Value {
    match used {
        "cited_anchors" => {
            faulted(cited_anchors(input).map(|cited| texts(cited.iter().map(String::as_str))))
        }
        "sectioned" => Value::Bool(sectioned(input)),
        "section_spans" => Value::Array(spans_value(input)),
        "cited_sections" => {
            let arguments = arguments(input);
            sections_value(cited_sections(
                &anchors(arguments.first()),
                readme_of(&arguments[1]),
            ))
        }
        "rested_digest" => {
            let arguments = arguments(input);
            digest(&arguments[0], &arguments[1], &arguments[2])
        }
        "unresolved" => text(unresolved(Some(input), ABSENT)),
        "cites" => Value::Array(
            CITES
                .captures_iter(input)
                .map(|found| {
                    Value::Array(
                        (1..found.len())
                            .map(|group| {
                                found
                                    .get(group)
                                    .map_or(Value::Null, |part| text(part.as_str()))
                            })
                            .collect(),
                    )
                })
                .collect(),
        ),
        "fragments" => texts(fragments(input)),
        other => Value::Bool(used_bool(other, input)),
    }
}

fn rows_of(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(rows)) => rows,
        other => panic!("the values file holds a list {name}, not {other:?}"),
    }
}

fn member<'r>(row: &'r Object, key: &str) -> &'r Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {row:?} holds {key}"))
}

fn runbook_holds(row: &Object) {
    let runbook = text_of(row.get("runbook")).unwrap_or_else(|| panic!("{row:?} holds a runbook"));
    let readme = readme_of(member(row, "readme"));
    let cited = cited_anchors(runbook).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        &texts(cited.iter().map(String::as_str)),
        member(row, "cited_anchors"),
        "{row:?}"
    );
    let (sections, missing) = cited_sections(&cited, readme);
    let found = sections_value((sections.clone(), missing));
    assert_eq!(
        &found,
        &Value::Array(vec![
            member(row, "sections").clone(),
            member(row, "missing").clone()
        ]),
        "{row:?}"
    );
    let formed = readme.map_or(Value::Null, |readme| Value::Bool(sectioned(readme)));
    assert_eq!(&formed, member(row, "sectioned"), "{row:?}");
    let rested =
        rested_digest(runbook.as_bytes(), &sections, &[]).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(Some(rested.as_str()), text_of(row.get("rested")), "{row:?}");
    assert_eq!(
        Some(unresolved(readme, ABSENT)),
        text_of(row.get("unresolved")),
        "{row:?}"
    );
}

/// Each row the carried case `case` recorded gives the script's values, and the count of rows is `count`.
fn carried_holds(case: &str, count: usize) {
    let mut held = BTreeSet::new();
    for row in rows_of("carried") {
        let Value::Object(row) = row else {
            panic!("a carried row is an object, not {row:?}");
        };
        if text_of(row.get("case")) != Some(case) {
            continue;
        }
        let keys: &[&str] = match text_of(row.get("kind")) {
            Some("runbook") => &[
                "runbook",
                "readme",
                "cited_anchors",
                "sections",
                "missing",
                "sectioned",
                "rested",
                "unresolved",
            ],
            Some("sections") => &["cited", "readme", "sections", "missing"],
            Some("readme") => &["readme", "sectioned", "spans"],
            Some("digest") => &["data", "sections", "rested"],
            _ => &[],
        };
        let held_keys: BTreeSet<&str> = row.iter().filter_map(|(key, _)| key.to_str()).collect();
        let expected: BTreeSet<&str> = ["case", "kind"].iter().chain(keys).copied().collect();
        assert_eq!(held_keys, expected, "the keys of {row:?}");
        match text_of(row.get("kind")) {
            Some("runbook") => runbook_holds(row),
            Some("sections") => {
                let found =
                    cited_sections(&anchors(row.get("cited")), readme_of(member(row, "readme")));
                let expected = vec![
                    member(row, "sections").clone(),
                    member(row, "missing").clone(),
                ];
                assert_eq!(sections_value(found), Value::Array(expected), "{row:?}");
            }
            Some("readme") => {
                let readme =
                    text_of(row.get("readme")).unwrap_or_else(|| panic!("{row:?} holds a README"));
                assert_eq!(
                    &Value::Bool(sectioned(readme)),
                    member(row, "sectioned"),
                    "{row:?}"
                );
                assert_eq!(&spans_value(readme)[0], member(row, "spans"), "{row:?}");
            }
            Some("digest") => {
                let found = digest(
                    member(row, "data"),
                    member(row, "sections"),
                    &Value::Array(Vec::new()),
                );
                assert_eq!(&found, member(row, "rested"), "{row:?}");
            }
            other => panic!("a carried row of no kind {other:?}"),
        }
        assert!(
            held.insert(format!("{row:?}")),
            "a carried row stands twice: {row:?}"
        );
    }
    assert_eq!(held.len(), count, "{case}");
}

#[test]
fn an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale() {
    carried_holds(
        "an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale",
        5,
    );
}

#[test]
fn a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form() {
    carried_holds(
        "a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form",
        318,
    );
}

#[test]
fn bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale() {
    carried_holds(
        "bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale",
        7,
    );
}

#[test]
fn an_explicit_anchor_behind_a_marker_labels_the_heading_below_it() {
    carried_holds(
        "an_explicit_anchor_behind_a_marker_labels_the_heading_below_it",
        13,
    );
}

#[test]
fn a_readme_link_in_any_spelling_cites_what_its_destination_names() {
    carried_holds(
        "a_readme_link_in_any_spelling_cites_what_its_destination_names",
        84,
    );
}

#[test]
fn an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading() {
    carried_holds(
        "an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading",
        19,
    );
}

#[test]
fn each_form_compiles() {
    for form in [
        &CITES,
        &CITED,
        &WORD,
        &FRAGMENT_LEAD,
        &FRAGMENT_ANGLED,
        &FRAGMENT_BARE,
        &LIFTED,
        &UNDERLINE,
        &WORDED,
        &ANCHORS_ONLY,
    ] {
        LazyLock::force(form);
    }
}

#[test]
fn the_values_are_recorded_by_the_release_and_the_command_at_the_documents_commit() {
    let Some(Value::Object(head)) = RECORDED.get("recorded") else {
        panic!("the values file opens with an object recorded");
    };
    assert_eq!(
        text_of(head.get("commit")),
        Some(documents_support::head("commit"))
    );
    assert_eq!(
        text_of(head.get("script")),
        Some(documents_support::head("script"))
    );
    assert_eq!(text_of(head.get("python")), Some("3.9.25"));
    assert_eq!(
        text_of(head.get("command")),
        Some(
            "python3 -I -B - < record.py, the recording program the pull request that adds this file \
             gives, run in the checkout's top level at the commit"
        )
    );
}

#[test]
fn a_values_file_that_names_another_recording_is_refused() {
    assert!(admitted(VALUES).is_ok());
    let digest = python::hexdigest(include_bytes!("documents_recorded.json"));
    let named = format!("\"{}\"", documents_support::DOCUMENTS_FILE);
    for (key, recorded, other) in [
        ("documents", named.as_str(), "\"other.json\""),
        ("documents_sha256", digest.as_str(), "0000"),
        (
            "commit",
            documents_support::head("commit"),
            "0000000000000000000000000000000000000000",
        ),
        ("script", documents_support::head("script"), "0000"),
    ] {
        assert!(VALUES.contains(recorded), "{key}");
        let changed = VALUES.replacen(recorded, other, 1);
        let why = admitted(&changed).err().unwrap_or_default();
        assert!(why.contains(&format!("another {key}")), "{key}: {why}");
    }
}

#[test]
fn each_runbook_gives_the_recorded_citations_sections_and_digest() {
    let readme = documents_support::document(crate::readiness::README);
    let mut unheld: BTreeSet<&str> = documents_support::documents()
        .map(|(path, _)| path)
        .filter(|path| *path != crate::readiness::README)
        .collect();
    assert_eq!(unheld.len(), 28);
    for row in rows_of("documents") {
        let Value::Object(row) = row else {
            panic!("a document row is an object, not {row:?}");
        };
        let path = text_of(row.get("path")).unwrap_or_else(|| panic!("{row:?} holds a path"));
        assert!(
            unheld.remove(path),
            "{path} is no runbook or has a row already"
        );
        let runbook = documents_support::document(path);
        let cited = cited_anchors(runbook).unwrap_or_else(|why| panic!("{path}: {why}"));
        assert_eq!(
            &texts(cited.iter().map(String::as_str)),
            member(row, "cited_anchors"),
            "{path}"
        );
        let (sections, missing) = cited_sections(&cited, Some(readme));
        let digests: Vec<String> = sections
            .iter()
            .map(|section| python::hexdigest(section))
            .collect();
        assert_eq!(
            &texts(digests.iter().map(String::as_str)),
            member(row, "sections"),
            "{path}"
        );
        assert_eq!(
            &texts(missing.iter().map(String::as_str)),
            member(row, "missing"),
            "{path}"
        );
        let rested =
            rested_digest(runbook.as_bytes(), &sections, &[]).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(Some(rested.as_str()), text_of(row.get("rested")), "{path}");
    }
    assert!(unheld.is_empty(), "runbooks with no row: {unheld:?}");
}

#[test]
fn the_readme_keeps_its_form_and_gives_the_recorded_spans() {
    let Some(Value::Object(recorded)) = RECORDED.get("readme") else {
        panic!("the values file holds an object readme");
    };
    let readme = documents_support::document(crate::readiness::README);
    assert_eq!(
        text_of(recorded.get("path")),
        Some(crate::readiness::README)
    );
    assert_eq!(recorded.get("sectioned"), Some(&Value::Bool(true)));
    assert!(sectioned(readme));
    assert_eq!(&spans_value(readme)[0], member(recorded, "spans"));
}

#[test]
fn each_row_gives_the_script_s_recorded_result() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(rows.len(), 319);
    let mut names = BTreeSet::new();
    for row in &rows {
        assert!(names.insert(row.name), "the row {} stands twice", row.name);
        assert_eq!(
            &used(row.used, row.input),
            row.result,
            "{}: {:?}",
            row.name,
            row.input
        );
    }
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 144);
}

#[test]
fn every_carried_row_belongs_to_one_of_the_six_cases() {
    assert_eq!(rows_of("carried").len(), 5 + 318 + 7 + 13 + 84 + 19);
}

/// Every text of up to `length` tokens of `alphabet`, shortest first and in the order of the tokens.
fn texts_of(alphabet: &[&str], length: usize) -> Vec<String> {
    let mut found = Vec::new();
    for count in 0..=length {
        let mut at = vec![0; count];
        loop {
            found.push(at.iter().map(|&token| alphabet[token]).collect());
            let Some(last) = at.iter().rposition(|&token| token + 1 < alphabet.len()) else {
                break;
            };
            at[last] += 1;
            at[last + 1..].fill(0);
        }
    }
    found
}

fn encoded(items: Vec<Vec<Option<&str>>>) -> String {
    let items: Vec<String> = items
        .into_iter()
        .map(|parts| {
            parts
                .into_iter()
                .map(|part| part.map_or("-".to_owned(), |part| format!("+{}:{part}", part.len())))
                .collect()
        })
        .collect();
    format!("{}\n", items.join(";"))
}

fn listed(used: &str, input: &str) -> String {
    match used {
        "fragments" => encoded(
            fragments(input)
                .into_iter()
                .map(|found| vec![Some(found)])
                .collect(),
        ),
        "cites" => encoded(
            CITES
                .captures_iter(input)
                .map(|found| {
                    (1..found.len())
                        .map(|group| found.get(group).map(|part| part.as_str()))
                        .collect()
                })
                .collect(),
        ),
        other => panic!("a corpus of lists has no use {other}"),
    }
}

#[test]
fn each_form_gives_the_script_s_result_on_every_text_of_its_corpus() {
    let Some(Value::Array(corpus)) = RECORDED.get("corpus") else {
        panic!("the values file holds a list corpus");
    };
    assert_eq!(corpus.len(), 8);
    let mut uses: BTreeSet<&str> = [
        "worded",
        "lifted",
        "underline",
        "anchors_only",
        "cited",
        "word",
        "fragments",
        "cites",
    ]
    .into();
    for entry in corpus {
        let Value::Object(entry) = entry else {
            panic!("a corpus is an object, not {entry:?}");
        };
        let used = text_of(entry.get("use")).unwrap_or_else(|| panic!("{entry:?} holds a use"));
        assert!(
            uses.remove(used),
            "the corpus of {used} is no form's or stands twice"
        );
        let Some(Value::Array(alphabet)) = entry.get("alphabet") else {
            panic!("{entry:?} holds an alphabet");
        };
        let alphabet: Vec<&str> = alphabet
            .iter()
            .map(|token| text_of(Some(token)).unwrap_or_else(|| panic!("a token, not {token:?}")))
            .collect();
        let Some(Value::Integer(length)) = entry.get("length") else {
            panic!("{entry:?} holds a length");
        };
        let length: usize = length
            .to_string()
            .parse()
            .unwrap_or_else(|why| panic!("{why}"));
        let count = (0..=length).try_fold(0usize, |sum, count| {
            sum.checked_add(alphabet.len().checked_pow(u32::try_from(count).ok()?)?)
        });
        assert!(
            count.is_some_and(|count| count <= 1 << 20),
            "{used}: {} tokens to {length}",
            alphabet.len()
        );
        let texts = texts_of(&alphabet, length);
        if let Some(bits) = text_of(entry.get("bits")) {
            let found: Vec<bool> = texts.iter().map(|input| used_bool(used, input)).collect();
            let hexed: String = found
                .chunks(4)
                .map(|bits| {
                    let nibble = bits.iter().enumerate().fold(0u32, |nibble, (at, &bit)| {
                        nibble | u32::from(bit) << (3 - at)
                    });
                    char::from_digit(nibble, 16).unwrap_or('?')
                })
                .collect();
            assert_eq!(hexed, bits, "{used}");
        } else {
            assert_eq!(entry.get("chunk"), Some(&number(4096)), "{used}");
            let Some(Value::Array(chunks)) = entry.get("chunks") else {
                panic!("{entry:?} holds chunks");
            };
            let found: Vec<String> = texts
                .chunks(4096)
                .map(|inputs| {
                    python::hexdigest(
                        inputs
                            .iter()
                            .map(|input| listed(used, input))
                            .collect::<String>()
                            .as_bytes(),
                    )
                })
                .collect();
            let expected: Vec<&str> = chunks
                .iter()
                .map(|chunk| {
                    text_of(Some(chunk)).unwrap_or_else(|| panic!("a digest, not {chunk:?}"))
                })
                .collect();
            assert_eq!(found, expected, "{used}");
        }
    }
    assert!(uses.is_empty(), "forms with no corpus: {uses:?}");
}

fn used_bool(used: &str, input: &str) -> bool {
    match used {
        "worded" => WORDED.is_match(input),
        "lifted" => LIFTED.is_match(input),
        "underline" => UNDERLINE.is_match(input),
        "anchors_only" => ANCHORS_ONLY.is_match(input),
        "cited" => CITED.is_match(input),
        "word" => WORD.is_match(input),
        other => panic!("a corpus of truth values has no use {other}"),
    }
}

#[test]
fn cited_anchors_reads_long_texts_of_overlapping_names_in_one_pass() {
    let overlapping = "README.md#\\<README.md# ".repeat(40_000);
    assert_eq!(fragments(&overlapping).len(), 40_000);
    let leads = format!("](<{}", "b".repeat(299)).repeat(3_000);
    assert!(cited_anchors(&leads).is_ok_and(|cited| cited.is_empty()));
    let linked = format!("{leads}](README.md#a)");
    assert!(cited_anchors(&linked).is_ok_and(|cited| cited == BTreeSet::from(["a".to_owned()])));
    let angled = "README.md#a<".repeat(80_000);
    assert_eq!(fragments(&angled).len(), 1);
    let runs = format!("<{} README.md#a ", "x".repeat(300)).repeat(3_000);
    assert_eq!(fragments(&runs).len(), 3_000);
}

#[test]
fn unresolved_gives_the_caller_s_words_unless_the_readme_is_out_of_form() {
    let absent = "the README no longer holds";
    assert_eq!(unresolved(None, absent), absent);
    assert_eq!(unresolved(Some("# A\nx = y\n"), absent), absent);
    assert_eq!(unresolved(Some("# A\nx < y\n"), absent), UNFORMED);
}

#[test]
fn rested_digest_hashes_bytes_that_are_no_utf_8() {
    let digest = |sections: &[Vec<u8>], sources: &[Source]| {
        rested_digest(b"\xff", sections, sources).unwrap_or_else(|why| panic!("{why}"))
    };
    assert_eq!(
        digest(&[], &[]),
        "a8100ae6aa1940d0b663bb31cd466142ebbdbd5187131b92d93818987832eb89"
    );
    assert_eq!(
        digest(&[b"\x80".to_vec()], &[]),
        "6366b90d7dd170665945f24a0191b58ef1fbf1856ccbda340595333865fb713a"
    );
    let source: Source = ("p".into(), vec![("x".into(), "f".into())], "00".into());
    assert_eq!(
        digest(&[b"\x80".to_vec()], &[source]),
        "039494e67232a74b4fb030859f3c3690a7259acc64867cc24fe94e8cda2dace4"
    );
}
