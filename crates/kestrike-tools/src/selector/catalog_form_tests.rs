use super::{REWRITE, form_problem};
use crate::selector::CATALOG;

const BASELINE: &str = "0123456789abcdef0123456789abcdef01234567";

/// Four records as the layout writes them. A record's members stand in the order it holds them:
/// `controls` follows `tests` in the first.
const FIRST: &str = r#"    {
      "id": "a-first",
      "property": "P-1",
      "tests": [
        "net::a_case"
      ],
      "controls": []
    }"#;
const SECOND: &str = r#"    {
      "id": "b-second",
      "invariant": "a caf\u00e9 keeps \u2019one\u2019 key",
      "tests": []
    }"#;
const THIRD: &str = r#"    {
      "id": "c-third",
      "tests": []
    }"#;
const FOURTH: &str = r#"    {
      "id": "d-fourth",
      "tests": []
    }"#;

/// A catalog of `records` in the layout, with its final line feed.
fn catalog(records: &[&str]) -> String {
    format!(
        "{{\n  \"baseline\": \"{BASELINE}\",\n  \"records\": [\n{}\n  ]\n}}\n",
        records.join(",\n")
    )
}

fn formed() -> String {
    catalog(&[FIRST, SECOND, THIRD, FOURTH])
}

/// The words of a refusal of the form behind what it found.
fn cure() -> String {
    format!(
        "; {CATALOG} holds its records in the order of their ids, each member and each item on a \
         line of its own: write the output of `{REWRITE}` to a new file and move that file into \
         its place"
    )
}

fn refusal(text: &str) -> String {
    form_problem(text)
        .unwrap_or_else(|| panic!("the text is refused: {text}"))
        .to_string()
}

#[test]
fn a_catalog_in_the_layout_with_its_records_in_the_order_of_their_ids_passes() {
    assert_eq!(form_problem(&formed()), None);
    let empty = format!("{{\n  \"baseline\": \"{BASELINE}\",\n  \"records\": []\n}}\n");
    assert_eq!(form_problem(&empty), None);
}

#[test]
fn the_line_of_the_cure_names_the_catalog_s_path() {
    assert_eq!(
        REWRITE,
        format!("jq --indent 2 -a '.records |= sort_by(.id)' {CATALOG}")
    );
}

#[test]
fn records_out_of_order_are_refused_at_the_first_one_out_of_place() {
    let behind = |record: &str, before: &str| {
        format!(
            "the catalog's record '{record}' stands behind '{before}', whose id sorts after its own{}",
            cure()
        )
    };
    assert_eq!(
        refusal(&catalog(&[FIRST, THIRD, SECOND, FOURTH])),
        behind("b-second", "c-third")
    );
    assert_eq!(
        refusal(&catalog(&[SECOND, FIRST, FOURTH, THIRD])),
        behind("a-first", "b-second")
    );
}

/// The order is that of the ids' bytes: an upper-case letter stands before every lower-case one.
#[test]
fn the_order_of_the_ids_is_the_order_of_their_bytes() {
    let upper = THIRD.replace("c-third", "Z-upper");
    assert_eq!(form_problem(&catalog(&[&upper, FIRST, SECOND])), None);
    assert!(
        refusal(&catalog(&[FIRST, &upper, SECOND]))
            .starts_with("the catalog's record 'Z-upper' stands behind 'a-first', "),
    );
}

#[test]
fn two_records_of_one_id_stand_in_order() {
    let twin = THIRD.replace(
        "\"tests\": []",
        "\"tests\": [],\n      \"module\": \"twin\"",
    );
    assert_eq!(form_problem(&catalog(&[FIRST, THIRD, &twin])), None);
    assert_eq!(form_problem(&catalog(&[FIRST, &twin, THIRD])), None);
}

