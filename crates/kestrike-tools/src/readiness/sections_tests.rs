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
use crate::text::Text;

const VALUES: &str = include_str!("sections_recorded.json");
const ABSENT: &str = "the README does not hold";
const RELEASE: &str = "3.9.25";
const COMMAND: &str = "python3 -I -B - < record.py, the recording program the pull request that adds \
                       this file gives, run in the checkout's top level at the commit";

/// `sections_admitted` returns the object from [`admitted`] if `recorded.python` equals [`RELEASE`]
/// and `recorded.command` equals [`COMMAND`]. Otherwise, it returns `Err`.
fn sections_admitted(values: &str) -> Result<Object, String> {
    let values = admitted(values)?;
    let Some(Value::Object(named)) = values.get("recorded") else {
        return Err("a values file holds an object recorded".to_owned());
    };
    for (key, expected) in [("python", RELEASE), ("command", COMMAND)] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the values file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    Ok(values)
}

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| sections_admitted(VALUES).unwrap_or_else(|why| panic!("{why}")));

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

fn cites_groups(input: &str) -> Vec<Vec<Option<&str>>> {
    CITES
        .captures_iter(input)
        .map(|found| {
            (1..found.len())
                .map(|group| found.get(group).map(|part| part.as_str()))
                .collect()
        })
        .collect()
}

