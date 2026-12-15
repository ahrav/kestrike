use kestrike_tools::genmc::refusal::Error;
use kestrike_tools::genmc::transcription::{check_transcription, transcription_drift};
use kestrike_tools::genmc::{bodies, normalized, read_decoded};
use kestrike_tools::json::{self, Value};
use kestrike_tools::orderings::sites::SourceRefusal;

use super::mutants::table;
use super::{
    Checkout, EXPECTED, ROOT, Scratch, array, joined, member_mut, object_mut, package, read_repo,
    transcription_files,
};

const REGISTER: &str = "crates/kestrike/src/storage/register.rs";
const SEQUENCE: &str = "crates/kestrike/src/index/sequence.rs";
const LONE_RETURN: &str = "a carriage return with no line feed behind it";

fn kernel() -> String {
    joined(package(), "src/grace_kernel.rs")
}

fn cutoff() -> String {
    joined(package(), "src/cutoff_kernel.rs")
}

fn drift(declared: &Value) -> Vec<String> {
    transcription_drift(declared, &ROOT).expect("the sources read")
}

fn binding<'d>(declared: &'d mut Value, id: &str) -> &'d mut Value {
    let bindings = match member_mut(declared, "bindings") {
        Value::Array(bindings) => bindings,
        other => panic!("the bindings are an array, not {other:?}"),
    };
    bindings
        .iter_mut()
        .find(|entry| super::member(entry, "id") == &super::text(id))
        .unwrap_or_else(|| panic!("no binding entry {id}"))
}

#[test]
fn the_cutoff_control_is_the_production_entry_with_the_cutoff_read_first() {
    let kernel = read_repo(&cutoff());
    let production = bodies(&normalized(&kernel), "fn entrant");
    let control = bodies(&normalized(&kernel), "fn entrant_cutoff_first");
    assert_eq!((production.len(), control.len()), (1, 1));
    let mutants = table();
    let (_, list) = mutants
        .iter()
        .find(|(name, _)| *name == "entry-cutoff-load")
        .expect("the entry entry-cutoff-load has mutants");
    // The second mutant of `entry-cutoff-load` is the kernel edit that moves the cutoff load ahead of
    // the pin; the production entrant with that edit and with `refusal_cfg` removed is the control.
    let (old, new) = list[1].replacements[0];
    assert!(production[0].contains(&normalized(old)), "{old}");
    let refusal_cfg = normalized("#[cfg(not(refusal = \"keeps\"))]");
    let expected = production[0]
        .replace(&normalized(old), &normalized(new))
        .replace(&refusal_cfg, "");
    assert_eq!(expected, control[0]);
}

