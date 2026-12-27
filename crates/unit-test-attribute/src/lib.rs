//! The `#[test]` attribute of a crate whose unit tests build as several test
//! targets from one module tree.
//!
//! A crate root that declares `#[macro_use] extern crate unit_test_attribute;`
//! puts [`macro@test`] ahead of the standard library's `#[test]` in every
//! module below it: a name of the `macro_use` prelude shadows the same name of
//! the standard library prelude. The attribute hands the function it
//! annotates, with the function's other attributes, to the `unit_test!` macro
//! in scope where the function stands, and that macro and the root macro it
//! names decide whether the target being compiled keeps the test.
//!
//! The attribute decides one thing itself, and only in a build whose
//! environment sets `KESTRIKE_UNIT_TESTS`: it hands on the tests of the
//! source files the variable names and drops every other test ahead of
//! `unit_test!`, so a build for one module's tests compiles those tests alone
//! beside the tree. With the variable unset or empty the attribute hands on
//! every test.
//!
//! The attribute owns two invariants:
//!
//! - The tokens of a function it hands on reach `unit_test!` unchanged and in
//!   order. A kept test therefore has the path, the source location and the
//!   `#[ignore]` and `#[should_panic]` attributes it was written with, and a
//!   dropped test leaves no item behind.
//! - Every build that expands the attribute names `KESTRIKE_UNIT_TESTS` to
//!   the compiler as an environment dependency of the crate being compiled,
//!   so Cargo builds the target again when the variable's value changes, a
//!   change from unset or to unset included, and no target built under one
//!   selection runs as another's.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use proc_macro::{Delimiter, Group, Ident, Punct, Spacing, Span, TokenStream, TokenTree};

/// The environment variable that selects the tests a build keeps: path
/// prefixes separated by commas. A test is handed on where the path of the
/// file that holds its `#[test]`, as Cargo names the file to the compiler,
/// starts with one of them: for a workspace member that path is relative to
/// the workspace's root, as `crates/kestrike/src/host/plan_tests.rs`. A value
/// that matches no file drops every test.
const SELECTION: &str = "KESTRIKE_UNIT_TESTS";

/// What the build's environment selects.
enum Selection {
    /// The variable is unset or empty: every test is handed on.
    Every,
    /// The tests of the files under these prefixes are handed on.
    Under(Vec<String>),
    /// The variable holds bytes that are no UTF-8 text, which no path of a
    /// source file is compared with.
    Unreadable,
}

/// The selection of this build, read from the environment once.
fn selection() -> &'static Selection {
    static READ: OnceLock<Selection> = OnceLock::new();
    READ.get_or_init(|| match std::env::var_os(SELECTION) {
        None => Selection::Every,
        Some(value) => match value.into_string() {
            Err(_) => Selection::Unreadable,
            Ok(text) => {
                let prefixes: Vec<String> = text
                    .split(',')
                    .filter(|prefix| !prefix.is_empty())
                    .map(str::to_owned)
                    .collect();
                if prefixes.is_empty() {
                    Selection::Every
                } else {
                    Selection::Under(prefixes)
                }
            }
        },
    })
}

/// Whether this build has named [`SELECTION`] to the compiler, which one item
/// does for the whole crate.
static NAMED: AtomicBool = AtomicBool::new(false);

/// An unnamed constant whose `option_env!` makes the compiler record
/// [`SELECTION`] as an environment dependency of the crate being compiled, on
/// the first call of a build, and nothing on a later call.
fn dependency() -> TokenStream {
    if NAMED.swap(true, Ordering::Relaxed) {
        return TokenStream::new();
    }
    let item =
        format!("const _: ::core::option::Option<&str> = ::core::option_env!({SELECTION:?});");
    item.parse().expect("the item is Rust source")
}

/// Whether the selection hands on the test whose `#[test]` stands at `site`.
fn selected(prefixes: &[String], site: Span) -> bool {
    let file = site.file();
    prefixes
        .iter()
        .any(|prefix| file.starts_with(prefix.as_str()))
}

/// Replaces `#[test] ITEM` with `unit_test! { ITEM }`, or with nothing where
/// `KESTRIKE_UNIT_TESTS` names other files than the item's.
///
/// `unit_test` carries the attribute's call site, so the compiler resolves it
/// as if the module had written the call there: to the nearest `unit_test!`
/// defined above the function in its module or in an enclosing one. A crate
/// whose root brings the attribute in and defines no such macro fails to
/// compile at its first test.
///
/// A `KESTRIKE_UNIT_TESTS` that is no UTF-8 text fails the build at each
/// test.
#[proc_macro_attribute]
pub fn test(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    let site = Span::call_site();
    let mut output = dependency();
    match selection() {
        Selection::Every => {}
        Selection::Under(prefixes) if selected(prefixes, site) => {}
        Selection::Under(_) => return output,
        Selection::Unreadable => {
            let refusal = format!(
                "::core::compile_error!(\"{SELECTION} holds bytes that are no UTF-8 text\");"
            );
            output.extend(
                refusal
                    .parse::<TokenStream>()
                    .expect("the item is Rust source"),
            );
            return output;
        }
    }
    output.extend([
        TokenTree::Ident(Ident::new("unit_test", site)),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Brace, item)),
    ]);
    output
}