fn hex_bytes(value: &Value) -> Vec<u8> {
    let hexed = text_of(Some(value)).unwrap_or_else(|| panic!("hexadecimal bytes, not {value:?}"));
    (0..hexed.len())
        .step_by(2)
        .map(|at| {
            hexed
                .get(at..at + 2)
                .filter(|pair| pair.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or_else(|| panic!("{hexed:?} is hexadecimal bytes"))
        })
        .collect()
}

fn long_cited(head: &Value, unit: &Value, count: &Value, tail: &Value) -> Value {
    fn part(value: &Value) -> &str {
        text_of(Some(value)).unwrap_or_else(|| panic!("a part of a text, not {value:?}"))
    }
    let Value::Integer(count) = count else {
        panic!("a count, not {count:?}");
    };
    let count: usize = count
        .to_string()
        .parse()
        .unwrap_or_else(|why| panic!("{why}"));
    assert!(count <= 100_000, "a long text of {count} units");
    let mut content = part(head).to_owned();
    for at in 0..count {
        content.push_str(&part(unit).replace("{}", &at.to_string()));
    }
    content.push_str(part(tail));
    faulted(cited_anchors(&content).map(|cited| {
        let listed: String = cited
            .iter()
            .map(|anchor| format!("+{}:{anchor}\n", anchor.len()))
            .collect();
        Value::Array(vec![
            number(cited.len()),
            text(&python::hexdigest(listed.as_bytes())),
        ])
    }))
}

fn used(used: &str, input: &str) -> Value {
    let arity = || panic!("the arguments {input:?} of the use {used} are of another count");
    match used {
        "cited_anchors" => {
            faulted(cited_anchors(input).map(|cited| texts(cited.iter().map(String::as_str))))
        }
        "sectioned" => Value::Bool(sectioned(input)),
        "section_spans" => Value::Array(spans_value(input)),
        "cited_sections" => match arguments(input).as_slice() {
            [cited, readme] => {
                sections_value(cited_sections(&anchors(Some(cited)), readme_of(readme)))
            }
            _ => arity(),
        },
        "rested_digest" => match arguments(input).as_slice() {
            [data, sections, named] => digest(data, sections, named),
            _ => arity(),
        },
        "rested_bytes" => match arguments(input).as_slice() {
            [data, Value::Array(sections), named] => {
                let sections: Vec<Vec<u8>> = sections.iter().map(hex_bytes).collect();
                faulted(
                    rested_digest(&hex_bytes(data), &sections, &sources(named))
                        .map(|found| text(&found)),
                )
            }
            _ => arity(),
        },
        "long_cited" => match arguments(input).as_slice() {
            [head, unit, count, tail] => long_cited(head, unit, count, tail),
            _ => arity(),
        },
        "unresolved" => text(unresolved(Some(input), ABSENT)),
        "cites" => Value::Array(
            cites_groups(input)
                .into_iter()
                .map(|groups| {
                    Value::Array(
                        groups
                            .into_iter()
                            .map(|part| part.map_or(Value::Null, text))
                            .collect(),
                    )
                })
                .collect(),
        ),
        "fragments" => texts(fragments(input)),
        other => Value::Bool(
            used_bool(other, input).unwrap_or_else(|| panic!("no form has the use {other}")),
        ),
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

/// `carried_kind` returns the `kind` of `row` if that kind is known and the row's keys, each a
/// text, are exactly that kind's keys with `case` and `kind`. Otherwise, it returns `Err`.
fn carried_kind(row: &Object) -> Result<&str, String> {
    let kind = text_of(row.get("kind")).ok_or_else(|| format!("{row:?} holds a kind"))?;
    let keys: &[&str] = match kind {
        "runbook" => &[
            "runbook",
            "readme",
            "cited_anchors",
            "sections",
            "missing",
            "sectioned",
            "rested",
            "unresolved",
        ],
        "sections" => &["cited", "readme", "sections", "missing"],
        "readme" => &["readme", "sectioned", "spans"],
        "digest" => &["data", "sections", "rested"],
        other => return Err(format!("a carried row of no kind {other:?}")),
    };
    let mut held = BTreeSet::new();
    for (key, _) in row.iter() {
        let key = key
            .to_str()
            .ok_or_else(|| format!("the key {key:?} of {row:?} is text"))?;
        held.insert(key);
    }
    let expected: BTreeSet<&str> = ["case", "kind"].iter().chain(keys).copied().collect();
    if held != expected {
        return Err(format!("the keys of {row:?}"));
    }
    Ok(kind)
}

/// `carried_inputs` builds a deduplication key from `kind` and the inputs of `row` in a fixed order,
/// with the cited anchors of a `sections` row as a sorted set.
fn carried_inputs(row: &Object, kind: &str) -> String {
    let inputs = match kind {
        "runbook" => vec![
            member(row, "runbook").clone(),
            member(row, "readme").clone(),
        ],
        "sections" => vec![
            texts(anchors(row.get("cited")).iter().map(String::as_str)),
            member(row, "readme").clone(),
        ],
        "readme" => vec![member(row, "readme").clone()],
        _ => vec![member(row, "data").clone(), member(row, "sections").clone()],
    };
    format!("{kind} {:?}", Value::Array(inputs))
}

/// `distinct_carried` counts the rows of `rows` whose case is `case`. It returns `Err` if two of them
/// have the same key from [`carried_inputs`].
fn distinct_carried(rows: &[Value], case: &str) -> Result<usize, String> {
    let mut held = BTreeSet::new();
    for row in rows {
        let Value::Object(row) = row else {
            return Err(format!("a carried row is an object, not {row:?}"));
        };
        if text_of(row.get("case")) != Some(case) {
            continue;
        }
        let kind = carried_kind(row)?;
        if !held.insert(carried_inputs(row, kind)) {
            return Err(format!("a carried row stands twice: {row:?}"));
        }
    }
    Ok(held.len())
}

/// Each row the carried case `case` recorded gives the script's values, and the count of rows is `count`.
fn carried_holds(case: &str, count: usize) {
    let rows = rows_of("carried");
    assert_eq!(distinct_carried(rows, case), Ok(count), "{case}");
    for row in rows {
        let Value::Object(row) = row else {
            panic!("a carried row is an object, not {row:?}");
        };
        if text_of(row.get("case")) != Some(case) {
            continue;
        }
        match carried_kind(row) {
            Ok("runbook") => runbook_holds(row),
            Ok("sections") => {
                let found =
                    cited_sections(&anchors(row.get("cited")), readme_of(member(row, "readme")));
                let expected = vec![
                    member(row, "sections").clone(),
                    member(row, "missing").clone(),
                ];
                assert_eq!(sections_value(found), Value::Array(expected), "{row:?}");
            }
            Ok("readme") => {
                let readme =
                    text_of(row.get("readme")).unwrap_or_else(|| panic!("{row:?} holds a README"));
                assert_eq!(
                    &Value::Bool(sectioned(readme)),
                    member(row, "sectioned"),
                    "{row:?}"
                );
                assert_eq!(&spans_value(readme)[0], member(row, "spans"), "{row:?}");
            }
            Ok(_) => {
                let found = digest(
                    member(row, "data"),
                    member(row, "sections"),
                    &Value::Array(Vec::new()),
                );
                assert_eq!(&found, member(row, "rested"), "{row:?}");
            }
            Err(why) => panic!("{why}"),
        }
    }
}

#[test]
fn a_carried_row_read_twice_or_keyed_by_no_text_is_refused() {
    let rows = rows_of("carried");
    let case = "an_explicit_anchor_behind_a_marker_labels_the_heading_below_it";
    let mut sections = rows.iter().filter_map(|row| match row {
        Value::Object(row)
            if text_of(row.get("case")) == Some(case)
                && text_of(row.get("kind")) == Some("sections") =>
        {
            Some(row)
        }
        _ => None,
    });
    let (Some(kept), Some(replaced)) = (sections.next(), sections.next()) else {
        panic!("the case {case} holds two rows of cited sections");
    };
    let mut reordered = Object::new();
    for (key, value) in kept.iter().collect::<Vec<_>>().into_iter().rev() {
        let value = match (key.to_str(), value) {
            (Some("cited"), Value::Array(cited)) => {
                Value::Array(cited.iter().rev().cloned().collect())
            }
            _ => value.clone(),
        };
        reordered.insert(key.clone(), value);
    }
    let swapped: Vec<Value> = rows
        .iter()
        .map(|row| match row {
            Value::Object(row) if row == replaced => Value::Object(reordered.clone()),
            other => other.clone(),
        })
        .collect();
    assert_eq!(swapped.len(), rows.len());
    assert_eq!(distinct_carried(rows, case), Ok(13));
    let why = distinct_carried(&swapped, case).err().unwrap_or_default();
    assert!(why.contains("stands twice"), "{why}");

    let mut keyed = kept.clone();
    keyed.insert(
        Text::from_code_points([0xd800])
            .unwrap_or_else(|| panic!("a lone surrogate is a code point")),
        Value::Null,
    );
    let why = carried_kind(&keyed).err().unwrap_or_default();
    assert!(why.contains("is text"), "{why}");
    assert_eq!(carried_kind(kept), Ok("sections"));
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
    assert!(sections_admitted(VALUES).is_ok());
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
        ("python", "\"3.9.25\"", "\"3.9.24\""),
        (
            "command",
            "python3 -I -B - < record.py",
            "python3 -I -B - < other.py",
        ),
    ] {
        assert!(VALUES.contains(recorded), "{key}");
        let changed = VALUES.replacen(recorded, other, 1);
        let why = sections_admitted(&changed).err().unwrap_or_default();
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
    assert_eq!(rows.len(), 390);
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
    assert_eq!(documents_support::pairs_hold(&rows), 180);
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
        "cites" => encoded(cites_groups(input)),
        other => panic!("a corpus of lists has no use {other}"),
    }
}

/// Each form's corpus: its use, its alphabet's count of tokens, its length, and `true` where its
/// results are lists recorded as digests of chunks, `false` where they are truth values recorded as
/// bits.
const CORPORA: [(&str, usize, usize, bool); 8] = [
    ("worded", 8, 6, false),
    ("lifted", 9, 5, false),
    ("underline", 6, 6, false),
    ("anchors_only", 9, 5, false),
    ("cited", 5, 4, false),
    ("word", 7, 4, false),
    ("fragments", 12, 5, true),
    ("cites", 12, 5, true),
];

enum Recorded<'v> {
    Bits(&'v str),
    Chunks(Vec<&'v str>),
}

struct Declared<'v> {
    used: &'v str,
    alphabet: Vec<&'v str>,
    length: usize,
    recorded: Recorded<'v>,
}

/// `declared` returns `Err` when `entry` lacks a `use` matching a form in [`CORPORA`], when its
/// count of tokens or its length differs from that form's, when the text count exceeds 2^20, when
/// `count × longest token byte length × length` exceeds 2^26 or overflows, or when its keys differ
/// from the form's shape: `bits` for truth values, `chunk` of 4,096 and `chunks` for lists.
fn declared(entry: &Object) -> Result<Declared<'_>, String> {
    let used = text_of(entry.get("use")).ok_or_else(|| format!("{entry:?} holds a use"))?;
    let &(_, tokens, pinned, lists) = CORPORA
        .iter()
        .find(|(form, ..)| *form == used)
        .ok_or_else(|| format!("the corpus of {used} is no form's"))?;
    let Some(Value::Array(alphabet)) = entry.get("alphabet") else {
        return Err(format!("{used}: the entry holds an alphabet"));
    };
    let Some(Value::Integer(length)) = entry.get("length") else {
        return Err(format!("{used}: the entry holds a length"));
    };
    let length: usize = length
        .to_string()
        .parse()
        .map_err(|why| format!("{used}: {why}"))?;
    if alphabet.len() != tokens || length != pinned {
        return Err(format!(
            "{used}: {} tokens to {length}, where the corpus holds {tokens} to {pinned}",
            alphabet.len()
        ));
    }
    let alphabet: Vec<&str> = alphabet
        .iter()
        .map(|token| text_of(Some(token)).ok_or_else(|| format!("a token, not {token:?}")))
        .collect::<Result<_, _>>()?;
    let count = (0..=length).try_fold(0usize, |sum, count| {
        sum.checked_add(alphabet.len().checked_pow(u32::try_from(count).ok()?)?)
    });
    let longest = alphabet.iter().map(|token| token.len()).max().unwrap_or(0);
    let bytes = count.and_then(|count| count.checked_mul(longest)?.checked_mul(length));
    if !count.is_some_and(|count| count <= 1 << 20) || !bytes.is_some_and(|bytes| bytes <= 1 << 26)
    {
        return Err(format!(
            "{used}: the texts of {length} tokens are too many or too long"
        ));
    }
    let keys: BTreeSet<&str> = entry.iter().filter_map(|(key, _)| key.to_str()).collect();
    let shape: BTreeSet<&str> = if lists {
        ["use", "alphabet", "length", "chunk", "chunks"].into()
    } else {
        ["use", "alphabet", "length", "bits"].into()
    };
    if keys != shape || keys.len() != entry.len() {
        return Err(format!("{used}: the keys of {entry:?}"));
    }
    let recorded = if lists {
        if entry.get("chunk") != Some(&number(4096)) {
            return Err(format!("{used}: the chunk is 4,096 results"));
        }
        let Some(Value::Array(chunks)) = entry.get("chunks") else {
            return Err(format!("{used}: the entry holds chunks"));
        };
        Recorded::Chunks(
            chunks
                .iter()
                .map(|chunk| text_of(Some(chunk)).ok_or_else(|| format!("a digest, not {chunk:?}")))
                .collect::<Result<_, _>>()?,
        )
    } else {
        Recorded::Bits(
            text_of(entry.get("bits")).ok_or_else(|| format!("{used}: the bits are text"))?,
        )
    };
    Ok(Declared {
        used,
        alphabet,
        length,
        recorded,
    })
}

#[test]
fn each_form_gives_the_script_s_result_on_every_text_of_its_corpus() {
    let Some(Value::Array(corpus)) = RECORDED.get("corpus") else {
        panic!("the values file holds a list corpus");
    };
    let mut uses: BTreeSet<&str> = CORPORA.iter().map(|(used, ..)| *used).collect();
    for entry in corpus {
        let Value::Object(entry) = entry else {
            panic!("a corpus is an object, not {entry:?}");
        };
        let declared = declared(entry).unwrap_or_else(|why| panic!("{why}"));
        let used = declared.used;
        assert!(uses.remove(used), "the corpus of {used} stands twice");
        let texts = texts_of(&declared.alphabet, declared.length);
        match declared.recorded {
            Recorded::Bits(bits) => {
                let found: Vec<bool> = texts
                    .iter()
                    .map(|input| {
                        used_bool(used, input)
                            .unwrap_or_else(|| panic!("a corpus of truth values has no use {used}"))
                    })
                    .collect();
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
            }
            Recorded::Chunks(expected) => {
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
                assert_eq!(found, expected, "{used}");
            }
        }
    }
    assert!(uses.is_empty(), "forms with no corpus: {uses:?}");
}

#[test]
fn a_corpus_past_its_size_or_of_the_other_shape_is_refused() {
    let Some(Value::Array(corpus)) = RECORDED.get("corpus") else {
        panic!("the values file holds a list corpus");
    };
    let entry = |used: &str| {
        corpus
            .iter()
            .find_map(|entry| match entry {
                Value::Object(entry) if text_of(entry.get("use")) == Some(used) => {
                    Some(entry.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("the values file holds the corpus of {used}"))
    };
    let refused = |entry: &Object, why: &str| {
        let found = declared(entry).err().unwrap_or_default();
        assert!(found.contains(why), "{found}");
    };
    for (used, ..) in CORPORA {
        assert!(declared(&entry(used)).is_ok(), "{used}");
    }
    let mut shrunk = entry("worded");
    shrunk.insert("length", number(5));
    refused(&shrunk, "where the corpus holds");
    let mut deep = entry("worded");
    deep.insert("alphabet", texts(["#"]));
    deep.insert("length", number(1_000_000));
    refused(&deep, "where the corpus holds");
    let mut empty = entry("worded");
    empty.insert("alphabet", texts([]));
    empty.insert("length", number(1));
    refused(&empty, "where the corpus holds");
    let long = "a".repeat(1 << 10);
    let mut wide = entry("worded");
    wide.insert("alphabet", texts([long.as_str(); 8]));
    refused(&wide, "too many or too long");
    let mut both = entry("fragments");
    both.insert("bits", Value::Null);
    refused(&both, "the keys of");
    let mut chunked = entry("worded");
    chunked.insert("chunk", Value::Null);
    refused(&chunked, "the keys of");
}

fn used_bool(used: &str, input: &str) -> Option<bool> {
    Some(match used {
        "worded" => WORDED.is_match(input),
        "lifted" => LIFTED.is_match(input),
        "underline" => UNDERLINE.is_match(input),
        "anchors_only" => ANCHORS_ONLY.is_match(input),
        "cited" => CITED.is_match(input),
        "word" => WORD.is_match(input),
        _ => return None,
    })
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
    let rows = documents_support::rows(&RECORDED);
    let raw: Vec<_> = rows
        .iter()
        .filter(|row| row.used == "rested_bytes")
        .collect();
    assert_eq!(raw.len(), 3);
    for row in raw {
        let arguments = arguments(row.input);
        let data = hex_bytes(&arguments[0]);
        assert!(std::str::from_utf8(&data).is_err(), "{}", row.name);
        assert_eq!(&used(row.used, row.input), row.result, "{}", row.name);
    }
}

#[test]
fn fields_that_join_to_one_text_give_one_digest() {
    let rows = documents_support::rows(&RECORDED);
    let result = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .map(|row| (row.result, used(row.used, row.input)))
            .unwrap_or_else(|| panic!("the values file holds the row {name:?}"))
    };
    let (held, joined) =
        result("a path that holds NUL bytes gives the digest of a path and a pair of its fields");
    let (paired, split) = result(
        "a path and a pair give the digest of a path that holds their fields joined by NUL bytes",
    );
    assert_eq!(held, &joined);
    assert_eq!(paired, &split);
    assert_eq!(joined, split);
    assert!(matches!(joined, Value::String(_)), "{joined:?}");
}

#[test]
fn rested_digest_reports_the_first_fault_in_source_order() {
    let lone = Text::from_code_points([u32::from('p'), 0xd800])
        .unwrap_or_else(|| panic!("a lone surrogate is a code point"));
    let fault = |sources: &[Source]| {
        let refusal = rested_digest(b"a", &[b"b".to_vec()], sources)
            .err()
            .unwrap_or_else(|| panic!("{sources:?} gives a fault"));
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
        refusal.to_string()
    };
    let bad_path: Source = (lone.clone(), Vec::new(), "zz".into());
    let found = fault(std::slice::from_ref(&bad_path));
    assert!(
        found.contains(&lone.repr()) && !found.contains("zz"),
        "{found}"
    );
    let bad_pair: Source = ("p".into(), vec![("x".into(), lone.clone())], "zz".into());
    let found = fault(&[bad_pair]);
    assert!(
        found.contains(&lone.repr()) && !found.contains("zz"),
        "{found}"
    );
    let bad_digest: Source = ("q".into(), Vec::new(), "0g".into());
    let found = fault(&[bad_digest.clone(), bad_path.clone()]);
    assert!(
        found.contains("0g") && !found.contains(&lone.repr()),
        "{found}"
    );
    let found = fault(&[bad_path, bad_digest]);
    assert!(
        found.contains(&lone.repr()) && !found.contains("0g"),
        "{found}"
    );
}

/// The address in a tag's `href` resolves with each line feed dropped. A name of the README with a
/// line feed inside it, as a character reference or as written, cites the whole README, so the
/// entry's digest covers every byte of it.
#[test]
fn a_readme_name_with_a_line_feed_inside_it_cites_the_whole_readme() {
    for link in [
        "Edit it as <a href=\"README.m&#10;d#editing-the-directory-file\">the README</a> states.\n",
        "Edit it as <a href=\"README.m\nd#editing-the-directory-file\">the README</a> states.\n",
    ] {
        let cited = cited_anchors(link).expect("the link decodes");
        assert_eq!(cited, BTreeSet::from([String::new()]), "{link:?}");
    }
    assert!(
        cited_anchors("Edit it as README.m d.\n")
            .expect("the text decodes")
            .is_empty()
    );
}

/// An anchor behind a code span leads no line, so the scan records none for it, and a README that
/// holds one is outside the form in which a linked anchor resolves.
#[test]
fn an_anchor_behind_a_code_span_takes_the_readme_out_of_its_form() {
    let shared = |first: &str| {
        format!(
            "# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
        )
    };
    assert!(!sectioned(&shared("- `flag` <a id=\"target\"></a>")));
    assert!(sectioned(&shared("- `flag` and no more")));
}

/// With each code span's two sides joined, the anchor behind a leading span leads its line, so the
/// README forms sections in that reading and in no other. A tag that no reading takes for a leading
/// anchor keeps the README out of form in both, and a README with no `<` is in form in both.
#[test]
fn a_readme_whose_anchor_follows_a_span_forms_sections_only_with_the_span_taken_out() {
    let shared = |first: &str| {
        format!("# Runbooks\n\n{first}\n\n## Gate\n\nStep one.\n\n## Other\n\nRead it.\n")
    };
    for first in ["`x`<a id=\"t\"></a>", "- `flag` <a id=\"target\"></a>"] {
        assert!(!sectioned(&shared(first)), "{first}");
        assert!(super::sectioned_joined(&shared(first)), "{first}");
    }
    // A README with a source's path on its last line, in form only with the span taken out.
    let cited = "# Runbooks\n\n`x`<a id=\"t\"></a>\n\n## Gate\n\nStep one.\n\n## Other\n\nRun scripts/hit-gate.py.\n";
    assert!(!sectioned(cited));
    assert!(super::sectioned_joined(cited));
    for (first, formed) in [
        ("<a id=\"t\"></a>", true),
        ("Step zero.", true),
        ("`x`<b>bold</b>", false),
        ("`x` and `<a id=\"t\"></a>", false),
    ] {
        assert_eq!(sectioned(&shared(first)), formed, "{first}");
        assert_eq!(super::sectioned_joined(&shared(first)), formed, "{first}");
    }
}
