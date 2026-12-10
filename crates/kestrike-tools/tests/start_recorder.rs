//! The tools binary holds one recorder of the standard descriptors that were closed at its start.
//!
//! The Rust runtime opens the null device on each closed descriptor of 0, 1 and 2. The initializer
//! that `src/tools/chaos_validate_contract.rs` places in `.init_array` records the closed
//! descriptors before the runtime starts, and `closed_at_start` gives that record. [`report`]
//! reads the tokens of each source under the package's `src/`, so it covers every `cfg` branch.
//! It emits one line per `link_section` identifier, naming the section specified by the string
//! literal after `=`, and one line per `closed_at_start` that follows `fn`. For a source that
//! holds a `link_section` identifier, it also emits one line per call of `fcntl` whose operands
//! name `F_GETFD`, with the operand count. The test compares the output of [`report`] with
//! [`RECORDED`]: one initializer, one reader and one call with three operands, the third being
//! the operand that a C library's variadic `fcntl` reads. [`report`] emits a diagnostic line for
//! each lexing failure and each malformed `link_section = "..."` assignment. Either diagnostic
//! makes the output differ from [`RECORDED`].

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use kestrike_tools::rust_tokens::{self, Bracket, Kind, LiteralKind};

const RECORDED: [&str; 3] = [
    "src/tools/chaos_validate_contract.rs: a call of fcntl with F_GETFD has 3 operands",
    "src/tools/chaos_validate_contract.rs: a function closed_at_start is defined",
    "src/tools/chaos_validate_contract.rs: a link_section names .init_array",
];

/// A raw identifier's text also holds the word, so [`sources`] selects each source that can hold
/// either identifier by the word's presence in its text.
const WORDS: [&str; 2] = ["link_section", "closed_at_start"];

fn lines(text: &str) -> Vec<String> {
    let tokens = match rust_tokens::read(text) {
        Ok(tokens) => tokens,
        Err(refused) => {
            return vec![format!(
                "line {} does not lex: {}",
                refused.line(),
                refused.reason()
            )];
        }
    };
    let entries = tokens.entries();
    let word = |at: usize| {
        let entry = entries.get(at)?;
        let spelled = &text[entry.range()];
        matches!(entry.kind(), Kind::Ident { .. })
            .then(|| spelled.strip_prefix("r#").unwrap_or(spelled))
    };
    let mut sections = Vec::new();
    let mut found = Vec::new();
    let mut asked = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        match word(at) {
            Some("link_section") => {
                let sign = entries.get(at + 1).is_some_and(|sign| {
                    &text[sign.range()] == "=" && sign.group() == entry.group()
                });
                let value = entries
                    .get(at + 2)
                    .filter(|value| sign && value.group() == entry.group());
                match value.map(|value| value.kind()) {
                    Some(Kind::Literal {
                        kind: LiteralKind::Str | LiteralKind::RawStr,
                        content: Some(content),
                    }) => sections.push(format!("a link_section names {}", &text[content.clone()])),
                    _ => sections.push(format!(
                        "line {}: a link_section names its section by no string literal",
                        entry.line()
                    )),
                }
            }
            Some("closed_at_start") if at > 0 && word(at - 1) == Some("fn") => {
                found.push("a function closed_at_start is defined".to_owned());
            }
            Some("fcntl") => {
                let call = entries.get(at + 1).filter(|call| {
                    matches!(
                        call.kind(),
                        Kind::Group {
                            bracket: Bracket::Parenthesis,
                            ..
                        }
                    )
                });
                let Some(call) = call else { continue };
                let mut inside = entries[at + 2..]
                    .iter()
                    .take_while(|inner| inner.range().start < call.range().end);
                if !inside.any(|inner| &text[inner.range()] == "F_GETFD") {
                    continue;
                }
                let direct: Vec<&str> = tokens
                    .direct_entries(Some(at + 1))
                    .expect("the call's entry is a group")
                    .map(|(_, operand)| &text[operand.range()])
                    .collect();
                let operands = direct
                    .split(|spelled| *spelled == ",")
                    .filter(|operand| !operand.is_empty())
                    .count();
                asked.push(format!(
                    "a call of fcntl with F_GETFD has {operands} operands"
                ));
            }
            _ => {}
        }
    }
    if !sections.is_empty() {
        found.append(&mut asked);
    }
    found.append(&mut sections);
    found
}

fn report(sources: &[(String, String)]) -> Vec<String> {
    let mut report: Vec<String> = sources
        .iter()
        .flat_map(|(path, text)| {
            lines(text)
                .into_iter()
                .map(move |line| format!("{path}: {line}"))
        })
        .collect();
    report.sort();
    report
}

