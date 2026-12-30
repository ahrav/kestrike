//! The module's functions and constants beside the ones they repeat: those of the kind `io2`'s driver, and those of the two forms of `cell_form.rs`.

use super::super::cell::exercise::OWNER_LOCK;
use super::super::io2::tenure_tests::{block_commented, doubled, form_functions, signature_tokens};

const COMPILED: &str = include_str!("cell_form.rs");
const START: &str = include_str!("cell_form.start.rs");
const DRIVER: &str = include_str!("../io2/characterize.rs");
const MEASURE: &str = include_str!("../io2/measure.rs");
const KIND_START: &str = include_str!("../io2/cell_form.start.rs");
const CELL: &str = include_str!("../cell/measure.rs");

/// The calls that the kind's files make by another path than this module's, each with its form here.
const CALLS: [(&str, &str); 4] = [
    (
        "unresolved(state, error.kind())",
        "cell_form::misplaced(state, error.kind())",
    ),
    ("fitted(bytes, size)", "cell_form::fitted(bytes, size)"),
    ("super::cell_form::serial_shown", "serial_shown"),
    ("super::measure::held_apart", "held_apart"),
];

/// The places where the copy departs from the kind's driver to cure a fault of it, each with the kind's text and the text here. The kind's driver keeps them while its files are sealed.
const CURED: [(&str, &str); 12] = [
    // The volume is read by this module's probe, which reads the serial as the node's check does and holds the volume to the serial that the caller names, by the driver's one read of it. `PROBED` lists where it departs from the cell's.
    (
        r#"let read = unmarked(binder.host(), |lock| { device(serial.as_deref(), &inputs, &binder, lock) }); let device = read(&lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))?; volume_admitted((device.step, device.size), inputs.bytes)?;"#,
        "let named = serial.as_deref().map(OsStr::new); let device = probed(&inputs.base(), named, &binder, &lock)?;",
    ),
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
    // The stop mark is opened for data, under both locks, only behind a read of its type.
    (
        "marked(&binding::held_state(lock), &boot)?;",
        r#"let held = binding::held_state(lock);
        let mark = std::fs::symlink_metadata(held.join("cell-unstopped"));
        if mark.is_ok_and(|mark| !mark.is_file()) {
            return Err("cell-unstopped: an entry that is no regular file".to_owned());
        }
        marked(&held, &boot)?;"#,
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

/// The places where the module's probe departs from the cell's, `device_by` of `cell/measure.rs`, each with the cell's text and the text here.
const PROBED: [(&str, &str); 6] = [
    // `probed` compares the serial behind the probe and reads the stop mark ahead of it, so the probe is handed neither.
    (
        "inputs: &Base, admitted: Option<&str>, kind",
        "inputs: &Base, kind",
    ),
    (
        "lock: &OwnerLock, read: impl FnOnce(&Path, &str) -> Result<(), String>",
        "lock: &OwnerLock",
    ),
    (
        r#"let same = |serial: &str| match admitted {
            Some(admitted) if admitted != serial => Err(format!(
                "the volume's serial reads {serial:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
            )),
            _ => Ok(()),
        };
        let host = kind.host();"#,
        "let host = kind.host();",
    ),
    // The read of a record refuses an entry at the discarded record's name where no record stands. Any record that stands refuses the run.
    (
        r#"let state = match inputs.launch {
            Some(_) => inputs.state.clone(),
            None => binding::held_state(lock),
        };
        read(&state, &boot)?;
        binding::discard_vacant(lock).map_err(|refused| format!("the mappings file: {refused}"))?;
        let held = kind.held"#,
        "let held = kind.held",
    ),
    // A binding of this boot is refused by its step, so nothing of sysfs is read for it.
    (
        r#"same(nvme.serial())?;
        if let Err(error) = shown_directory(host.sys(), &host.sys().join("block")) {
            return Err(format!("the block listing: {:?}", error.kind()));
        }
        match fs::symlink_metadata(&named) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "{namespace} is a live node beside the bound volume"
                ));
            }
            Err(error) => return Err(format!("{namespace}: {:?}", error.kind())),
        }
        if !host.on_vfio(nvme.bdf()) {
            return Err(format!(
                "the recorded controller {} is off vfio-pci beside the bound volume",
                nvme.bdf()
            ));
        }
        return Ok"#,
        "return Ok",
    ),
    // The serial is read as the node's check reads it, over zeroed records and with the root of sysfs held open.
    (
        r#"let serial = shown_attribute(host.sys(), &named.join("device/serial"));
        let serial = serial.ok_or("the serial is unreadable")?;
        same(&serial)?;"#,
        r#"let serial = serial_shown(host.sys(), &named.join("device/serial"));
        let serial = serial.ok_or("the serial is unreadable")?;"#,
    ),
];

