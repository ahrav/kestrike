use super::*;
use crate::json::Value;
use crate::measurement_frame::test_support::{items, members, recorded};
use crate::text::Text;

fn rows(name: &str) -> Vec<(&'static Text, bool)> {
    let rows: Vec<_> = items(
        members(recorded("patterns"))
            .get(name)
            .unwrap_or_else(|| panic!("the rows of {name} are recorded")),
    )
    .iter()
    .map(|row| match items(row) {
        [Value::String(text), Value::Bool(result)] => (text, *result),
        other => panic!("a row of a text and a result, not {other:?}"),
    })
    .collect();
    assert!(rows.iter().any(|(_, result)| *result), "{name} takes a row");
    assert!(
        rows.iter().any(|(_, result)| !*result),
        "{name} refuses a row"
    );
    rows
}

fn check(name: &str, pattern: Pattern) {
    for (text, expected) in rows(name) {
        assert_eq!(pattern.fullmatch(text), expected, "{name} on {text:?}");
    }
}

#[test]
fn commit_gives_the_recorded_result_on_each_row() {
    check("COMMIT", COMMIT);
}

#[test]
fn ticket_gives_the_recorded_result_on_each_row() {
    check("TICKET", TICKET);
}

#[test]
fn snake_gives_the_recorded_result_on_each_row() {
    check("SNAKE", SNAKE);
}

#[test]
fn declaration_gives_the_recorded_result_on_each_row() {
    check("DECLARATION", DECLARATION);
}

#[test]
fn variant_gives_the_recorded_result_on_each_row() {
    check("VARIANT", VARIANT);
}

#[test]
fn pathed_gives_the_recorded_result_on_each_row() {
    for (text, expected) in rows("PATHED") {
        let bytes: Vec<u8> = text
            .code_points()
            .map(|code| u8::try_from(code).expect("a recorded byte is a code point below 256"))
            .collect();
        assert_eq!(PATHED.search(&bytes), expected, "PATHED on {text:?}");
    }
}

#[test]
fn a_later_letter_and_a_later_number_that_is_no_decimal_digit_fail_declaration_and_variant_and_no_recorded_row_holds_either()
 {
    let later = ['\u{1e290}', '\u{1d2c0}'];
    for code in later {
        for text in [format!("pub fn {code}"), format!("pub {code}")] {
            assert!(
                !DECLARATION.fullmatch(&Text::from(text.as_str())),
                "{text:?}"
            );
        }
        assert!(!VARIANT.fullmatch(&Text::from(format!("A{code}").as_str())));
    }
    for earlier in ['\u{16f4}', '\u{2160}'] {
        for text in [format!("pub fn {earlier}"), format!("pub {earlier}")] {
            assert!(
                DECLARATION.fullmatch(&Text::from(text.as_str())),
                "{text:?}"
            );
        }
        assert!(VARIANT.fullmatch(&Text::from(format!("A{earlier}").as_str())));
    }
    let holds = |text: &Text| {
        text.code_points()
            .any(|code| later.iter().any(|&one| u32::from(one) == code))
    };
    for code in later {
        assert!(holds(&Text::from(format!("pub {code}").as_str())));
    }
    for (_, rows) in members(recorded("patterns")).iter() {
        for row in items(rows) {
            let Value::String(text) = &items(row)[0] else {
                panic!("a row opens with a text, not {row:?}");
            };
            assert!(!holds(text), "{text:?}");
        }
    }
}
