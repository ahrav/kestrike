//! The cases call the per-case rules on recorded members built in memory.

use super::{final_check, states};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Integer, Value};
use crate::text::Text;

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

#[test]
fn the_final_check_reads_the_two_members_of_the_slice_from_five_to_three_before_the_end() {
    let rows = [
        (r#"["-lncheck", "final", "a", "b", "c"]"#, true),
        (r#"["p", "-lncheck", "final", "a", "b", "c"]"#, true),
        (r#"["p", "-lncheck", "final", "a", "b"]"#, false),
        (r#"["-lncheck", "final", "a", "b"]"#, false),
        (r#"["final", "-lncheck", "a", "b", "c"]"#, false),
        (r#"[true, "final", "a", "b", "c"]"#, false),
        (r#"["-lncheck"]"#, false),
        ("[]", false),
        (r#""-lncheck final a b c""#, false),
    ];
    for (command, wanted) in rows {
        let found = final_check(Some(&value(command)), "c").map_err(|error| error.to_string());
        assert_eq!(found, Ok(wanted), "{command}");
    }
    assert_eq!(final_check(None, "c").ok(), Some(false));
    for (command, kind) in [
        ("null", "NoneType"),
        ("5", "int"),
        ("true", "bool"),
        ("{}", "dict"),
    ] {
        let refused = final_check(Some(&value(command)), "c");
        let wanted = format!("c records a command that is a {kind}, which no slice cuts");
        assert!(
            matches!(&refused, Err(Error::Type(words)) if *words == wanted),
            "{command}: {refused:?}"
        );
    }
}

#[test]
fn the_states_carry_the_recorded_texts_and_the_distinct_count() {
    let integer = |digits: &str| Integer::from_digits(false, digits).expect("an integer");
    let text = |words: &str| Text::from(words);
    for (states, first, second, distinct) in [
        (r#"["1", "07"]"#, "1", "07", "7"),
        (r#"["3", "\u0661"]"#, "3", "\u{661}", "1"),
    ] {
        let found = states_of(Some(&value(states)));
        assert_eq!(
            found.map_err(|error| error.to_string()),
            Ok(([text(first), text(second)], integer(distinct))),
            "{states}"
        );
    }
    for states in [
        None,
        Some("null"),
        Some(r#"["1", "0"]"#),
        Some(r#"["1", "00"]"#),
    ] {
        let found = states_of(states.map(value).as_ref());
        let Err(Error::Refusal(refusal)) = found else {
            panic!("{states:?}: {found:?}");
        };
        assert_eq!(
            (refusal.code(), refusal.reason()),
            (Code::Mismatch, "c records no explored state")
        );
    }
    let malformed = states_of(Some(&value(r#"["1", "x"]"#)));
    let Err(Error::Refusal(refusal)) = malformed else {
        panic!("{malformed:?}");
    };
    assert_eq!(refusal.code(), Code::ToolFailure);
    let long = format!(r#"["1", "{}"]"#, "9".repeat(5000));
    let found = states_of(Some(&value(&long)));
    assert!(matches!(found, Err(Error::Value(_))), "{found:?}");
}

fn states_of(found: Option<&Value>) -> Result<([Text; 2], Integer), Error> {
    states("c", found)
}
