//! The module's functions and constants beside the ones they repeat: those of the kind `io2`'s driver, and those of the two forms of `cell_form.rs`.

use super::super::cell::exercise::OWNER_LOCK;
use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};

const COMPILED: &str = include_str!("cell_form.rs");
const START: &str = include_str!("cell_form.start.rs");
const DRIVER: &str = include_str!("../io2/characterize.rs");
const MEASURE: &str = include_str!("../io2/measure.rs");
const KIND_START: &str = include_str!("../io2/cell_form.start.rs");

/// The calls that the kind's files make by another path than this module's, each with its form here.
const CALLS: [(&str, &str); 5] = [
    ("Reader::refused", "cell_form::refused"),
    (
        "Reader::misplaced(state, Some(error.kind()))",
        "cell_form::misplaced(state, error.kind())",
    ),
    ("fitted(bytes, size)", "cell_form::fitted(bytes, size)"),
    ("super::cell_form::serial_shown", "serial_shown"),
    ("super::measure::held_apart", "held_apart"),
];

/// The places where the copy departs from the kind's driver to cure a fault of it, each with the kind's text and the text here. The kind's driver keeps them while its files are sealed.
const CURED: [(&str, &str); 11] = [
    // The root of an attribute is a directory, and the attribute is opened for data only behind a read of its type and its mount.
    (
        "let root = File::open(sys).ok()?;",
        "let mut options = std::fs::OpenOptions::new(); let root = options.read(true).custom_flags(libc::O_DIRECTORY); let root = root.open(sys).ok()?;",
    ),
    (
        "let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK; let mut options = std::fs::OpenOptions::new(); let file = options.read(true).custom_flags(flags).open(path).ok()?; if !file.metadata().ok()?.is_file() || mount(&file)?.0 != base { return None; }",
        "let on_base = |pin: &File| mount(pin).is_some_and(|(id, _)| id == base); let file = regular_opened(path, libc::O_NOFOLLOW, on_base)?;",
    ),
    // The owner lock's acquisition can remove or move an input, so more entries than its file are compared ahead of it.
    (
        r#"use std::os::unix::fs::MetadataExt; let named = match std::fs::symlink_metadata(held.join(OWNER_LOCK)) {
            Ok(entry) => std::collections::HashSet::from([(entry.dev(), entry.ino())]),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => return Some("KESTRIKE_CELL_STATE"),
        };"#,
        r#"let Ok(named) = acquired_numbers(held) else { return Some("KESTRIKE_CELL_STATE"); };"#,
    ),
    (
        r#""a path that the check reads to an entry other than the owner lock's file in the state directory""#,
        r#""a path that the check reads to an entry apart from the owner lock's file and from each entry of the state directory that the lock's acquisition can remove or move""#,
    ),
    // The probed volume is held to the serial that the caller names.
    (
        "volume_admitted((device.step, device.size), inputs.bytes)?;",
        "serial_admitted(var, &device.serial)?; volume_admitted((device.step, device.size), inputs.bytes)?;",
    ),
    // The program is opened for data only behind a read of its type.
    (
        "let opened = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path); let file = opened.ok()?;",
        "let file = regular_opened(path, 0, |_| true)?;",
    ),
    // The run starts fio's program as root, so no other account may own it or write it.
    (
        "if !meta.is_file() || meta.mode() & 0o111 == 0 || meta.len() > FIO_BYTES",
        "let caller = unsafe { libc::geteuid() }; let supplied = cell_form::supplied(meta.uid(), meta.mode(), caller); if !meta.is_file() || meta.mode() & 0o111 == 0 || !supplied || meta.len() > FIO_BYTES",
    ),
    (
        r#""a regular file with an execute bit of at most {FIO_BYTES} bytes that the command reads""#,
        r#""a regular file with an execute bit of at most {FIO_BYTES} bytes that root or the command's user owns, that neither its group nor others can write and that the command reads""#,
    ),
    // The node's type and number are read with no open for data, which could wait on the device under both locks.
    (
        "libc::O_NOFOLLOW | libc::O_NONBLOCK; let mut options = std::fs::OpenOptions::new(); let opened",
        "libc::O_PATH | libc::O_NOFOLLOW; let mut options = std::fs::OpenOptions::new(); let opened",
    ),
    // The number's attribute is read as the serial's is, over zeroed records and with the root held open.
    (
        r#"shown_attribute(sys, &sys.join("block").join(namespace).join("dev"))"#,
        r#"serial_shown(sys, &sys.join("block").join(namespace).join("dev"))"#,
    ),
    (
        "named.as_deref() == Some(number.as_str())",
        "named.as_deref().map(str::trim) == Some(number.as_str())",
    ),
];

