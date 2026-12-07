//! These tests check `Pattern` against the rows of `pattern_recorded.json`, whose head names the
//! commit, the interpreter's release, the machine, each file the recorder loaded with its blob, and the
//! recorder's program. Each pattern holds its places in the inventory or the self-test, or the rule it
//! holds, beside what Python's `re.compile` gave and what the matcher is to give. Each row holds a
//! pattern index, a line index, the `re.search` result and the matcher's expected result. A pattern's
//! `stated` names the reason the Python and matcher results differ.

use std::sync::LazyLock;

use sha1::Sha1;

use super::{
    Frame, Group, MAX_COUNT, MAX_COUNT_DIGITS, MAX_NESTING, MAX_STEPS, Pattern, StepsExceeded,
};
use crate::json::{self, Value};
use crate::red_green::tree::blob_id;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("pattern_recorded.json"))
        .expect("the recorded document is JSON")
});

/// The most steps a search of a pattern of the inventory or of the self-test takes on a recorded line.
const MOST_STEPS: u64 = 3183;

/// A search's result in the recorded document's form.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Refused,
    Steps,
    None,
    Match { span: (usize, usize), group: Group },
}

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
        .get(key)
        .unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text.to_str().expect("the text holds no lone surrogate")
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
}

fn number(value: &Value) -> usize {
    let Value::Integer(integer) = value else {
        panic!("an integer, not {value:?}");
    };
    integer.to_string().parse().expect("the integer is a usize")
}

fn patterns() -> &'static [Value] {
    array(at(&RECORDED, "patterns"))
}

fn lines() -> &'static [Value] {
    array(at(&RECORDED, "lines"))
}

/// Each row as its pattern's entry, its line, Python's result and the matcher's.
fn rows() -> impl Iterator<Item = Row> {
    array(at(&RECORDED, "rows")).iter().map(|row| {
        let [pattern, line, python, matcher] = array(row) else {
            panic!("a row of four fields, not {row:?}");
        };
        Row {
            pattern: number(pattern),
            line: text(&lines()[number(line)]),
            python,
            matcher,
        }
    })
}

struct Row {
    pattern: usize,
    line: &'static str,
    python: &'static Value,
    matcher: &'static Value,
}

impl Row {
    fn entry(&self) -> &'static Value {
        &patterns()[self.pattern]
    }

    fn text(&self) -> &'static str {
        text(at(self.entry(), "text"))
    }
}

fn rows_of(rule: &str) -> Vec<Row> {
    let found: Vec<_> = rows()
        .filter(|row| rule_of(row.entry()) == Some(rule))
        .collect();
    assert!(
        !found.is_empty(),
        "the recorded document holds rows of {rule}"
    );
    found
}

fn rule_of(pattern: &Value) -> Option<&str> {
    let Value::Object(object) = pattern else {
        panic!("an object, not {pattern:?}");
    };
    object.get("rule").map(text)
}

fn expected(value: &Value) -> Found {
    match value {
        Value::Null => Found::None,
        Value::String(_) if text(value) == "refused" => Found::Refused,
        Value::String(_) if text(value) == "steps" => Found::Steps,
        Value::Array(items) => {
            let span = (number(&items[0]), number(&items[1]));
            let group = match &items[2..] {
                [] => Group::Absent,
                [Value::Null] => Group::Unset,
                [start, end, group] => Group::Set {
                    start: number(start),
                    end: number(end),
                    text: text(group).to_owned(),
                },
                _ => panic!("a match of two, three or five fields, not {value:?}"),
            };
            Found::Match { span, group }
        }
        _ => panic!("a recorded result, not {value:?}"),
    }
}

fn found(pattern: &str, line: &str) -> Found {
    let Ok(compiled) = Pattern::compile(pattern) else {
        return Found::Refused;
    };
    match compiled.search(line) {
        Err(fault) => {
            assert_eq!(fault, StepsExceeded { bound: MAX_STEPS });
            Found::Steps
        }
        Ok(None) => Found::None,
        Ok(Some(found)) => Found::Match {
            span: found.span(),
            group: found.group().clone(),
        },
    }
}

