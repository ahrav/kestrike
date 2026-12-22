//! The `#[test]` attribute of a crate whose unit tests build as several test
//! targets from one module tree.
//!
//! A crate root that declares `#[macro_use] extern crate unit_test_attribute;`
//! puts [`macro@test`] ahead of the standard library's `#[test]` in every
//! module below it: a name of the `macro_use` prelude shadows the same name of
//! the standard library prelude. The attribute decides nothing. It hands the
//! function it annotates, with the function's other attributes, to the
//! `unit_test!` macro in scope where the function stands, and that macro and
//! the root macro it names decide whether the target being compiled keeps the
//! test.
//!
//! The attribute owns one invariant: the tokens of the function reach
//! `unit_test!` unchanged and in order. A kept test therefore has the path,
//! the source location and the `#[ignore]` and `#[should_panic]` attributes it
//! was written with, and a dropped test leaves no item behind.
//!
//! [`macro@unit_fixture`] hands an item that only its module's own tests use
//! to the same `unit_test!` behind the marker `@fixture`. The root macro that
//! keeps the module's tests keeps the item as it was written, and a root that
//! drops those tests drops the item with them, ahead of parsing.

use proc_macro::{Delimiter, Group, Ident, Punct, Spacing, Span, TokenStream, TokenTree};

/// Replaces `#[test] ITEM` with `unit_test! { ITEM }`.
///
/// `unit_test` carries the attribute's call site, so the compiler resolves it
/// as if the module had written the call there: to the nearest `unit_test!`
/// defined above the function in its module or in an enclosing one. A crate
/// whose root brings the attribute in and defines no such macro fails to
/// compile at its first test.
#[proc_macro_attribute]
pub fn test(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    let site = Span::call_site();
    [
        TokenTree::Ident(Ident::new("unit_test", site)),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Brace, item)),
    ]
    .into_iter()
    .collect()
}

/// Replaces `#[unit_fixture] ITEM` with `unit_test! { @fixture ITEM }`.
///
/// A fixture goes where its module's tests go: the root macro that keeps
/// those tests keeps the item as it stands, and every other root drops it
/// ahead of parsing, as it drops the tests. The item is one that only tests
/// of that root's target use, so a root that drops it holds no use of it.
#[proc_macro_attribute]
pub fn unit_fixture(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    let site = Span::call_site();
    let mut marked: TokenStream = [
        TokenTree::Punct(Punct::new('@', Spacing::Alone)),
        TokenTree::Ident(Ident::new("fixture", site)),
    ]
    .into_iter()
    .collect();
    marked.extend(item);
    [
        TokenTree::Ident(Ident::new("unit_test", site)),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Brace, marked)),
    ]
    .into_iter()
    .collect()
}