#[test]
fn an_unbound_strength_a_wrong_kind_or_a_production_file_outside_the_transcribed_list_drifts() {
    let kernel = kernel();
    let checkout = Checkout::new("unbound", &transcription_files(&EXPECTED));
    let edited = |file: &str, text: &str| checkout.drift(file, text);
    let cutoff = read_repo(&kernel).replacen(
        "    const COMMIT: Ordering = Ordering::SeqCst;\n",
        "    const COMMIT: Ordering = Ordering::SeqCst;\n    const CUTOFF: Ordering = Ordering::SeqCst;\n",
        1,
    );
    assert_eq!(
        edited(&kernel, &cutoff),
        [format!(
            "{kernel} transcribes CUTOFF in its strength and no binding entry binds it"
        )]
    );
    let mut unnamed = EXPECTED.clone();
    *member_mut(&mut unnamed, "strengths") = Value::Array(Vec::new());
    let line = format!(
        "claim-load: the kernel names S::CLAIM_LOAD, which no declared strength of {kernel} defines"
    );
    assert!(drift(&unnamed).contains(&line), "{line}");
    let mut misnamed = EXPECTED.clone();
    object_mut(binding(&mut misnamed, "claim-raise")).insert("kind", super::text("load"));
    assert_eq!(
        drift(&misnamed)[..2],
        [
            "claim-raise: the production bound.fetch_max is no load",
            "claim-raise: the kernel SLOT.claimed.fetch_max is no load",
        ]
    );
    let kernel_site = |declared: &mut Value, id: &str, key: &str, value: Value| {
        object_mut(member_mut(binding(declared, id), "kernel")).insert(key, value);
    };
    let mut absent = EXPECTED.clone();
    kernel_site(
        &mut absent,
        "claim-load",
        "before",
        super::texts(&["claim-raise", "S::fence_after_claim()"]),
    );
    let mut unlocated = EXPECTED.clone();
    kernel_site(
        &mut unlocated,
        "claim-raise",
        "call",
        super::text("SLOT.claimed.fetch_min"),
    );
    let mut elsewhere = EXPECTED.clone();
    kernel_site(
        &mut elsewhere,
        "claim-load",
        "before",
        super::texts(&["pass-bound-load"]),
    );
    for (declared, line) in [
        (
            &absent,
            "claim-load: the kernel anchor 'S::fence_after_claim()' appears 0 times in its scope",
        ),
        (
            &unlocated,
            "claim-load: the kernel anchor entry claim-raise was not located",
        ),
        (
            &elsewhere,
            "claim-load: the kernel anchor entry pass-bound-load sits in another scope",
        ),
    ] {
        assert!(drift(declared).iter().any(|found| found == line), "{line}");
    }
    let commented = read_repo(&kernel).replacen(
        "    S::fence_claim();\n",
        "    S::fence_claim();\n    // SLOT.claimed.load(S::CLAIM_LOAD);\n",
        1,
    );
    assert_ne!(commented, read_repo(&kernel));
    assert_eq!(edited(&kernel, &commented), Vec::<String>::new());
    // Quote, comment and bracket delimiters inside char and string literals are literal contents: the
    // lexer consumes each literal whole, so the bound store and the scope and argument list that hold
    // it stay intact.
    let store = "        sequence.store(stable + 1, Ordering::SeqCst);\n";
    let sequence = read_repo(SEQUENCE);
    let literals = sequence.replacen(
        store,
        &format!(
            "{}\n{store}",
            r#"        let _ = ('"', '\'', "\" /* //", b'"', r"*/", '}', '{', '(', ')', ',');"#
        ),
        1,
    );
    assert_ne!(literals, sequence);
    assert_eq!(edited(SEQUENCE, &literals), Vec::<String>::new());
    // After a char literal with a `\x` or `\u{...}` escape, or after a lifetime such as `'r`, the lexer
    // reads the following quoted string as one literal, so its `/*` is text and the bound store stays
    // visible to the drift check.
    for prefix in [
        r#"let _ = ['\x41','"']; let _ = "/*";"#,
        r#"let _ = ['\u{0_41}','"']; let _ = "/*";"#,
        r#"m!('r"x\"/* /* */");"#,
        r#"m!('br"x\"/* /* */");"#,
    ] {
        let shaped = sequence.replacen(
            store,
            &format!("        {prefix}\n{store}        // */\n"),
            1,
        );
        assert_ne!(shaped, sequence, "{prefix}");
        assert_eq!(edited(SEQUENCE, &shaped), Vec::<String>::new(), "{prefix}");
    }
    let mut narrowed = EXPECTED.clone();
    let Value::Array(transcribed) = member_mut(&mut narrowed, "transcribed") else {
        panic!("the transcribed files are an array");
    };
    let at = transcribed
        .iter()
        .position(|file| file == &super::text(REGISTER))
        .expect("the register file is transcribed");
    transcribed.remove(at);
    let lines: Vec<String> = ["claim-load", "claim-raise", "entry-cutoff-load"]
        .iter()
        .map(|name| format!("{name}: {REGISTER} is not among the transcribed files"))
        .collect();
    assert_eq!(drift(&narrowed), lines);
}

fn declared(side: &str, site: &str, strengths: &str) -> Value {
    json::parse(&format!(
        r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": {strengths},
            "bindings": [{{"id": "weakened", "kind": "load", "operands": [], "orderings": ["SeqCst"],
                           "{side}": {site}}}]}}"#
    ))
    .expect("the declaration is JSON")
}

fn read_source(root: &std::path::Path, path: &str) -> Result<String, SourceRefusal> {
    let text = read_decoded(root, path).unwrap_or_else(|error| panic!("{path}: {error}"));
    SourceRefusal::lines(text)
}

fn refusal(root: &std::path::Path, expected: &Value) -> String {
    match check_transcription(root, expected) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(
                (
                    refusal.code().exit(),
                    refusal.completion(),
                    refusal.is_drift()
                ),
                (2, "tool failure", false),
                "{refusal}"
            );
            refusal.reason().to_owned()
        }
        other => panic!("a refusal, not {other:?}"),
    }
}