/// Holds every row of each rule in `rules` to the matcher's recorded result.
fn holds(rules: &[&str]) {
    for rule in rules {
        for row in rows_of(rule) {
            let (pattern, line) = (row.text(), row.line);
            assert_eq!(
                found(pattern, line),
                expected(row.matcher),
                "{rule}: {pattern:?} on {line:?}"
            );
        }
    }
}

/// `\d`, `\w` and `\S` give Python 3.9.25's result on each probe: U+0661 is a digit, U+10D40 is a
/// digit Unicode assigned after 13.0, `²` is a number and no digit, U+0301 is a combining mark, and
/// U+001C and U+00A0 are white space.
#[test]
fn the_three_classes_hold_each_probe_as_python_does() {
    holds(&["digit class", "word class", "nonspace class"]);
}

#[test]
fn each_recorded_pattern_compiles_as_the_matcher_is_to_compile_it() {
    let mut committed = 0;
    for pattern in patterns() {
        let source = text(at(pattern, "source"));
        let pattern_text = text(at(pattern, "text"));
        let compiled = Pattern::compile(pattern_text);
        match at(pattern, "matcher") {
            Value::Object(_) => {
                let groups = number(at(at(pattern, "matcher"), "compiled"));
                let compiled =
                    compiled.unwrap_or_else(|refusal| panic!("{pattern_text:?}: {refusal}"));
                assert_eq!(compiled.groups(), groups, "{pattern_text:?}");
                committed += usize::from(source == "inventory");
            }
            refused => {
                assert_eq!(text(refused), "refused");
                assert!(compiled.is_err(), "{pattern_text:?} is refused");
            }
        }
    }
    assert_eq!(committed, 106);
}

#[test]
fn each_recorded_row_gives_the_matcher_s_result() {
    for row in rows() {
        let (pattern, line) = (row.text(), row.line);
        assert_eq!(
            found(pattern, line),
            expected(row.matcher),
            "{pattern:?} on {line:?}"
        );
    }
}

/// Python's compile result: `Some` with its count of groups, or `None` for an exception, recorded as
/// an object of one member named by the exception's class with its message.
fn python_compiled(result: &Value) -> Option<usize> {
    let Value::Object(object) = result else {
        panic!("a compile result, not {result:?}");
    };
    let [(name, value)] = object.iter().collect::<Vec<_>>()[..] else {
        panic!("a compile result of one member, not {result:?}");
    };
    match (name.to_str(), value) {
        (Some("compiled"), Value::Integer(_)) => Some(number(value)),
        (Some(class), Value::String(_)) if !class.is_empty() && class != "compiled" => None,
        _ => panic!("a compile result, not {result:?}"),
    }
}

fn matcher_compiled(result: &Value) -> Option<usize> {
    match result {
        Value::String(_) if text(result) == "refused" => None,
        Value::Object(object) if object.len() == 1 => Some(number(at(result, "compiled"))),
        _ => panic!("a matcher's compile result, not {result:?}"),
    }
}

