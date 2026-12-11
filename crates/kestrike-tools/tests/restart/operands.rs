//! The operand checks cover direct `syscall` and `fcntl` call forms.

use std::fs;
use std::path::Path;

use kestrike_tools::rust_tokens::{self, Bracket, Kind, Tokens};

/// `spelled` joins the tokens of the entry `at` with single spaces, a group's brackets included.
fn spelled(text: &str, tokens: &Tokens, at: usize) -> String {
    let entry = &tokens.entries()[at];
    let Kind::Group { open, close, .. } = entry.kind() else {
        return text[entry.range()].to_owned();
    };
    let inner: Vec<String> = tokens
        .direct_entries(Some(at))
        .into_iter()
        .flatten()
        .map(|(index, _)| spelled(text, tokens, index))
        .collect();
    let (open, close) = (&text[*open..=*open], &text[*close..=*close]);
    format!("{open}{}{close}", inner.join(" "))
}

#[derive(Debug, PartialEq)]
struct Call {
    line: usize,
    callee: &'static str,
    operands: Vec<Vec<String>>,
}

#[derive(Debug, Default, PartialEq)]
struct Read {
    calls: Vec<Call>,
    defined: Vec<String>,
}

fn read(text: &str) -> Result<Read, String> {
    let tokens = rust_tokens::read(text)
        .map_err(|refused| format!("line {} does not lex: {}", refused.line(), refused.reason()))?;
    let entries = tokens.entries();
    let word = |at: usize| {
        let entry = entries.get(at)?;
        let spelled = &text[entry.range()];
        matches!(entry.kind(), Kind::Ident { .. })
            .then(|| spelled.strip_prefix("r#").unwrap_or(spelled))
    };
    let mut found = Read::default();
    for (at, entry) in entries.iter().enumerate() {
        let callee = match word(at) {
            Some("syscall") => "syscall",
            Some("fcntl") => "fcntl",
            Some("Word") if at > 0 && word(at - 1) == Some("type") => {
                found.defined.push(item(text, &tokens, at - 1));
                continue;
            }
            Some("ZERO") if at > 0 && word(at - 1) == Some("const") => {
                found.defined.push(item(text, &tokens, at - 1));
                continue;
            }
            _ => continue,
        };
        let group = entries.get(at + 1).filter(|group| {
            group.group() == entry.group()
                && matches!(
                    group.kind(),
                    Kind::Group {
                        bracket: Bracket::Parenthesis,
                        ..
                    }
                )
        });
        if group.is_none() {
            continue;
        }
        let mut operands = vec![Vec::new()];
        for (index, _) in tokens.direct_entries(Some(at + 1)).into_iter().flatten() {
            match spelled(text, &tokens, index) {
                comma if comma == "," => operands.push(Vec::new()),
                token => operands.last_mut().expect("one operand stands").push(token),
            }
        }
        if operands.last().is_some_and(Vec::is_empty) {
            operands.pop();
        }
        found.calls.push(Call {
            line: entry.line(),
            callee,
            operands,
        });
    }
    Ok(found)
}

fn item(text: &str, tokens: &Tokens, from: usize) -> String {
    let entry = &tokens.entries()[from];
    let mut item = Vec::new();
    let direct = tokens.direct_entries(entry.group()).into_iter().flatten();
    for (index, _) in direct.skip(entry.place()) {
        item.push(spelled(text, tokens, index));
        if item.last().is_some_and(|token| token == ";") {
            break;
        }
    }
    item.join(" ")
}