/// The functions that the cures add, which the kind's driver has none of.
const ADDED: [&str; 4] = [
    "serial_admitted",
    "swept",
    "acquired_numbers",
    "regular_opened",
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

/// The names of `own`'s functions and constants that no one item of `sealed` equals by name and tokens, but for [`CALLS`], [`CURED`] and [`ADDED`].
fn departures(own: &str, sealed: &[&str]) -> Vec<String> {
    let mut sealed: Vec<_> = sealed.iter().flat_map(|source| items(source)).collect();
    for (_, text) in &mut sealed {
        for (from, to) in CALLS.iter().chain(&CURED) {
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
        .filter(|name| !ADDED.contains(&name.as_str()))
        .collect()
}

/// Each function and constant of the driver's files equals, token for token, the one of the same name in the kind `io2`'s driver or its measure as this tree holds them, but for the listed calls and the listed cures: elsewhere the copy refuses what that driver refuses, in its order and its words. The read of an attribute equals the one of the kind's start form. The files are those that the module's root declares beside `cell_form` and the cases. The one name that the copy imports where the measure states it, the lock's, has the measure's value. The start form's rule on the supplier of a program is the cell's. As controls, a parameter of another type, a function of another name, a changed comparison and an attribute's read over an unwritten record are each found.
#[test]
fn each_function_of_the_driver_is_the_io2_kind_s_but_for_the_listed_calls() {
    let (admission, held) = (include_str!("admission.rs"), include_str!("held.rs"));
    let node = include_str!("node.rs");
    let files = [
        ("admission.rs", admission, &[DRIVER][..]),
        ("fio.rs", include_str!("fio.rs"), &[DRIVER]),
        ("held.rs", held, &[DRIVER, MEASURE]),
        ("node.rs", node, &[DRIVER, KIND_START]),
        ("pinned.rs", include_str!("pinned.rs"), &[]),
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
    let rule = |source: &str| {
        let mut found = items(source).into_iter();
        (found.find(|(name, _)| name == "supplied")).expect("the rule")
    };
    assert_eq!(rule(START), rule(include_str!("../cell/tools.rs")));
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
        (
            node,
            &[DRIVER, KIND_START],
            "::zeroed()",
            "::uninit()",
            "serial_shown",
        ),
    ] {
        let changed = own.replacen(from, to, 1);
        assert_eq!(departures(&changed, sealed), [name], "{to}");
    }
}

/// The two forms hold the same functions with the same signatures. The start form names none of the four items that the start commit lacks. As controls, a start form with a function commented out or doubled differs from the compiled one.
#[test]
fn the_two_forms_of_the_cell_s_calls_hold_the_same_functions_with_the_same_signatures() {
    let forms = [COMPILED, START];
    let [compiled, start] = forms.map(|form| form_functions(form).unwrap());
    assert_eq!(compiled, start);
    let names: Vec<&str> = start.iter().map(|(name, _)| name.as_str()).collect();
    let held = ["refused", "misplaced", "fitted", "supplied"];
    assert_eq!(names, held);
    for lacked in [
        "Reader::refused",
        "Reader::misplaced",
        "measure::fitted",
        "tools::supplied",
    ] {
        assert!(!START.contains(lacked), "the start form names {lacked}");
    }
    for changed in [block_commented(START, "fitted"), doubled(START, "fitted")] {
        assert_ne!(form_functions(&changed).unwrap(), compiled, "a control");
    }
}