/// Each pattern's `stated` names the one kind of difference its fields show. Under `a construct
/// outside the grammar`, Python compiles the pattern, the matcher refuses it, and each differing row
/// records `refused` for the matcher. Under `the search past MAX_STEPS`, both compile the pattern
/// with one count of groups, at least one row differs, and each differing row records `steps`. Under
/// `the words of a refusal`, both refuse the pattern. With no `stated`, both compile the pattern with
/// one count of groups and every row agrees.
#[test]
fn the_fields_differ_on_the_stated_differences_alone() {
    let mut rows_apart: std::collections::HashMap<usize, Vec<&Value>> =
        std::collections::HashMap::new();
    for row in rows() {
        assert!(!matches!(row.python, Value::String(_)), "{:?}", row.python);
        expected(row.python);
        if row.python != row.matcher {
            rows_apart.entry(row.pattern).or_default().push(row.matcher);
        }
    }
    for (index, pattern) in patterns().iter().enumerate() {
        let Value::Object(object) = pattern else {
            panic!("an object, not {pattern:?}");
        };
        let python = python_compiled(at(pattern, "python"));
        let matcher = matcher_compiled(at(pattern, "matcher"));
        let apart = rows_apart.get(&index).map_or(&[][..], Vec::as_slice);
        let every = |sentinel: &str| {
            apart
                .iter()
                .all(|value| matches!(value, Value::String(_)) && text(value) == sentinel)
        };
        let holds = match object.get("stated").map(text) {
            None => python == matcher && python.is_some() && apart.is_empty(),
            Some("a construct outside the grammar") => {
                python.is_some() && matcher.is_none() && every("refused")
            }
            Some("the search past MAX_STEPS") => {
                python == matcher && python.is_some() && !apart.is_empty() && every("steps")
            }
            Some("the words of a refusal") => {
                python.is_none() && matcher.is_none() && apart.is_empty()
            }
            Some(other) => panic!("a stated difference, not {other}"),
        };
        assert!(holds, "{pattern:?}");
    }
}

#[test]
fn caret_holds_at_the_line_s_start_alone() {
    holds(&["caret first", "caret in one alternative of two"]);
}

#[test]
fn dollar_holds_at_the_end_and_ahead_of_one_final_line_feed() {
    holds(&[
        "dollar at the end",
        "dollar before one final line feed",
        "dollar inside an alternative",
        "dollar, then a line feed",
        "dollar, then a literal",
    ]);
}

#[test]
fn a_literal_and_an_escaped_literal_match_their_character() {
    holds(&["literal", "escaped literals", "literals outside ASCII"]);
}

#[test]
fn dot_takes_any_character_but_a_line_feed() {
    holds(&["dot", "dot at a line feed"]);
}

#[test]
fn a_bracket_class_holds_its_characters_and_ranges() {
    holds(&[
        "bracket class",
        "bracket class with a last dash",
        "bracket class with a caret inside",
        "class range from a dash",
        "bracket class with overlapping ranges",
    ]);
}

#[test]
fn a_group_matches_its_body() {
    holds(&["capturing group", "group"]);
}

#[test]
fn a_lookahead_tests_its_body_and_consumes_nothing() {
    holds(&["lookahead", "negative lookahead"]);
}

#[test]
fn alternatives_are_tried_from_left_to_right() {
    holds(&[
        "first alternative taken",
        "alternation backtracks",
        "alternation in a group",
        "empty alternative",
        "empty alternatives",
    ]);
}

#[test]
fn the_empty_pattern_matches_the_empty_text_at_the_start() {
    holds(&["empty pattern"]);
}

#[test]
fn a_quantifier_takes_all_it_can() {
    holds(&[
        "star",
        "plus",
        "question mark",
        "question mark takes its item",
        "count",
        "count of a group",
        "count of zero",
        "count at the largest",
        "count with leading zeros",
        "count of 4300 digits",
        "count of zero over a group",
    ]);
}

#[test]
fn a_quantifier_gives_back_one_item_at_a_time() {
    holds(&[
        "star gives back",
        "plus gives back",
        "star of a group gives back",
        "count of a group gives back",
        "count of a count gives back",
    ]);
}

#[test]
fn group_1_holds_its_last_capture_on_the_match_s_path() {
    holds(&[
        "group 1 in a repeated group",
        "group 1 repeated",
        "group 1 in a lookahead",
        "group 1 in a lookahead, kept",
        "group 1 in a lookahead, undone",
        "group 1 in a lookahead, undone in a group",
        "group 1 behind a negative lookahead",
        "group 1 in an alternative not taken",
        "group 1 in a failed alternative",
        "group 1 unset at a later start",
        "group 1 of a failed lookahead",
        "group 1 set and empty",
        "group 1 unset behind a question mark",
    ]);
}

