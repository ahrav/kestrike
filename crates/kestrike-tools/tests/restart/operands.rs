//! These cases flag call-shaped uses of `syscall` and `fcntl` in `tests/restart` by name,
//! regardless of which function the name resolves to.

use std::fs;
use std::path::Path;

use kestrike_tools::rust_tokens::{self, Bracket, Kind};

fn calls(text: &str) -> Result<Vec<(usize, &'static str)>, String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refused| format!("line {} does not lex: {}", refused.line(), refused.reason()))?;
    let entries = tokens.entries();
    let mut found = Vec::new();
    for (entry, next) in entries.iter().zip(entries.iter().skip(1)) {
        let spelled = &text[entry.range()];
        let callee = match spelled.strip_prefix("r#").unwrap_or(spelled) {
            "syscall" => "syscall",
            "fcntl" => "fcntl",
            _ => continue,
        };
        let called = matches!(
            next.kind(),
            Kind::Group {
                bracket: Bracket::Parenthesis,
                ..
            }
        );
        if matches!(entry.kind(), Kind::Ident { .. }) && called && next.group() == entry.group() {
            found.push((entry.line(), callee));
        }
    }
    Ok(found)
}

fn sources(directory: &Path) -> Result<Vec<(String, String)>, String> {
    let failed = |error: std::io::Error| format!("{}: {error}", directory.display());
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("{}: the name is no UTF-8", name.display()))?;
        let kind = entry
            .file_type()
            .map_err(|error| format!("{name}: {error}"))?;
        if !kind.is_file() {
            if name.starts_with('.') && !kind.is_dir() {
                continue;
            }
            return Err(format!("{name}: the entry is no regular file"));
        }
        if name.ends_with(".rs") {
            let text =
                fs::read_to_string(entry.path()).map_err(|error| format!("{name}: {error}"))?;
            found.push((name, text));
        }
    }
    found.sort();
    Ok(found)
}

#[test]
fn no_source_of_this_directory_spells_syscall_or_fcntl_before_a_parenthesis_group() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/restart");
    let sources = sources(&directory).unwrap_or_else(|refused| panic!("{refused}"));
    let mut found = Vec::new();
    for (name, text) in &sources {
        let calls = calls(text).unwrap_or_else(|refused| panic!("{name}: {refused}"));
        found.extend(
            calls
                .into_iter()
                .map(|(line, callee)| format!("{name}:{line}: {callee}")),
        );
    }
    assert_eq!(found, Vec::<String>::new());
    for read in ["bounded.rs", "limits.rs", "operands.rs"] {
        assert!(sources.iter().any(|(name, _)| name == read), "{read}");
    }
}

#[test]
fn a_call_is_found_by_its_line_and_a_mention_without_operands_is_not() {
    let rows: [(&str, &[(usize, &str)]); 11] = [
        (
            "libc::syscall(libc::SYS_pidfd_open, id, 0)",
            &[(1, "syscall")],
        ),
        ("libc::r#syscall(number)", &[(1, "syscall")]),
        (
            "fn f() {\n    unsafe { libc::fcntl(fd, libc::F_GETFL) };\n    syscall(n)\n}",
            &[(2, "fcntl"), (3, "syscall")],
        ),
        ("stop!(fcntl(fd, F_SETFL, flags));", &[(1, "fcntl")]),
        ("syscall\n    (n, a, b, c, d, e, f)", &[(1, "syscall")]),
        (
            "let fcntl = libc::fcntl;\nlet syscall = [libc::syscall];",
            &[],
        ),
        ("(libc::syscall)(n);\n[libc::fcntl](fd)", &[]),
        (
            "const NAMES: [&str; 2] = [\"syscall(1)\", \"fcntl(1)\"];",
            &[],
        ),
        ("/* fcntl(2) */ fn f() {}", &[]),
        ("fn f() {} // libc::syscall(1)", &[]),
        (
            "fcntl_getfl(stream)?;\npidfd_send_signal(watch, Signal::KILL)?;",
            &[],
        ),
    ];
    for (text, found) in rows {
        assert_eq!(calls(text).as_deref(), Ok(found), "{text}");
    }
    assert_eq!(
        calls("fn f() {\n    (\n"),
        Err(format!("line 2 does not lex: {}", rust_tokens::Reason::Lex))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_hidden_regular_source_is_read_and_a_visible_entry_of_another_kind_is_refused() {
    let scratch = super::run::Removed::new("operands");
    let directory = &scratch.0;
    let hidden = "fn f() {\n    libc::syscall(1);\n}\n";
    fs::write(directory.join(".hidden.rs"), hidden).expect("the hidden source is written");
    fs::write(directory.join("b.rs"), "fn b() {}\n").expect("the source is written");
    fs::write(directory.join("notes.txt"), "syscall(1)").expect("the notes are written");
    std::os::unix::fs::symlink("b.rs", directory.join(".link.rs")).expect("the link is made");
    let read = sources(directory).expect("the directory reads");
    assert_eq!(
        read,
        [
            (".hidden.rs".to_owned(), hidden.to_owned()),
            ("b.rs".to_owned(), "fn b() {}\n".to_owned()),
        ]
    );
    assert_eq!(calls(&read[0].1), Ok(vec![(2, "syscall")]));
    std::os::unix::fs::symlink("b.rs", directory.join("link.rs")).expect("the link is made");
    assert_eq!(
        sources(directory),
        Err("link.rs: the entry is no regular file".to_owned())
    );
    fs::remove_file(directory.join("link.rs")).expect("the link is removed");
    for nested in ["nested", ".kept"] {
        fs::create_dir(directory.join(nested)).expect("the directory is made");
        assert_eq!(
            sources(directory),
            Err(format!("{nested}: the entry is no regular file"))
        );
        fs::remove_dir(directory.join(nested)).expect("the directory is removed");
    }
    assert_eq!(sources(directory).as_ref(), Ok(&read));
}