fn refusal(call: &Call) -> Option<String> {
    let operands = &call.operands;
    let shown = |operand: &[String]| operand.join(" ");
    if call.callee == "syscall" {
        if operands.len() != 7 {
            let count = operands.len();
            return Some(format!(
                "syscall passes {count} operands where its form holds the number and six words"
            ));
        }
        let narrow = operands[1..].iter().find(|operand| {
            !matches!(operand.as_slice(), [zero] if zero == "ZERO")
                && !matches!(
                    operand.as_slice(),
                    [word, colons, from, group]
                        if word == "Word" && colons == "::" && from == "from" && group.starts_with('(')
                )
        })?;
        return Some(format!(
            "syscall passes the operand `{}`, spelled neither `ZERO` nor `Word::from(..)`",
            shown(narrow)
        ));
    }
    if operands.len() != 3 {
        let count = operands.len();
        return Some(format!(
            "fcntl passes {count} operands where its form holds three"
        ));
    }
    let cast = matches!(
        operands[2].as_slice(),
        [_, cast, libc, colons, long]
            if cast == "as" && libc == "libc" && colons == "::" && long == "c_ulong"
    );
    (!cast).then(|| {
        format!(
            "fcntl passes the third operand `{}`, which is no one token cast `as libc::c_ulong`",
            shown(&operands[2])
        )
    })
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
            if name.starts_with('.') {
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
fn each_call_of_syscall_and_fcntl_in_this_directory_passes_the_words_of_its_form() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/restart");
    let sources = sources(&directory).unwrap_or_else(|refused| panic!("{refused}"));
    let (mut calls, mut refused, mut defined) = (Vec::new(), Vec::new(), Vec::new());
    for (name, text) in &sources {
        let read = read(text).unwrap_or_else(|refused| panic!("{name}: {refused}"));
        for call in &read.calls {
            let named = call.operands.get(usize::from(call.callee == "fcntl"));
            let named = named.map_or_else(String::new, |operand| operand.join(" "));
            calls.push(format!("{name}: {} {named}", call.callee));
            let line = call.line;
            refused.extend(refusal(call).map(|refusal| format!("{name}:{line}: {refusal}")));
        }
        defined.extend(read.defined.iter().map(|item| format!("{name}: {item}")));
    }
    assert_eq!(refused, Vec::<String>::new());
    assert_eq!(
        defined,
        [
            "bounded.rs: type Word = libc :: c_long ;",
            "bounded.rs: const ZERO : Word = 0 ;",
        ]
    );
    assert_eq!(
        calls,
        [
            "bounded.rs: syscall libc :: SYS_pidfd_open",
            "bounded.rs: syscall libc :: SYS_pidfd_send_signal",
            "bounded.rs: fcntl libc :: F_GETFL",
            "bounded.rs: fcntl libc :: F_SETFL",
            "limits.rs: syscall libc :: SYS_pidfd_open",
            "limits.rs: syscall libc :: SYS_pidfd_send_signal",
            "limits.rs: fcntl libc :: F_GETFL",
        ]
    );
}

#[test]
fn a_short_or_narrow_operand_is_refused_and_each_full_form_is_accepted() {
    let short = |count: usize| {
        format!("syscall passes {count} operands where its form holds the number and six words")
    };
    let narrow = |operand: &str| {
        format!(
            "syscall passes the operand `{operand}`, spelled neither `ZERO` nor `Word::from(..)`"
        )
    };
    let uncast = |operand: &str| {
        format!(
            "fcntl passes the third operand `{operand}`, which is no one token cast `as libc::c_ulong`"
        )
    };
    let rows: [(&str, Vec<String>); 17] = [
        ("libc::syscall(libc::SYS_pidfd_open, id, 0)", vec![short(3)]),
        (
            "libc::syscall(call, watch.as_raw_fd(), libc::SIGKILL, none, 0)",
            vec![short(5)],
        ),
        ("libc::r#syscall(number)", vec![short(1)]),
        (
            "libc::syscall(n, Word::from(id), 0, ZERO, ZERO, ZERO, ZERO)",
            vec![narrow("0")],
        ),
        (
            "libc::syscall(n, id, ZERO, ZERO, ZERO, ZERO, ZERO)",
            vec![narrow("id")],
        ),
        (
            "libc::syscall(n, i32::from(id), ZERO, ZERO, ZERO, ZERO, ZERO)",
            vec![narrow("i32 :: from (id)")],
        ),
        (
            "libc::syscall(n, Word::from(id) as i32, ZERO, ZERO, ZERO, ZERO, ZERO)",
            vec![narrow("Word :: from (id) as i32")],
        ),
        (
            "libc::syscall(n, ZERO, ZERO, ZERO, ZERO, ZERO, r#ZERO)",
            vec![narrow("r#ZERO")],
        ),
        (
            "libc::fcntl(descriptor, libc::F_GETFL)",
            vec!["fcntl passes 2 operands where its form holds three".to_owned()],
        ),
        (
            "libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK)",
            vec![uncast("flags | libc :: O_NONBLOCK")],
        ),
        (
            "libc::fcntl(fd, libc::F_GETFL, 0 as libc::c_int)",
            vec![uncast("0 as libc :: c_int")],
        ),
        (
            "libc::fcntl(fd, libc::F_GETFL, a == 0 as libc::c_ulong)",
            vec![uncast("a = = 0 as libc :: c_ulong")],
        ),
        (
            "libc::syscall(\n    libc::SYS_pidfd_open,\n    Word::from(watch.as_raw_fd()),\n    \
             ZERO,\n    ZERO,\n    ZERO,\n    ZERO,\n    ZERO,\n)",
            vec![],
        ),
        (
            "libc::fcntl(fd, libc::F_SETFL, (flags | libc::O_NONBLOCK) as libc::c_ulong)",
            vec![],
        ),
        (
            "libc::fcntl(fd, libc::F_GETFL, 0 as libc::c_ulong,)",
            vec![],
        ),
        (
            "let fcntl = libc::fcntl;\nlet syscall = [libc::syscall];",
            vec![],
        ),
        (
            "const NAMES: [&str; 2] = [\"syscall(1)\", \"fcntl(1)\"];",
            vec![],
        ),
    ];
    for (text, refusals) in rows {
        let read = read(text).unwrap_or_else(|refused| panic!("{text}: {refused}"));
        let refused: Vec<String> = read.calls.iter().filter_map(refusal).collect();
        assert_eq!(refused, refusals, "{text}");
        let calls = usize::from(!text.starts_with("let ") && !text.starts_with("const "));
        assert_eq!(read.calls.len(), calls, "{text}");
    }
    let defined = "pub(super) type Word = libc::c_long;\npub(super) const ZERO: Word = 0;\n\
                   fn f() {\n    type Word = i32;\n    const ZERO: i32 = 0;\n}\n";
    assert_eq!(
        read(defined).expect("the text lexes").defined,
        [
            "type Word = libc :: c_long ;",
            "const ZERO : Word = 0 ;",
            "type Word = i32 ;",
            "const ZERO : i32 = 0 ;",
        ]
    );
    assert_eq!(
        read("fn f() {\n    (\n"),
        Err(format!("line 2 does not lex: {}", rust_tokens::Reason::Lex))
    );
}