#[test]
fn the_search_takes_the_leftmost_start_that_matches() {
    holds(&[
        "match at a later start",
        "group 1 at a later start",
        "spans count code points",
    ]);
}

/// Each refused text with the construct its refusal names and that construct's position.
const REFUSALS: &[(&str, &str, usize)] = &[
    (
        "(?:a{0})*",
        "a quantifier behind a group that can match the empty text",
        8,
    ),
    (
        "(?:(?=a))+",
        "a quantifier behind a group that can match the empty text",
        9,
    ),
    (
        "(?:|a)+",
        "a quantifier behind a group that can match the empty text",
        6,
    ),
    (
        "(?:(?!)|a)+",
        "a quantifier behind a group that can match the empty text",
        10,
    ),
    ("+a", "a quantifier with no item to repeat", 0),
    ("a|?", "a quantifier with no item to repeat", 2),
    ("a|{2}", "a quantifier with no item to repeat", 2),
    (r"[!-\d]", r"a range that ends in `\`, `[` or `-`", 1),
    ("[!-[]", r"a range that ends in `\`, `[` or `-`", 1),
    ("(?P=n)", "a named reference", 0),
    ("a{}", "a `{` that opens no count `{n}`", 1),
    ("a{\u{661}}", "a `{` that opens no count `{n}`", 1),
    ("a{99999999999999999999}", "a count above 16777216", 1),
    ("a{16777217}|b", "a count above 16777216", 1),
    ("\u{e9}^", "`^` behind the pattern's first character", 1),
    ("\\\n", "the escape `\\` before U+000A", 0),
    ("[a&&b]", "a doubled `&`, `|` or `~` inside a class", 2),
    ("[a||b]", "a doubled `&`, `|` or `~` inside a class", 2),
    ("[a~~b]", "a doubled `&`, `|` or `~` inside a class", 2),
    (
        "^(?:a*(?=([bc])|a).[bc])*$",
        "a capturing group inside a lookahead inside a repeated group",
        24,
    ),
    (
        "^(?:(?=([ab])?)[abx]x?){2}ac",
        "a capturing group inside a lookahead inside a repeated group",
        23,
    ),
    (
        "(?!(?:(a)c))a",
        "a capturing group inside a negative lookahead",
        6,
    ),
    (
        "(?!(?=(a)c))a",
        "a capturing group inside a negative lookahead",
        6,
    ),
    (r"\(", r"the escape `\(`", 0),
    (r"\\", r"the escape `\\`", 0),
    (r"\s", r"the escape `\s`", 0),
    (r"\D", r"the escape `\D`", 0),
    (r"\b", r"the escape `\b`", 0),
    (r"\n", r"the escape `\n`", 0),
    (r"\x41", r"the escape `\x`", 0),
    (r"\A", r"the escape `\A`", 0),
    (r"\Z", r"the escape `\Z`", 0),
    (r"(a)\1", r"the escape `\1`", 3),
    (r"\1", r"the escape `\1`", 0),
    ("a*?", "a lazy quantifier", 2),
    ("a+?", "a lazy quantifier", 2),
    ("a??", "a lazy quantifier", 2),
    ("a{2}?", "a lazy quantifier", 4),
    ("a{1,2}", "a count range `{m,n}`", 1),
    ("a{1,}", "a count range `{m,n}`", 1),
    ("a{,2}", "a count range `{m,n}`", 1),
    ("[^a]", "a negated class", 0),
    (r"[\d]", "an escape inside a class", 1),
    (r"[\]]", "an escape inside a class", 1),
    (
        "[-a]",
        "a `-` that neither opens a range nor stands last in the class",
        1,
    ),
    ("[!--]", r"a range that ends in `\`, `[` or `-`", 1),
    ("[]a]", "a `]` first in a class", 1),
    ("[[]", "a `[` inside a class", 1),
    ("[z-a]", "a range whose end precedes its start", 1),
    ("[a", "a class with no closing `]`", 0),
    ("[]", "a `]` first in a class", 1),
    ("(?P<n>a)", "a named group", 0),
    ("(?P<n>a)(?P=n)", "a named group", 0),
    ("(?<=a)b", "a lookbehind", 0),
    ("(?<!a)b", "a lookbehind", 0),
    ("(?i)a", "an inline flag", 0),
    ("(?i:a)", "an inline flag", 0),
    ("(a)?(?(1)b|c)", "a conditional", 4),
    ("(?#x)a", "a comment", 0),
    ("(?z)", "an unknown group extension", 0),
    ("a^", "`^` behind the pattern's first character", 1),
    ("(^a)", "`^` behind the pattern's first character", 1),
    ("a|^b", "`^` behind the pattern's first character", 2),
    ("^*", "a quantifier behind `^` or `$`", 1),
    ("$+", "a quantifier behind `^` or `$`", 1),
    ("(?=a)*", "a quantifier behind a lookahead", 5),
    ("(?!a)+", "a quantifier behind a lookahead", 5),
    (
        "(a*)*",
        "a quantifier behind a group that can match the empty text",
        4,
    ),
    (
        "(?:)+",
        "a quantifier behind a group that can match the empty text",
        4,
    ),
    (
        "(?:a?)+",
        "a quantifier behind a group that can match the empty text",
        6,
    ),
    (
        "(?:$)*",
        "a quantifier behind a group that can match the empty text",
        5,
    ),
    (
        "(?:a?){2}",
        "a quantifier behind a group that can match the empty text",
        6,
    ),
    (
        "(?:a*)?",
        "a quantifier behind a group that can match the empty text",
        6,
    ),
    ("a**", "a quantifier behind a quantifier", 2),
    ("a{2}{3}", "a quantifier behind a quantifier", 4),
    ("*a", "a quantifier with no item to repeat", 0),
    ("a|*", "a quantifier with no item to repeat", 2),
    ("a]", "a `]` outside a class", 1),
    ("a{", "a `{` that opens no count `{n}`", 1),
    ("a}", "a `}` that closes no count", 1),
    ("a{x}", "a `{` that opens no count `{n}`", 1),
    ("{", "a `{` that opens no count `{n}`", 0),
    (")", "a `)` that closes no group", 0),
    ("a)", "a `)` that closes no group", 1),
    ("\\", r"a `\` at the pattern's end", 0),
    ("a{16777217}", "a count above 16777216", 1),
    ("a{4294967294}", "a count above 16777216", 1),
    ("a{4294967295}", "a count above 16777216", 1),
    (
        "(?!(a)c)a",
        "a capturing group inside a negative lookahead",
        3,
    ),
    (
        "(?:(?!(a)c).)*",
        "a capturing group inside a negative lookahead",
        6,
    ),
    ("(", "a group with no closing `)`", 0),
];