/// The paths are relative to the package root.
fn sources() -> Vec<(String, String)> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut pending = vec![PathBuf::from("src")];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        let listing = fs::read_dir(package.join(&directory))
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        for entry in listing {
            let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
            let path = directory.join(entry.file_name());
            let kind = entry
                .file_type()
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            assert!(
                kind.is_file(),
                "{}: an entry of src/ is a regular file or a directory",
                path.display()
            );
            if path.extension().is_none_or(|ending| ending != "rs") {
                continue;
            }
            let mut file = fs::File::open(package.join(&path))
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let opened = file
                .metadata()
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(
                opened.is_file(),
                "{}: the opened source is a regular file",
                path.display()
            );
            let mut text = String::new();
            file.read_to_string(&mut text)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            if WORDS.iter().any(|word| text.contains(word)) {
                let path = path
                    .to_str()
                    .unwrap_or_else(|| panic!("{}: the path is UTF-8", path.display()));
                found.push((path.to_owned(), text));
            }
        }
    }
    found
}

#[test]
fn one_initializer_records_the_closed_descriptors_and_one_function_gives_the_record() {
    let sources = sources();
    assert!(
        sources
            .iter()
            .any(|(path, _)| path == "src/tools/chaos_run_scenario.rs"),
        "the listing holds a tool root that asks for the record"
    );
    assert_eq!(report(&sources), RECORDED);
}

#[test]
fn the_report_names_each_recorder_each_reader_and_each_form_it_cannot_read() {
    let planted = |text: &str| report(&[("src/planted.rs".to_owned(), text.to_owned())]);
    let recorder = "extern \"C\" fn record() {\n    unsafe { libc::fcntl(0, libc::F_GETFD, 0 as libc::c_ulong) };\n}\n\
                    #[used]\n#[unsafe(link_section = \".init_array\")]\nstatic RECORD: extern \"C\" fn() = record;\n\
                    pub fn closed_at_start(fd: usize) -> bool {\n    fd < 3\n}\n";
    let one = [
        "src/planted.rs: a call of fcntl with F_GETFD has 3 operands",
        "src/planted.rs: a function closed_at_start is defined",
        "src/planted.rs: a link_section names .init_array",
    ];
    assert_eq!(planted(recorder), one);
    let second = recorder.replace(", 0 as libc::c_ulong", "");
    let both = report(&[
        ("src/planted.rs".to_owned(), recorder.to_owned()),
        ("src/second.rs".to_owned(), second),
    ]);
    assert_eq!(
        both,
        [
            one[0],
            one[1],
            one[2],
            "src/second.rs: a call of fcntl with F_GETFD has 2 operands",
            "src/second.rs: a function closed_at_start is defined",
            "src/second.rs: a link_section names .init_array",
        ],
        "a second recorder and a second reader each give their lines"
    );
    let rows: [(&str, &[&str]); 8] = [
        (
            "#[cfg_attr(target_os = \"linux\", unsafe(link_section = \".init_array.00099\"))]\n\
             static A: fn() = a;\nfn a() {\n    fcntl(fd.into(), F_GETFD, zero(1, 2),);\n}\n",
            &[
                "src/planted.rs: a call of fcntl with F_GETFD has 3 operands",
                "src/planted.rs: a link_section names .init_array.00099",
            ],
        ),
        (
            "#[r#link_section = r\".ctors\"]\nstatic A: fn() = a;\n",
            &["src/planted.rs: a link_section names .ctors"],
        ),
        (
            "\n#[link_section = concat!(\".init\", \"_array\")]\nstatic A: fn() = a;\n",
            &["src/planted.rs: line 2: a link_section names its section by no string literal"],
        ),
        (
            "#[link_section(\".init_array\")]\nstatic A: fn() = a;\n",
            &["src/planted.rs: line 1: a link_section names its section by no string literal"],
        ),
        (
            "fn f() {\n    fcntl(0, F_GETFD);\n    fcntl(0, F_SETFD, 1);\n}\n",
            &[],
        ),
        ("fn f() -> bool {\n    closed_at_start(2)\n}\n", &[]),
        (
            "// link_section = \".init_array\"\nconst A: &str = \"fn closed_at_start\";\n",
            &[],
        ),
        (
            "fn f() {\n    (\n",
            &[
                "src/planted.rs: line 2 does not lex: a token does not lex: an unpaired or mismatched \
               bracket, an unclosed comment, a doc comment or a literal that is unclosed or malformed, \
               a malformed identifier or lifetime, a number that ends elsewhere than the compiler's \
               lexer ends it, or a character that starts no token",
            ],
        ),
    ];
    for (text, lines) in rows {
        assert_eq!(planted(text), lines, "{text}");
    }
}
