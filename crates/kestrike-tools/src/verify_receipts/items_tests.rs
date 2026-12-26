//! The index groups items by kind and NFC name. Groups follow their first occurrence, and items
//! within each group follow source order. A scope directly declares the items outside its nested
//! blocks.

use super::items::{Items, Kind};
use super::views::rust_views;
use crate::text::Text;

fn items(source: &str) -> Items {
    let views = rust_views(source, &Text::from("items.rs"), false).unwrap();
    Items::new(views.masked())
}

#[test]
fn each_item_is_indexed_by_kind_and_nfc_name_in_source_order() {
    let source = "\
#[test]

#[cfg(any(a, feature = \"[b]\"))]
pub(crate) async fn caf\u{e9}() {}
mod file;
    pub mod r#mod {
fn cafe\u{301}<T>() {}
// fn hidden() {}
const A: &str = \"fn quoted() {}\";
fn
  split
  () {}
unsafe fn skipped() {}
";
    let items = items(source);
    let at = |needle: &str| source.find(needle).unwrap();
    let index: Vec<_> = items
        .index()
        .map(|(kind, name, found)| {
            let starts: Vec<_> = found.iter().map(|item| item.span().start).collect();
            (kind, name, starts)
        })
        .collect();
    assert_eq!(
        index,
        [
            (Kind::Fn, "caf\u{e9}", vec![0, at("fn cafe\u{301}")]),
            (Kind::Mod, "file", vec![at("mod file")]),
            (Kind::Mod, "r#mod", vec![at("    pub mod")]),
            (Kind::Fn, "split", vec![at("fn\n")]),
        ]
    );
    let first = &items.named(Kind::Fn, "cafe\u{301}")[0];
    assert_eq!(first.attributes(), 0..at("pub(crate)"));
    assert_eq!(&source[first.name()], "caf\u{e9}");
    assert_eq!(first.span().end, at("() {}"));
    assert!(first.ending().is_empty());
    let ending = |kind, name| &source[items.named(kind, name)[0].ending()];
    assert_eq!(ending(Kind::Mod, "file"), ";");
    assert_eq!(ending(Kind::Mod, "r#mod"), "{");
    assert!(items.named(Kind::Mod, "mod").is_empty());
    assert!(items.named(Kind::Fn, "file").is_empty());
}

#[test]
fn a_block_no_brace_closes_runs_to_the_code_s_end() {
    let source = "}\nmod a {\n    mod b { fn c() { {} }\n}\nmod d;\n";
    let items = items(source);
    let at = |needle: &str| source.find(needle).unwrap();
    let end = source.len();
    assert_eq!(
        items.inline_modules(),
        [at("mod a")..end, at("    mod b")..at("\nmod d")]
    );
    assert_eq!(
        items.brace_blocks(),
        [
            at("{\n")..end,
            at("{ fn c")..at("\nmod d"),
            at("{ {}")..at("\n}"),
            at("{}")..at(" }\n}"),
        ]
    );
}

#[test]
fn an_unbuilt_scope_declares_nothing() {
    let source = "#!/usr/bin/env run\n#![allow(a)] # ! [ cfg ( any ( ) ) ]\nfn a() {}\nmod b {\n    #![cfg(false)]\n    fn c() {}\n}\nmod d { #![cfg_attr(x, cfg(false))]\nfn e() {}\n}\n";
    let items = items(source);
    let at = |needle: &str| source.find(needle).unwrap();
    let whole = 0..source.len();
    let brackets = items.scope_opening(&whole);
    assert_eq!(
        brackets,
        [at("[allow")..at(" # !"), at("[ cfg")..at("\nfn a")]
    );
    assert!(items.unbuilt_scope(&whole));
    assert!(
        items
            .direct_matches(&whole, Kind::Fn, "a", false)
            .is_empty()
    );
    let block = at("{\n    #![cfg(false)]")..at("\nmod d");
    assert!(items.unbuilt_scope(&block));
    assert!(
        items
            .direct_matches(&block, Kind::Fn, "c", false)
            .is_empty()
    );
    let conditional = at("{ #![cfg_attr")..source.len() - 1;
    assert!(!items.unbuilt_scope(&conditional));
    assert_eq!(
        items
            .direct_matches(&conditional, Kind::Fn, "e", false)
            .len(),
        1
    );
    let inside = at("fn a")..source.len();
    assert!(items.scope_opening(&inside).is_empty());
    let past = at("#![allow")..at("#![allow") - 1;
    assert!(items.scope_opening(&past).is_empty());
    let short = items.scope_opening(&(0..at(" # !")));
    assert_eq!(short.len(), 1);
    assert_eq!(short[0], at("[allow")..at(" # !"));
    let attribute = Items::new("#![cfg(any())]\nfn a() {}\n");
    assert!(attribute.unbuilt_scope(&(0..24)));
}

#[test]
fn an_item_is_direct_outside_nested_blocks() {
    let source = "\
fn a() {}
macro! {
    fn a() {}
    mod m {}
}
mod m {
    fn a() {}
    #[cfg(any())]
    fn a() {}
}
#[cfg( false )]
mod m;
mod m { fn b() {} }
";
    let items = items(source);
    let at = |needle: &str| source.find(needle).unwrap();
    let whole = 0..source.len();
    let starts = |scope, kind, name, unbuilt| -> Vec<usize> {
        items
            .direct_matches(scope, kind, name, unbuilt)
            .iter()
            .map(|item| item.span().start)
            .collect()
    };
    assert_eq!(starts(&whole, Kind::Fn, "a", false), [0, at("    fn a")]);
    assert!(starts(&whole, Kind::Fn, "a", true).is_empty());
    let first = at("mod m {\n    fn a");
    let last = at("mod m { fn b");
    assert_eq!(starts(&whole, Kind::Mod, "m", false), [first, last]);
    assert_eq!(
        starts(&whole, Kind::Mod, "m", true),
        [at("#[cfg( false )]")]
    );
    let body = at("{\n    fn a() {}\n    #[cfg")..at("\n#[cfg( false )]");
    let inner = at("    fn a() {}\n    #[cfg");
    assert_eq!(starts(&body, Kind::Fn, "a", false), [inner]);
    assert_eq!(
        starts(&body, Kind::Fn, "a", true),
        [at("    #[cfg(any())]")]
    );
    let module = first..body.end;
    assert_eq!(starts(&module, Kind::Fn, "a", false), [inner]);
    assert!(starts(&(0..first), Kind::Fn, "b", false).is_empty());
}

#[test]
fn an_item_is_unbuilt_under_a_direct_cfg_alone() {
    let source = "\
#[doc = stringify!(#[cfg(any())])]
mod quoted;
#[doc = stringify!(#[cfg(false)])] #[test]
fn quoted() {}
#[doc = \"a\"] #[cfg( any ( ) )]
mod direct;
#[cfg(false)]
fn direct() {}
";
    let items = items(source);
    let unbuilt = |kind, name| -> Vec<bool> {
        let found = items.named(kind, name).iter();
        found.map(|item| item.unbuilt()).collect()
    };
    assert_eq!(unbuilt(Kind::Mod, "quoted"), [false]);
    assert_eq!(unbuilt(Kind::Fn, "quoted"), [false]);
    assert_eq!(unbuilt(Kind::Mod, "direct"), [true]);
    assert_eq!(unbuilt(Kind::Fn, "direct"), [true]);
}