/// Each refused pattern of the recorded document stands in [`REFUSALS`], nests one level past
/// [`MAX_NESTING`], or spells a count with one digit more than [`MAX_COUNT_DIGITS`]; the test checks
/// the construct and position of each, and that the nesting at [`MAX_NESTING`] compiles.
#[test]
fn each_refused_text_names_its_construct_and_position() {
    let nested = |depth: usize| format!("{}a{}", "(?:".repeat(depth), ")".repeat(depth));
    let too_deep = nested(MAX_NESTING + 1);
    let refusal = Pattern::compile(&too_deep).expect_err("33 nested groups are refused");
    assert_eq!(
        (refusal.construct(), refusal.at()),
        ("a group nested deeper than 32", 3 * MAX_NESTING)
    );
    let at_bound = Pattern::compile(&nested(MAX_NESTING)).expect("32 nested groups compile");
    assert_eq!(at_bound.groups(), 0);
    let too_long = format!("a{{{}1}}", "0".repeat(MAX_COUNT_DIGITS));
    let refusal = Pattern::compile(&too_long).expect_err("4301 digits are refused");
    assert_eq!(
        (refusal.construct(), refusal.at()),
        ("a count written with more than 4300 digits", 1)
    );
    let at_width = format!("a{{{}1}}", "0".repeat(MAX_COUNT_DIGITS - 1));
    assert!(Pattern::compile(&at_width).is_ok(), "4300 digits compile");
    for &(pattern, construct, position) in REFUSALS {
        let refusal = Pattern::compile(pattern).expect_err(pattern);
        assert_eq!(
            (refusal.construct(), refusal.at()),
            (construct, position),
            "{pattern:?}"
        );
    }
    for pattern in patterns() {
        if matches!(at(pattern, "matcher"), Value::Object(_)) {
            continue;
        }
        let pattern = text(at(pattern, "text"));
        assert!(
            pattern == too_deep
                || pattern == too_long
                || REFUSALS.iter().any(|(refused, ..)| *refused == pattern),
            "{pattern:?}"
        );
    }
    for &(refused, ..) in REFUSALS {
        assert!(
            patterns()
                .iter()
                .any(|pattern| text(at(pattern, "text")) == refused
                    && matches!(at(pattern, "matcher"), Value::String(_))),
            "{refused:?} is a refused pattern of the recorded document"
        );
    }
}