/// For a lone CR, `check_transcription` reports the file path and the CR's line; with LF or CRLF in
/// its place the declaration gives its drift. Form feed and U+2028 leave the kernel's line count at 11.
#[test]
fn a_declared_file_with_a_lone_carriage_return_is_refused_beside_its_line_feed_and_crlf_controls() {
    let production = "fn weakened() {\n    // note\r/*\n    cell.load(Ordering::Relaxed);\n    // */\n    cell.load(Ordering::SeqCst);\n}\n";
    let kernel = "struct Sequential;\n\nimpl ModelStrength for Sequential {\n    const LOAD: Ordering = Ordering::SeqCst;\n}\n\nfn read() {\n    // \u{c} \u{2028}\n    CELL.load(Ordering::SeqCst);\n}\n\r";
    let texts = [("src/p.rs/", production), ("kernels/src/k.rs", kernel)];
    let bound = r#"{"file": "src/p.rs/", "scope": ["fn weakened"], "call": "cell.load"}"#;
    let transcribed = r#"{"file": "src/k.rs", "scope": ["fn read"], "call": "CELL.load"}"#;
    let strength = r#"[{"file": "src/k.rs", "impl": "impl ModelStrength for Sequential"}]"#;
    let rows: [(&str, Value, usize, Vec<String>); 3] = [
        (
            "src/p.rs/",
            declared("production", bound, "[]"),
            2,
            Vec::new(),
        ),
        (
            "kernels/src/k.rs",
            declared("kernel", transcribed, "[]"),
            11,
            Vec::new(),
        ),
        (
            "kernels/src/k.rs",
            declared("production", bound, strength),
            11,
            vec![
                "kernels/src/k.rs transcribes LOAD in its strength and no binding entry binds it"
                    .to_owned(),
            ],
        ),
    ];
    let scratch = Scratch::new("returns");
    let root = scratch.path();
    for (file, expected, line, fed) in &rows {
        for end in ["\r", "\n", "\r\n"] {
            let row = format!(
                "{file} {:?} {end:?}",
                array(super::member(expected, "strengths")).len()
            );
            for (path, text) in texts {
                let written = text.replace('\r', if path == *file { end } else { "\n" });
                scratch.write(path, written.as_bytes());
            }
            let (_, text) = texts.iter().find(|(path, _)| path == file).expect("a text");
            if end != "\r" {
                assert_eq!(
                    read_source(root, file),
                    Ok(text.replace('\r', "\n")),
                    "{row}"
                );
                assert_eq!(
                    &transcription_drift(expected, root).expect("the sources read"),
                    fed,
                    "{row}"
                );
                continue;
            }
            assert_eq!(
                refusal(root, expected),
                format!("{file}:{line}: {LONE_RETURN}"),
                "{row}"
            );
        }
    }
    let reads: [(&str, Result<&str, usize>); 14] = [
        ("", Ok("")),
        ("a\nb\n", Ok("a\nb\n")),
        ("a\r\nb\r\n", Ok("a\nb\n")),
        ("\r\n", Ok("\n")),
        ("\r", Err(1)),
        ("a\r", Err(1)),
        ("a\nb\r", Err(2)),
        ("a\rb\n", Err(1)),
        ("a\r\nb\rc\n", Err(2)),
        ("a\r\r\nb\n", Err(1)),
        ("a\r\n\rb\n", Err(2)),
        ("a\n\n// b\r/*\n", Err(3)),
        ("a\r\nb\r\nc\rd\n\re\n", Err(3)),
        ("\u{e9}\n\u{2028}\u{85}\r", Err(2)),
    ];
    let (_, reader, _, _) = &rows[0];
    for (text, outcome) in reads {
        scratch.write("src/p.rs", text.as_bytes());
        match outcome {
            Ok(folded) => assert_eq!(
                read_source(root, "src/p.rs/"),
                Ok(folded.to_owned()),
                "{text:?}"
            ),
            Err(line) => {
                assert_eq!(
                    read_source(root, "src/p.rs/"),
                    Err(SourceRefusal::Return { line }),
                    "{text:?}"
                );
                assert_eq!(
                    refusal(root, reader),
                    format!("src/p.rs/:{line}: {LONE_RETURN}"),
                    "{text:?}"
                );
            }
        }
    }
}