#[test]
fn a_record_on_one_line_is_refused_at_the_first_line_that_differs() {
    let line = r#"    {"id": "c-third", "tests": []}"#;
    assert_eq!(
        refusal(&catalog(&[FIRST, SECOND, line, FOURTH])),
        format!(
            "the catalog's line 17 holds '\"id\": \"c-third\", \"tests\": []}},\\n' where its \
             layout writes '\\n', from character 6{}",
            cure()
        )
    );
}

#[test]
fn a_list_on_one_line_is_refused_at_its_line() {
    let listed = FIRST.replace(
        "\"tests\": [\n        \"net::a_case\"\n      ],",
        "\"tests\": [\"net::a_case\"],",
    );
    assert_ne!(listed, FIRST);
    assert_eq!(
        refusal(&catalog(&[&listed, SECOND, THIRD, FOURTH])),
        format!(
            "the catalog's line 7 holds '\"net::a_case\"],\\n' where its layout writes '\\n', \
             from character 17{}",
            cure()
        )
    );
}

/// A refusal shows 48 code points of a line from the first that differs, and three dots behind
/// a line it cut.
#[test]
fn a_refusal_shows_a_long_line_cut() {
    let long = "x".repeat(60);
    let line = format!(r#"    {{"id": "c-third", "tests": [], "reference": "{long}"}}"#);
    let found = refusal(&catalog(&[FIRST, SECOND, &line, FOURTH]));
    let shown = format!(
        "the catalog's line 17 holds '\"id\": \"c-third\", \"tests\": [], \"reference\": \"{}'... \
         where its layout writes '\\n', from character 6; ",
        "x".repeat(4)
    );
    assert!(found.starts_with(&shown), "{found}");
}

#[test]
fn a_catalog_without_its_final_line_feed_or_with_two_is_refused() {
    let formed = formed();
    let bare = formed.strip_suffix('\n').expect("the final line feed");
    assert_eq!(
        refusal(bare),
        format!(
            "the catalog's line 26 holds '' where its layout writes '\\n', from character 2{}",
            cure()
        )
    );
    assert_eq!(
        refusal(&format!("{formed}\n")),
        format!(
            "the catalog's line 27 holds '\\n' where its layout writes '', from character 1{}",
            cure()
        )
    );
}

/// The layout writes U+00E9 as its escape, so the character itself is a difference of its line.
#[test]
fn a_character_written_raw_where_the_layout_escapes_it_is_refused() {
    let raw = SECOND.replace("caf\\u00e9", "caf\u{e9}");
    assert_ne!(raw, SECOND);
    assert_eq!(
        refusal(&catalog(&[FIRST, &raw, THIRD, FOURTH])),
        format!(
            "the catalog's line 14 holds '\u{e9} keeps \\\\u2019one\\\\u2019 key\",\\n' where its \
             layout writes '\\\\u00e9 keeps \\\\u2019one\\\\u2019 key\",\\n', from character 26{}",
            cure()
        )
    );
}

#[test]
fn a_deeper_indentation_is_refused_at_the_first_member() {
    let four = formed().replace("\n  ", "\n    ");
    let found = refusal(&four);
    assert!(
        found.starts_with("the catalog's line 2 holds '  \"baseline\": ")
            && found.contains("'... where its layout writes '\"baseline\": ")
            && found.contains("'..., from character 3; "),
        "{found}"
    );
}

#[test]
fn a_text_with_no_records_to_order_is_refused_for_what_it_lacks() {
    assert_eq!(
        refusal("{\"records\": [}"),
        "the catalog is no JSON at byte 13: expected a value"
    );
    for text in ["[]\n", "{}\n", "{\n  \"records\": {}\n}\n"] {
        assert_eq!(refusal(text), "the catalog holds no list of records");
    }
    let nameless = THIRD.replace("\"id\": \"c-third\"", "\"id\": 3");
    for record in [nameless.as_str(), "    []"] {
        assert_eq!(
            refusal(&catalog(&[FIRST, record, FOURTH])),
            "the catalog's record 1 holds no text id to sort it by"
        );
    }
}