#[test]
fn each_recorded_search_ends_at_its_own_step_count() {
    for row in rows().filter(|row| !matches!(row.matcher, Value::String(_))) {
        let compiled = Pattern::compile(row.text()).expect("the row's pattern compiles");
        let (found, steps) = compiled
            .search_within(row.line, MAX_STEPS)
            .expect("the row's search ends within the bound");
        assert_eq!(
            compiled.search_within(row.line, steps),
            Ok((found, steps)),
            "{:?}",
            row.text()
        );
        if steps > 0 {
            assert_eq!(
                compiled.search_within(row.line, steps - 1),
                Err(StepsExceeded { bound: steps - 1 }),
                "{:?}",
                row.text()
            );
        }
    }
}

#[test]
fn a_refusal_and_the_fault_each_read_as_one_sentence() {
    let refusal = Pattern::compile("a*?").expect_err("a lazy quantifier is refused");
    assert_eq!(
        refusal.to_string(),
        "the pattern holds a lazy quantifier at position 2"
    );
    assert_eq!(
        StepsExceeded { bound: MAX_STEPS }.to_string(),
        "the search took more than 16777216 steps"
    );
    assert_eq!(MAX_COUNT, MAX_STEPS);
}

/// `^a*b` on `aaab` takes ten steps: `^`, four splits of the star, three `a`, the `a` that fails at
/// `b`, and `b`.
#[test]
fn a_search_ends_at_its_bound_and_faults_one_step_past_it() {
    let pattern = Pattern::compile("^a*b").expect("the pattern compiles");
    let (found, steps) = pattern
        .search_within("aaab", MAX_STEPS)
        .expect("the search ends");
    assert_eq!(steps, 10);
    assert_eq!(found.as_ref().map(super::Match::span), Some((0, 4)));
    for bound in [steps + 1, steps] {
        assert_eq!(
            pattern.search_within("aaab", bound),
            Ok((found.clone(), steps))
        );
    }
    assert_eq!(
        pattern.search_within("aaab", steps - 1),
        Err(StepsExceeded { bound: steps - 1 })
    );
}

#[test]
fn a_search_past_max_steps_ends_with_the_fault() {
    holds(&[
        "search past the step bound",
        "search past the step bound inside a negative lookahead",
    ]);
}