/// The functions and the constant that the cures add, which the kind's driver has none of.
const ADDED: [&str; 6] = [
    "probed",
    "serial_admitted",
    "DISCARD",
    "swept",
    "acquired_numbers",
    "regular_opened",
];

/// The bind's own rule of the staged records that an acquisition of the owner lock sweeps, which `swept` states again.
const SWEEP: &str = r"
    const OWNER_RECORDS: [Family<'static>; 2] = [
        Mappings::FAMILY,
        Family {
            names: &authority_record,
            bound: crate::failover::record::RECORD_BYTES as u64,
            whole: &whole_authority,
        },
    ];
    fn authority_record(name: &[u8]) -> bool {
        let digest = [super::REFUSAL_PREFIX, super::UNCONFIRMED_PREFIX]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix.as_bytes()));
        name == super::AUTHORITY_NAME.as_bytes()
            || digest.is_some_and(|hex| {
                hex.len() == 64
                    && hex
                        .iter()
                        .all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    }
";

/// `text` with one spacing of its tokens and no comment.
fn tokens(text: &str) -> String {
    let tokens: proc_macro2::TokenStream = text.parse().expect("the text tokenizes");
    tokens.to_string()
}

/// Each function of `source` with the tokens of its signature and its body, and each constant with those of its type and its value, and each macro with those of its rules. A function of an inherent impl stands under its type's name and its own. An attribute and a visibility are left out, and so is an item of another kind: an import, a type, a static and an impl of a trait.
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
            syn::Item::Macro(syn::ItemMacro {
                ident: Some(name),
                mac,
                ..
            }) => found.push((name.to_string(), mac.tokens.to_string())),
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

/// The names of `own`'s functions, constants and macros that no one item of `sealed` equals by name and tokens, but for [`CALLS`], [`CURED`], [`PROBED`] and [`ADDED`].
fn departures(own: &str, sealed: &[&str]) -> Vec<String> {
    let mut sealed: Vec<_> = sealed.iter().flat_map(|source| items(source)).collect();
    for (from, to) in CALLS.iter().chain(&CURED).chain(&PROBED) {
        let (from, to) = (tokens(from), tokens(to));
        for (_, text) in &mut sealed {
            *text = text.replace(&from, &to);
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

/// Each function, constant and macro of the driver's files equals, token for token, the one of the same name in the kind `io2`'s driver or its measure as this tree holds them, but for the listed calls and the listed cures: elsewhere the copy refuses what that driver refuses, in its order and its words. The read of an attribute equals the one of the kind's start form, and the probe equals the cell's but for its own listed differences. The files and the three beside them are all that the module's root declares, each by a plain `mod` line. Each listed difference stands in the text it departs from, so none outlives the text that it was written for. The one name that the copy imports where the measure states it, the lock's, has the measure's value. The rule on the supplier of a program and the discarded record's name are the cell's, the start form's read of the named serial has the body of the measure's but for the path of its refusal, and the bind's rule of the records that the owner lock's acquisition sweeps is the one that `swept` was written from. As controls, a parameter of another type, a function of another name, a changed comparison and an attribute's read over an unwritten record are each found.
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
        ("probe.rs", include_str!("probe.rs"), &[CELL]),
        (
            "reserved.rs",
            include_str!("reserved.rs"),
            &[DRIVER, MEASURE],
        ),
        ("sums.rs", include_str!("sums.rs"), &[DRIVER]),
    ];
    let root = syn::parse_file(include_str!("mod.rs")).expect("the root parses");
    let declared: Vec<String> = (root.items.iter())
        .filter_map(|item| match item {
            syn::Item::Mod(item) => {
                let plain = item.attrs.is_empty() && item.content.is_none();
                assert!(plain, "{} is no plain `mod` line", item.ident);
                Some(format!("{}.rs", item.ident))
            }
            _ => None,
        })
        .collect();
    let mut held_files = files.map(|(file, ..)| file).to_vec();
    held_files.extend(["admission_tests.rs", "cell_form.rs", "forms_tests.rs"]);
    held_files.sort_unstable();
    assert_eq!(declared, held_files, "the root's files");
    let kind: Vec<_> = ([DRIVER, MEASURE, KIND_START].iter())
        .flat_map(|source| items(source))
        .collect();
    let cell = items(CELL);
    let rows = (CALLS.iter().chain(&CURED)).map(|row| (row, &kind));
    for ((from, _), texts) in rows.chain(PROBED.iter().map(|row| (row, &cell))) {
        let stands = |(_, text): &(String, String)| text.contains(&tokens(from));
        assert!(texts.iter().any(stands), "no text of its source: {from}");
    }
    for (file, own, sealed) in files {
        assert_eq!(departures(own, sealed), Vec::<String>::new(), "{file}");
    }
    let lock = items(&format!("const OWNER_LOCK: &str = {OWNER_LOCK:?};"));
    assert!(items(MEASURE).contains(&lock[0]), "{lock:?}");
    let named = |source: &str, name: &str| {
        let mut found = items(source).into_iter();
        (found.find(|(held, _)| held == name)).expect("the item")
    };
    let (tools, binding) = (
        include_str!("../cell/tools.rs"),
        include_str!("../cell/binding.rs"),
    );
    assert_eq!(named(START, "supplied"), named(tools, "supplied"));
    let body = |source: &str| {
        let (_, text) = named(source, "serial_named");
        text[text.find('{').expect("a body")..].to_owned()
    };
    // The kind's measure takes the refusal by its form's path, and the start form states its own.
    let (from, to) = (tokens("cell_form::refused"), tokens("refused"));
    let kind_s = body(MEASURE);
    assert!(kind_s.contains(&from), "no text of its source: {from}");
    assert_eq!(body(START), kind_s.replace(&from, &to), "serial_named");
    let reserved = include_str!("reserved.rs");
    assert_eq!(named(reserved, "DISCARD"), named(binding, "DISCARD"));
    for (name, text) in items(SWEEP) {
        let bind = include_str!("../../../../../bind/lock.rs");
        assert_eq!(named(bind, &name).1, text, "{name}: `swept` states it");
    }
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

/// The two forms hold the same functions with the same signatures. The start form names none of the five items that the start commit lacks. As controls, a start form with a function commented out or doubled differs from the compiled one.
#[test]
fn the_two_forms_of_the_cell_s_calls_hold_the_same_functions_with_the_same_signatures() {
    let forms = [COMPILED, START];
    let [compiled, start] = forms.map(|form| form_functions(form).unwrap());
    assert_eq!(compiled, start);
    let names: Vec<&str> = start.iter().map(|(name, _)| name.as_str()).collect();
    let held = [
        "refused",
        "misplaced",
        "path_of",
        "fitted",
        "supplied",
        "serial_named",
    ];
    assert_eq!(names, held);
    for lacked in [
        "Reader::refused",
        "Reader::misplaced",
        "measure::fitted",
        "tools::supplied",
        "measure::serial_named",
    ] {
        assert!(!START.contains(lacked), "the start form names {lacked}");
    }
    for changed in [block_commented(START, "fitted"), doubled(START, "fitted")] {
        assert_ne!(form_functions(&changed).unwrap(), compiled, "a control");
    }
}
