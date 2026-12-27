//! The module's functions and constants beside the ones they repeat: those of the kind `io2`'s driver, and those of the two forms of `cell_form.rs`.

use super::super::cell::exercise::OWNER_LOCK;
use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};

const COMPILED: &str = include_str!("cell_form.rs");
const START: &str = include_str!("cell_form.start.rs");
const DRIVER: &str = include_str!("../io2/characterize.rs");
const MEASURE: &str = include_str!("../io2/measure.rs");

/// The calls that the kind's files make by another path than this module's, each with its form here.
const CALLS: [(&str, &str); 5] = [
    ("Reader::refused", "cell_form::refused"),
    (
        "Reader::misplaced(state, Some(error.kind()))",
        "cell_form::misplaced(state, error.kind())",
    ),
    ("fitted(bytes, size)", "cell_form::fitted(bytes, size)"),
    ("super::cell_form::serial_shown", "cell_form::serial_shown"),
    ("super::measure::held_apart", "held_apart"),
];

/// `text` with one spacing of its tokens and no comment.
fn tokens(text: &str) -> String {
    let tokens: proc_macro2::TokenStream = text.parse().expect("the text tokenizes");
    tokens.to_string()
}

/// Each function of `source` with the tokens of its signature and its body, and each constant with those of its type and its value. A function of an inherent impl stands under its type's name and its own. An attribute and a visibility are left out, and so is an item of another kind: an import, a type, a static, a macro and an impl of a trait.
fn items(source: &str) -> Vec<(String, String)> {
    use syn::spanned::Spanned;
    let file = syn::parse_file(source).expect("the source parses");
    let text = |span: proc_macro2::Span| tokens(&source[span.byte_range()]);
    let function = |signature: &syn::Signature, block: &syn::Block| {
        let signature = signature_tokens(&source[signature.span().byte_range()]);
        let block = text(block.brace_token.span.join());
        format!("{} {block}", signature.expect("a signature"))
    };
    let mut found = Vec::new();
    for item in &file.items {
        match item {
            syn::Item::Fn(item) => {
                found.push((item.sig.ident.to_string(), function(&item.sig, &item.block)));
            }
            syn::Item::Const(item) => {
                let (of, value) = (text(item.ty.span()), text(item.expr.span()));
                found.push((item.ident.to_string(), format!("{of} = {value}")));
            }
            syn::Item::Impl(item) if item.trait_.is_none() => {
                let of = text(item.self_ty.span());
                for item in &item.items {
                    if let syn::ImplItem::Fn(item) = item {
                        let name = format!("{of}::{}", item.sig.ident);
                        found.push((name, function(&item.sig, &item.block)));
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The names of `own`'s functions and constants that no one item of `sealed` equals by name and tokens, but for [`CALLS`].
fn departures(own: &str, sealed: &[&str]) -> Vec<String> {
    let mut sealed: Vec<_> = sealed.iter().flat_map(|source| items(source)).collect();
    for (_, text) in &mut sealed {
        for (from, to) in CALLS {
            *text = text.replace(&tokens(from), &tokens(to));
        }
    }
    let own = items(own);
    assert!(!own.is_empty(), "premise: the file holds a function");
    let departed = |(name, text): &(String, String)| {
        let named: Vec<_> = sealed.iter().filter(|(held, _)| held == name).collect();
        !matches!(named[..], [(_, held)] if held == text)
    };
    own.into_iter()
        .filter(departed)
        .map(|(name, _)| name)
        .collect()
}

/// Each function and constant of the driver's files equals, token for token, the one of the same name in the kind `io2`'s driver or its measure as this tree holds them, but for the listed calls: the copy refuses what that driver refuses, in its order and its words. The files are those that the module's root declares beside `cell_form` and the cases. The one name that the copy imports where the measure states it, the lock's, has the measure's value. As controls, a parameter of another type, a function of another name and a changed comparison are each found.
#[test]
fn each_function_of_the_driver_is_the_io2_kind_s_but_for_the_listed_calls() {
    let (admission, held) = (include_str!("admission.rs"), include_str!("held.rs"));
    let files = [
        ("admission.rs", admission, &[DRIVER][..]),
        ("fio.rs", include_str!("fio.rs"), &[DRIVER]),
        ("held.rs", held, &[DRIVER, MEASURE]),
        ("node.rs", include_str!("node.rs"), &[DRIVER]),
        (
            "reserved.rs",
            include_str!("reserved.rs"),
            &[DRIVER, MEASURE],
        ),
        ("sums.rs", include_str!("sums.rs"), &[DRIVER]),
    ];
    let root = syn::parse_file(include_str!("mod.rs")).expect("the root parses");
    let declared = root.items.iter().filter_map(|item| match item {
        syn::Item::Mod(item) => Some(format!("{}.rs", item.ident)),
        _ => None,
    });
    let driver: Vec<String> = declared
        .filter(|file| file != "cell_form.rs" && !file.ends_with("_tests.rs"))
        .collect();
    assert_eq!(driver, files.map(|(file, ..)| file), "the driver's files");
    for (file, own, sealed) in files {
        assert_eq!(departures(own, sealed), Vec::<String>::new(), "{file}");
    }
    let lock = items(&format!("const OWNER_LOCK: &str = {OWNER_LOCK:?};"));
    assert!(items(MEASURE).contains(&lock[0]), "{lock:?}");
    for (own, sealed, from, to, name) in [
        (
            held,
            &[DRIVER, MEASURE][..],
            "owner: u32)",
            "owner: u64)",
            "held_admitted",
        ),
        (
            held,
            &[DRIVER, MEASURE],
            "fn held_apart(",
            "fn held_aside(",
            "held_aside",
        ),
        (
            admission,
            &[DRIVER],
            "> timed_s",
            ">= timed_s",
            "limit_admitted",
        ),
    ] {
        let changed = own.replacen(from, to, 1);
        assert_eq!(departures(&changed, sealed), [name], "{to}");
    }
}

/// The two forms hold the same functions with the same signatures, and the serial's read has the signature of the kind `io2`'s. No build of this tree compiles the start form, so its read of the serial is held, body and all, to the one of the kind `io2`'s start form. The start form names none of the four cell items that the start commit's cell lacks. As controls, a start form with a function commented out or doubled differs from the compiled one, and a read over an unwritten record differs from the kind's.
#[test]
fn the_two_forms_of_the_cell_s_calls_hold_the_same_functions_with_the_same_signatures() {
    let forms = [COMPILED, START];
    let [compiled, start] = forms.map(|form| form_functions(form).unwrap());
    assert_eq!(compiled, start);
    let names: Vec<&str> = start.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["refused", "misplaced", "fitted", "serial_shown"]);
    let kinds = form_functions(include_str!("../io2/cell_form.rs")).unwrap();
    assert!(kinds.contains(&start[3]), "{:?}", start[3]);
    for lacked in [
        "Reader::refused",
        "Reader::misplaced",
        "measure::fitted",
        "shown_identity",
    ] {
        assert!(!START.contains(lacked), "the start form names {lacked}");
    }
    for changed in [block_commented(START, "fitted"), doubled(START, "fitted")] {
        assert_ne!(form_functions(&changed).unwrap(), compiled, "a control");
    }
    let read = |form: &str| {
        let mut held = items(form).into_iter();
        (held.find(|(name, _)| name == "serial_shown")).expect("the serial's read")
    };
    let kind = read(include_str!("../io2/cell_form.start.rs"));
    assert_eq!(read(START), kind);
    let unwritten = START.replacen("::zeroed()", "::uninit()", 1);
    assert_ne!(read(&unwritten), kind, "a control");
}
