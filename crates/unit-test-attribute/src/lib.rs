//! The `#[test]` attribute of a crate whose unit tests build as several test
//! targets from one module tree, and the attribute that keeps a test module
//! out of the targets that use none of it.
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
//! [`macro@left_out_of`] stands on a test module's `mod` line and names the
//! targets that leave the module out. It owns one invariant as well: a build
//! it does not name receives the module's tokens unchanged.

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

/// Drops the module it annotates where the crate being compiled is one the
/// arguments name, and hands the module on unchanged in every other build.
///
/// Each test target of the crate compiles the whole module tree and keeps the
/// unit tests of its own modules alone, so it also compiles the support of
/// every other target's tests: their fixtures and the items of their test
/// modules other than the tests. A test module that holds no test a target
/// keeps, and nothing that target's kept tests use, names the target here,
/// as `#[unit_test_attribute::left_out_of(storage_unit)] mod put_tests;`
/// does, and that target's compiler then never loads the module's file.
///
/// The crate being compiled is the one `CARGO_CRATE_NAME` names, which Cargo
/// sets for each compiler it starts: a test target's own name, and the
/// package's name for the library's test target. A compiler started without
/// the variable keeps the module, so a build outside Cargo compiles every
/// module. The attribute stands behind the
/// module's `cfg(test)`: a build without `test` drops the module ahead of the
/// attribute and never resolves this crate, which is a dev-dependency.
#[proc_macro_attribute]
pub fn left_out_of(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let Ok(built) = std::env::var("CARGO_CRATE_NAME") else {
        return item;
    };
    let named = arguments
        .into_iter()
        .any(|token| matches!(&token, TokenTree::Ident(name) if name.to_string() == built));
    if named { TokenStream::new() } else { item }
}
