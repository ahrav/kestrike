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
