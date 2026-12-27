//! The module's functions beside the ones they state again: those of the kind `io2`'s driver, by name and signature, and those of the two forms of `cell_form.rs`.

use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};

const COMPILED: &str = include_str!("cell_form.rs");
const START: &str = include_str!("cell_form.start.rs");

/// Each function of `source` with its signature's tokens, in order: a top-level one by its name and one of an inherent impl by its type's name and its own.
fn functions(source: &str) -> Vec<(String, String)> {
    use syn::spanned::Spanned;
    let file = syn::parse_file(source).expect("the source parses");
    let signed = |name: String, signature: &syn::Signature| {
        let text = &source[signature.span().byte_range()];
        (name, signature_tokens(text).expect("a signature"))
    };
    let mut found = Vec::new();
    for item in &file.items {
        match item {
            syn::Item::Fn(item) => found.push(signed(item.sig.ident.to_string(), &item.sig)),
            syn::Item::Impl(item) if item.trait_.is_none() => {
                let syn::Type::Path(of) = &*item.self_ty else {
                    panic!("an impl of another form than a named type's");
                };
                let of = &of.path.segments.last().expect("a type's name").ident;
                for item in &item.items {
                    if let syn::ImplItem::Fn(item) = item {
                        found.push(signed(format!("{of}::{}", item.sig.ident), &item.sig));
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// The functions of `own` that `sealed` does not hold once under the same name with the same signature.
fn departures(own: &str, sealed: &[&str]) -> Vec<String> {
    let sealed: Vec<_> = sealed.iter().flat_map(|source| functions(source)).collect();
    let own = functions(own);
    assert!(!own.is_empty(), "premise: the file holds a function");
    let departed = |(name, signature): &(String, String)| {
        let named: Vec<_> = sealed.iter().filter(|(held, _)| held == name).collect();
        !matches!(named[..], [(_, held)] if held == signature)
    };
    own.into_iter()
        .filter(departed)
        .map(|(name, _)| name)
        .collect()
}

/// Each function of the driver's files stands in the kind `io2`'s driver or its measure under the same name with the same signature. As controls, a parameter of another type and a function of another name are each found.
#[test]
fn each_function_of_the_driver_holds_the_name_and_the_signature_of_the_io2_kinds() {
    const DRIVER: &str = include_str!("../io2/characterize.rs");
    const MEASURE: &str = include_str!("../io2/measure.rs");
    let held = include_str!("held.rs");
    for (file, own, sealed) in [
        ("admission.rs", include_str!("admission.rs"), &[DRIVER][..]),
        ("fio.rs", include_str!("fio.rs"), &[DRIVER]),
        ("held.rs", held, &[DRIVER, MEASURE]),
        ("node.rs", include_str!("node.rs"), &[DRIVER]),
        ("reserved.rs", include_str!("reserved.rs"), &[MEASURE]),
        ("sums.rs", include_str!("sums.rs"), &[DRIVER]),
    ] {
        assert_eq!(departures(own, sealed), Vec::<String>::new(), "{file}");
    }
    for (from, to, name) in [
        (
            "fn held_admitted(held: &Path, owner: u32)",
            "fn held_admitted(held: &Path, owner: u64)",
            "held_admitted",
        ),
        ("fn held_apart(", "fn held_aside(", "held_aside"),
    ] {
        let changed = held.replacen(from, to, 1);
        assert_eq!(departures(&changed, &[DRIVER, MEASURE]), [name], "{to}");
    }
}

/// The two forms hold the same functions with the same signatures, and the serial's read has the signature of the kind `io2`'s. The start form names none of the four cell items that the start commit's cell lacks. As controls, a start form with a function commented out or doubled differs from the compiled one.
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
}