/// A lookahead costs one step plus the steps its body takes; a split, a save of group 1 and each of
/// a count's instructions cost one step each.
#[test]
fn each_item_takes_one_step_at_each_test() {
    for (pattern, line, steps) in [
        ("^a", "a", 2),
        ("a$", "a", 2),
        (".", "a", 1),
        ("[a]", "a", 1),
        (r"\d", "1", 1),
        ("(?=a)a", "a", 3),
        ("(?!b)a", "a", 3),
        ("(a)", "a", 3),
        ("a|b", "b", 3),
        ("a{2}", "aa", 6),
        ("a*", "", 2),
    ] {
        let compiled = Pattern::compile(pattern).expect("the pattern compiles");
        let (found, taken) = compiled
            .search_within(line, MAX_STEPS)
            .expect("the search ends");
        assert!(found.is_some(), "{pattern:?}");
        assert_eq!(taken, steps, "{pattern:?}");
    }
}

/// `^(?=a|a)b` on `a` takes five steps: `^`, the lookahead, its split, its first `a`, and the `b`
/// that fails. The lookahead's second `a` stays untried once its first holds, so a bound of four
/// faults.
#[test]
fn a_held_lookahead_drops_its_other_alternatives() {
    let pattern = Pattern::compile("^(?=a|a)b").expect("the pattern compiles");
    assert_eq!(pattern.search_within("a", 5), Ok((None, 5)));
    assert_eq!(
        pattern.search_within("a", 4),
        Err(StepsExceeded { bound: 4 })
    );
}

/// A step pushes at most two frames, so a search holds at most twice [`MAX_STEPS`] frames: at no more
/// than 24 bytes per `Frame`, the frames occupy at most 805,306,368 bytes.
#[test]
fn the_bound_of_steps_bounds_the_frames_a_search_holds() {
    let size = u64::try_from(std::mem::size_of::<Frame>()).expect("the size fits");
    assert!(size <= 24, "{size}");
    assert_eq!(2 * MAX_STEPS * size, 805_306_368);
}

/// `b` on `aaaa` fails at each of its five starts, one step each.
#[test]
fn the_bound_counts_the_steps_of_every_start() {
    let pattern = Pattern::compile("b").expect("the pattern compiles");
    assert_eq!(pattern.search_within("aaaa", 5), Ok((None, 5)));
    assert_eq!(
        pattern.search_within("aaaa", 4),
        Err(StepsExceeded { bound: 4 })
    );
}

/// A search of a line of 1,000,000 characters runs to its end, since the backtracking state of each
/// item stands on the heap.
#[test]
fn a_long_line_is_searched_with_its_state_on_the_heap() {
    let line = "a".repeat(1_000_000);
    let pattern = Pattern::compile("^(?:a|b)*$").expect("the pattern compiles");
    let found = pattern
        .search(&line)
        .expect("the search ends within its bound");
    assert_eq!(found.map(|found| found.span()), Some((0, 1_000_000)));
}

#[test]
fn the_committed_patterns_take_at_most_the_recorded_steps() {
    let most = rows()
        .filter(|row| text(at(row.entry(), "source")) != "composed")
        .filter_map(|row| {
            let compiled = Pattern::compile(row.text()).ok()?;
            let (_, steps) = compiled
                .search_within(row.line, MAX_STEPS)
                .expect("a committed pattern ends within the bound");
            Some(steps)
        })
        .max();
    assert_eq!(most, Some(MOST_STEPS));
}

/// The test compares the Git blob ID of `scripts/select-tests.py` with the one `recorded.loaded` names
/// and fails if the IDs differ. If reading the script returns `NotFound`, the test returns before the
/// comparison.
#[test]
fn the_tree_s_script_is_the_blob_the_rows_were_recorded_from() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/select-tests.py");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let recorded = array(at(at(&RECORDED, "recorded"), "loaded"))
        .iter()
        .find_map(|entry| match array(entry) {
            [name, blob] if text(name) == "scripts/select-tests.py" => Some(text(blob)),
            _ => None,
        })
        .expect("the head names the script's blob");
    assert_eq!(blob_id::<Sha1>(&bytes), recorded);
}
