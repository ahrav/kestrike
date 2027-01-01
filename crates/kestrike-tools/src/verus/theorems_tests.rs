//! Cases of [`super`] over the text of one source. Each expected digest is taken from tokens written out by hand.

use std::collections::BTreeMap;

use super::{items, lexed};
use crate::tla_check::digest::Texts;

/// The statements of `source`, each under its item's name, as its tokens with a blank between two.
fn statements(source: &str) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    items(&lexed(source), &mut |name: &str, statement: &[&str]| {
        let earlier = found.insert(name.to_owned(), statement.join(" "));
        assert_eq!(earlier, None, "{name}");
    });
    found
}

fn digest(source: &str, name: &str) -> Option<String> {
    let spans = statements(source).into_iter().map(|(name, statement)| {
        let tokens = statement.split(' ').map(str::to_owned).collect();
        (name, statement, tokens)
    });
    Texts::new(spans).digest(name)
}

/// A function with an `ensures` or a `returns` gives its attributes, signature and clauses, in the form of `verus!`
/// and in that of an attribute, also where a clause holds a brace. Every other item gives its whole text.
#[test]
fn a_statement_leaves_the_body_of_a_function_that_promises_something_out() {
    let source = "#[cfg_attr(ghost, verus_spec(r => requires a < b, ensures r == b - a))]\n\
         #[inline]\npub(super) const fn apart(a: u64, b: u64) -> u64 { b - a }\n\
         pub const LIMIT: u64 = 1 << 4;\n\
         verus! {\n\
         pub open spec fn held(x: Option<int>) -> bool { x is Some }\n\
         proof fn split(x: Option<int>)\n    requires held(x),\n    ensures match x { Some(y) => y > 0, None => false }, 'a' != '{'\n{ assert(true); }\n\
         fn one() -> (r: u64) returns 1u64, { 1 }\n\
         proof fn control() { assert(!held(None)); }\n\
         impl Kept { pub fn new(at: u64) -> (k: Self) ensures k.at == at { Self { at } } }\n\
         }\n\
         impl PartialEq for crate::kept::Kept { fn eq(&self, other: &Self) -> bool { true } }\n\
         use crate::model::weak as strong;\nmod elsewhere;\n";
    let expected = [
        (
            "Kept",
            "impl PartialEq for crate :: kept :: Kept { fn eq ( & self , other : & Self ) -> bool { true } }",
        ),
        ("LIMIT", "pub const LIMIT : u64 = 1 << 4 ;"),
        (
            "apart",
            "# [ cfg_attr ( ghost , verus_spec ( r => requires a < b , ensures r == b - a ) ) ] # [ inline ] \
             pub ( super ) const fn apart ( a : u64 , b : u64 ) -> u64",
        ),
        (
            "control",
            "proof fn control ( ) { assert ( ! held ( None ) ) ; }",
        ),
        ("eq", "fn eq ( & self , other : & Self ) -> bool { true }"),
        (
            "held",
            "pub open spec fn held ( x : Option < int > ) -> bool { x is Some }",
        ),
        (
            "new",
            "pub fn new ( at : u64 ) -> ( k : Self ) ensures k . at == at",
        ),
        ("one", "fn one ( ) -> ( r : u64 ) returns 1u64 ,"),
        (
            "split",
            "proof fn split ( x : Option < int > ) requires held ( x ) , \
             ensures match x { Some ( y ) => y > 0 , None => false } , 'a' != '{'",
        ),
        ("strong", "use crate :: model :: weak as strong ;"),
    ];
    let expected = expected.map(|(name, text)| (name.to_owned(), text.to_owned()));
    assert_eq!(statements(source), BTreeMap::from(expected));
}

/// An item of a form that the reader does not know counts under each of its words, and the item behind it is read.
#[test]
fn an_item_of_an_unknown_form_counts_under_each_of_its_words() {
    let found = statements("broadcast group facts { a, b } made!(c); fn d() {}");
    let names: Vec<&str> = found.keys().map(String::as_str).collect();
    let expected = ["a", "b", "broadcast", "c", "d", "facts", "group", "made"];
    assert_eq!(names, expected);
    assert_eq!(found["b"], "broadcast group facts { a , b }");
    assert_eq!(found["d"], "fn d ( ) { }");
}

/// The digest moves with the premise, the promise and an item that either reaches through another, and stays with the
/// body of a function that promises something, with an item that the statement does not reach, and with the layout.
#[test]
fn a_digest_covers_what_its_statement_reaches() {
    let source = "const LEAST: int = 1;\nspec fn valid(n: int) -> bool { n >= LEAST }\nspec fn other() -> bool { true }\n\
         fn claim(n: u64) -> (r: u64) requires valid(n as int), n < 9, ensures r == n { n }\n\
         proof fn control() { assert(!valid(0)); }\n";
    let first = digest(source, "claim");
    assert!(first.is_some());
    let changed = |from: &str, to: &str| {
        assert!(source.contains(from), "{from}");
        digest(&source.replace(from, to), "claim") != first
    };
    for (from, to) in [
        ("ensures r == n", "ensures true"),
        ("n < 9", "n < 1"),
        ("n >= LEAST", "true"),
        ("int = 1", "int = 0"),
        ("n: u64", "n: u32"),
    ] {
        assert!(changed(from, to), "{from}");
    }
    for (from, to) in [
        ("{ n }", "{ n + 0 }"),
        ("{ true }", "{ false }"),
        ("{ assert(!valid(0)); }", "{}"),
        (
            "requires valid(n as int), n < 9",
            "\n    requires\n        valid( n as int ),\n        n<9",
        ),
    ] {
        assert!(!changed(from, to), "{from}");
    }
    let control = digest(source, "control");
    let emptied = source.replace("{ assert(!valid(0)); }", "{}");
    assert_ne!(digest(&emptied, "control"), control);
    assert_eq!(digest(source, "absent"), None);
}
