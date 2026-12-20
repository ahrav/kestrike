//! On Linux, the tools binary holds one recorder of the standard descriptors closed at its start.
//!
//! The Rust runtime opens the null device on each closed descriptor of 0, 1 and 2. On Linux, the
//! initializer that `src/tools/chaos_validate_contract.rs` places in `.init_array` records the
//! closed descriptors before the runtime starts, and `closed_at_start` gives that record. On
//! every other target, `closed_at_start` returns `false`.
//!
//! [`sources`] walks the package's `src/` and selects each `.rs` file whose text holds a word of
//! [`WORDS`]. [`report`] reads the tokens of each selected source, so it covers every `cfg`
//! branch of that source. It emits one line per `link_section` identifier, naming the section
//! from the string literal after `=` and the tokens of the attributed item, and one
//! line per `closed_at_start` that follows `fn`. For a source that holds a `link_section`
//! identifier, it also emits one line per parenthesis group that follows the identifier `fcntl`
//! in the same group and names `F_GETFD`, with that group's operand tokens, and one line per
//! `F_GETFD` outside every such group. The first test compares the report for the package with
//! [`RECORDED`]: one `extern "C" fn()` static initialized to `record`, one definition of
//! `closed_at_start`, and one call whose third operand is spelled `0 as libc::c_ulong`, the type
//! that musl's variadic `fcntl` reads. [`report`] emits a diagnostic line for each selected
//! source that fails to lex and each malformed `link_section = "..."` assignment. Either
//! diagnostic makes the output differ from [`RECORDED`].
//!
//! The comparison checks source tokens, so it covers the registrations spelled in the selected
//! sources. Two runtime tests start the harness: one checks that the harness writes help to
//! standard error when standard output starts closed, the other that it writes the usage to
//! standard output when standard error starts closed.

use std::fs;
use std::io::Read as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use kestrike_tools::rust_tokens::{self, Bracket, Kind, LiteralKind, Tokens};

const RECORDED: [&str; 3] = [
    "src/tools/chaos_validate_contract.rs: a call of fcntl with F_GETFD passes fd , libc :: F_GETFD , 0 as libc :: c_ulong",
    "src/tools/chaos_validate_contract.rs: a function closed_at_start is defined",
    "src/tools/chaos_validate_contract.rs: a link_section names .init_array on # [cfg(target_os = \"linux\")] # [used] # [unsafe(link_section = \".init_array\")] static RECORD : extern \"C\" fn () = record ;",
];

/// The test expects [`GATED`] before [`RECORDED`] in the sorted output of [`registered`].
const GATED: [&str; 3] = [
    "src/lib.rs: a module restart is declared on # [cfg(test)] mod restart ;",
    "src/restart/mod.rs: a module watcher is declared on # [cfg(all(target_os = \"linux\", not(miri)))] mod watcher ;",
    "src/restart/watcher.rs: a link_section names .init_array on # [used] # [unsafe(link_section = \".init_array\")] static ARRANGE : extern \"C\" fn () = arrange ;",
];

const GATES: [(&str, &str); 2] = [("src/lib.rs", "restart"), ("src/restart/mod.rs", "watcher")];

/// A raw identifier's text also holds the word, so [`sources`] selects each source that can hold
/// either identifier by the word's presence in its text.
const WORDS: [&str; 2] = ["link_section", "closed_at_start"];

struct Source<'a> {
    text: &'a str,
    tokens: &'a Tokens,
}

impl<'a> Source<'a> {
    fn word(&self, at: usize) -> Option<&'a str> {
        let entry = self.tokens.entries().get(at)?;
        let spelled = &self.text[entry.range()];
        matches!(entry.kind(), Kind::Ident { .. })
            .then(|| spelled.strip_prefix("r#").unwrap_or(spelled))
    }

    fn spelled(&self, at: usize) -> &'a str {
        let entry = &self.tokens.entries()[at];
        match entry.kind() {
            Kind::Ident { .. } => self.word(at).expect("the entry is an identifier"),
            Kind::Group {
                bracket: Bracket::Brace,
                ..
            } => "{..}",
            _ => &self.text[entry.range()],
        }
    }

    fn bracket(&self, at: usize) -> Option<Bracket> {
        match self.tokens.entries().get(at)?.kind() {
            Kind::Group { bracket, .. } => Some(*bracket),
            _ => None,
        }
    }

    fn annotated(&self, at: usize) -> Option<String> {
        let entries = self.tokens.entries();
        let mut group = entries[at].group();
        let attribute = loop {
            let index = group?;
            let sign = index.checked_sub(1).map(|sign| &entries[sign]);
            if self.bracket(index) == Some(Bracket::Square)
                && sign.is_some_and(|sign| {
                    &self.text[sign.range()] == "#" && sign.group() == entries[index].group()
                })
            {
                break index;
            }
            group = entries[index].group();
        };
        if entries[attribute].group().is_some() {
            return Some("an item inside a group".to_owned());
        }
        let top: Vec<usize> = self
            .tokens
            .direct_entries(None)?
            .map(|(index, _)| index)
            .collect();
        self.item(&top, entries[attribute].place().checked_sub(1)?)
    }

    fn item(&self, top: &[usize], before: usize) -> Option<String> {
        let entries = self.tokens.entries();
        let mut ahead = top.get(..before)?;
        loop {
            ahead = match ahead {
                [rest @ .., doc] if matches!(entries[*doc].kind(), Kind::DocComment) => rest,
                [rest @ .., sign, group]
                    if self.spelled(*sign) == "#"
                        && self.bracket(*group) == Some(Bracket::Square) =>
                {
                    rest
                }
                _ => break,
            };
        }
        let mut item = Vec::new();
        for index in top[ahead.len()..].iter().copied() {
            if matches!(entries[index].kind(), Kind::DocComment) {
                continue;
            }
            let spelled = self.spelled(index);
            item.push(spelled);
            if spelled == ";" || self.bracket(index) == Some(Bracket::Brace) {
                break;
            }
        }
        Some(item.join(" "))
    }

    fn declaration(&self, at: usize) -> Option<String> {
        let entry = &self.tokens.entries()[at];
        if entry.group().is_some() {
            return None;
        }
        let top: Vec<usize> = self
            .tokens
            .direct_entries(None)?
            .map(|(index, _)| index)
            .collect();
        self.item(&top, entry.place())
    }

    fn section(&self, at: usize) -> String {
        let entries = self.tokens.entries();
        let entry = &entries[at];
        let sign = entries
            .get(at + 1)
            .is_some_and(|sign| &self.text[sign.range()] == "=" && sign.group() == entry.group());
        let value = entries
            .get(at + 2)
            .filter(|value| sign && value.group() == entry.group());
        let Some(Kind::Literal {
            kind: LiteralKind::Str | LiteralKind::RawStr,
            content: Some(content),
        }) = value.map(|value| value.kind())
        else {
            return format!(
                "line {}: a link_section names its section by no string literal",
                entry.line()
            );
        };
        let section = &self.text[content.clone()];
        match self.annotated(at) {
            Some(item) => format!("a link_section names {section} on {item}"),
            None => format!("a link_section names {section} outside an attribute"),
        }
    }

    fn asked(&self, at: usize) -> Option<(std::ops::Range<usize>, String)> {
        let entries = self.tokens.entries();
        let call = entries.get(at + 1)?;
        if self.bracket(at + 1) != Some(Bracket::Parenthesis) || call.group() != entries[at].group()
        {
            return None;
        }
        let end = call.range().end;
        let names = (at + 2..entries.len())
            .take_while(|inner| entries[*inner].range().start < end)
            .any(|inner| self.word(inner) == Some("F_GETFD"));
        if !names {
            return None;
        }
        let mut operands: Vec<&str> = self
            .tokens
            .direct_entries(Some(at + 1))?
            .map(|(index, _)| self.spelled(index))
            .collect();
        if operands.last() == Some(&",") {
            operands.pop();
        }
        let line = format!("a call of fcntl with F_GETFD passes {}", operands.join(" "));
        Some((call.range(), line))
    }
}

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
    let source = Source {
        text,
        tokens: &tokens,
    };
    let mut sections = Vec::new();
    let mut found = Vec::new();
    let mut calls = Vec::new();
    let mut named = Vec::new();
    for (at, entry) in tokens.entries().iter().enumerate() {
        match source.word(at) {
            Some("link_section") => sections.push(source.section(at)),
            Some("closed_at_start") if at > 0 && source.word(at - 1) == Some("fn") => {
                found.push("a function closed_at_start is defined".to_owned());
            }
            Some("fcntl") => calls.extend(source.asked(at)),
            Some("F_GETFD") => named.push(entry.range().start),
            _ => {}
        }
    }
    if !sections.is_empty() {
        let outside = named
            .iter()
            .filter(|name| !calls.iter().any(|(call, _)| call.contains(name)))
            .count();
        found.extend(calls.into_iter().map(|(_, line)| line));
        let line = "an F_GETFD stands outside a call of fcntl".to_owned();
        found.extend(std::iter::repeat_n(line, outside));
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

fn declared(text: &str, module: &str) -> Vec<String> {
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
    let source = Source {
        text,
        tokens: &tokens,
    };
    (0..tokens.entries().len())
        .filter(|at| source.word(*at) == Some("mod") && source.word(at + 1) == Some(module))
        .map(|at| match source.declaration(at) {
            Some(item) => format!("a module {module} is declared on {item}"),
            None => format!("a module {module} is declared inside a group"),
        })
        .collect()
}

fn registered(
    sources: &[(String, String)],
    gate: impl Fn(&str) -> Result<String, String>,
) -> Vec<String> {
    let mut lines = report(sources);
    for (path, module) in GATES {
        match gate(path) {
            Ok(text) => lines.extend(
                declared(&text, module)
                    .into_iter()
                    .map(|line| format!("{path}: {line}")),
            ),
            Err(refused) => lines.push(format!("{path}: {refused}")),
        }
    }
    lines.sort();
    lines
}

fn read_source(path: &Path) -> Result<String, String> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| error.to_string())?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    if !opened.is_file() {
        return Err("the opened source is no regular file".to_owned());
    }
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    Ok(text)
}

fn sources(package: &Path) -> Result<Vec<(String, String)>, String> {
    let root =
        fs::symlink_metadata(package.join("src")).map_err(|error| format!("src: {error}"))?;
    if !root.is_dir() {
        return Err("src: the source directory is a link or no directory".to_owned());
    }
    let mut pending = vec![PathBuf::from("src")];
    let mut found = Vec::new();
    while let Some(directory) = pending.pop() {
        let failed = |error: std::io::Error| format!("{}: {error}", directory.display());
        for entry in fs::read_dir(package.join(&directory)).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let path = directory.join(&name);
            let kind = entry
                .file_type()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            let listed = path.extension().is_some_and(|ending| ending == "rs");
            if !kind.is_file() {
                if name.as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                let leads = || fs::metadata(package.join(&path)).map(|to| to.is_dir());
                if listed || leads().map_err(|error| format!("{}: {error}", path.display()))? {
                    return Err(format!(
                        "{}: the entry is neither a regular file nor a directory",
                        path.display()
                    ));
                }
                continue;
            }
            if !listed {
                continue;
            }
            let text = read_source(&package.join(&path))
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if WORDS.iter().any(|word| text.contains(word)) {
                let path = path
                    .to_str()
                    .ok_or_else(|| format!("{}: the path is no UTF-8", path.display()))?;
                found.push((path.to_owned(), text));
            }
        }
    }
    found.sort();
    Ok(found)
}

#[test]
fn the_package_registers_one_initializer_and_defines_closed_at_start_once() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sources = sources(package).unwrap_or_else(|refused| panic!("{refused}"));
    assert!(
        sources
            .iter()
            .any(|(_, text)| text.contains(WORDS[1]) && !text.contains(WORDS[0])),
        "the selection reaches a source that holds the reader's name alone"
    );
    assert_eq!(
        registered(&sources, |path| read_source(&package.join(path))),
        [GATED, RECORDED].concat()
    );
}

const ARRANGE: &str = "extern \"C\" fn arrange() {}\n#[used]\n\
     #[unsafe(link_section = \".init_array\")]\nstatic ARRANGE: extern \"C\" fn() = arrange;\n";

#[test]
fn the_test_executable_s_initializer_is_recorded_under_its_two_declarations_alone() {
    let source = |path: &str, text: &str| (path.to_owned(), text.to_owned());
    let recorded = [
        source("src/restart/watcher.rs", ARRANGE),
        source("src/tools/chaos_validate_contract.rs", RECORDER),
    ];
    let gates = |restart: &'static str, watcher: &'static str| {
        move |path: &str| match path {
            "src/lib.rs" => Ok(restart.to_owned()),
            "src/restart/mod.rs" => Ok(watcher.to_owned()),
            other => Err(format!("{other} is no gate")),
        }
    };
    let restart = "pub mod red_green;\n#[cfg(test)]\nmod restart;\npub mod rust_text;\n";
    let watcher = "#[cfg(all(target_os = \"linux\", not(miri)))]\nmod watcher;\n";
    let whole = [GATED, RECORDED].concat();
    assert_eq!(registered(&recorded, gates(restart, watcher)), whole);

    let second = [
        source("src/restart/watcher.rs", ARRANGE),
        source("src/second.rs", ARRANGE),
        source("src/tools/chaos_validate_contract.rs", RECORDER),
    ];
    let mut with_second = whole.clone();
    with_second.insert(3, "src/second.rs: a link_section names .init_array on # [used] # [unsafe(link_section = \".init_array\")] static ARRANGE : extern \"C\" fn () = arrange ;");
    assert_eq!(
        registered(&second, gates(restart, watcher)),
        with_second,
        "a second initializer outside the two declarations gives a line of its own"
    );

    let rows: [(&str, &str, usize, &[&str]); 6] = [
        (
            "mod restart;\n",
            watcher,
            0,
            &["src/lib.rs: a module restart is declared on mod restart ;"],
        ),
        (
            "#[cfg(test)]\npub mod restart;\n",
            watcher,
            0,
            &["src/lib.rs: a module restart is declared on mod restart ;"],
        ),
        (
            "#[cfg(test)]\nmod restart;\n#[cfg(not(test))]\nmod restart;\n",
            watcher,
            0,
            &[
                "src/lib.rs: a module restart is declared on # [cfg(not(test))] mod restart ;",
                GATED[0],
            ],
        ),
        ("pub mod red_green;\n", watcher, 0, &[]),
        (
            restart,
            "mod watcher;\n",
            1,
            &["src/restart/mod.rs: a module watcher is declared on mod watcher ;"],
        ),
        (
            restart,
            "mod inner {\n    mod watcher;\n}\n",
            1,
            &["src/restart/mod.rs: a module watcher is declared inside a group"],
        ),
    ];
    for (restart, watcher, at, lines) in rows {
        let mut changed = whole.clone();
        changed.splice(at..=at, lines.iter().copied());
        assert_ne!(changed, whole, "{restart}{watcher}");
        assert_eq!(
            registered(&recorded, gates(restart, watcher)),
            changed,
            "{restart}{watcher}"
        );
    }
    let unread = |path: &str| match path {
        "src/lib.rs" => Err("the source is unread".to_owned()),
        _ => Ok(watcher.to_owned()),
    };
    assert_eq!(
        registered(&recorded, unread)[0],
        "src/lib.rs: the source is unread",
        "a declaring source that is not read gives its refusal in the place of its line"
    );
}

const RECORDER: &str = "extern \"C\" fn record() {\n    for fd in 0..3 {\n        \
     unsafe { libc::fcntl(fd, libc::F_GETFD, 0 as libc::c_ulong) };\n    }\n}\n\
     #[cfg(target_os = \"linux\")]\n#[used]\n#[unsafe(link_section = \".init_array\")]\n\
     static RECORD: extern \"C\" fn() = record;\n\
     pub fn closed_at_start(fd: usize) -> bool {\n    fd < 3\n}\n";

const CALL: &str = "libc::fcntl(fd, libc::F_GETFD, 0 as libc::c_ulong)";
const STATIC: &str = "static RECORD: extern \"C\" fn() = record;";

#[test]
fn the_report_names_each_recorder_each_reader_and_each_form_it_cannot_read() {
    let planted = |text: &str| report(&[("src/planted.rs".to_owned(), text.to_owned())]);
    let one =
        RECORDED.map(|line| line.replace("src/tools/chaos_validate_contract.rs", "src/planted.rs"));
    assert_eq!(planted(RECORDER), one);
    assert_eq!(
        planted(&RECORDER.replace(CALL, &CALL.replace(")", ",)"))),
        one,
        "a trailing comma leaves the call's line as it is"
    );
    let asks = |call: &str| planted(&RECORDER.replace(CALL, call));
    let rows = [
        ("libc::fcntl(fd, libc::F_GETFD)", "fd , libc :: F_GETFD"),
        ("libc::fcntl(fd, libc::r#F_GETFD)", "fd , libc :: F_GETFD"),
        (
            "libc::fcntl(fd, libc::F_GETFD, 0)",
            "fd , libc :: F_GETFD , 0",
        ),
        (
            "libc::fcntl(pick::<A, B>(fd), libc::F_GETFD)",
            "pick :: < A , B > (fd) , libc :: F_GETFD",
        ),
        (
            "libc::fcntl(fd, libc::F_GETFD, #[cfg(target_env = \"musl\")] 0 as libc::c_ulong)",
            "fd , libc :: F_GETFD , # [cfg(target_env = \"musl\")] 0 as libc :: c_ulong",
        ),
        (
            "libc::fcntl(fd, wrap(F_GETFD), zero(1, 2))",
            "fd , wrap (F_GETFD) , zero (1, 2)",
        ),
    ];
    for (call, operands) in rows {
        let line = format!("src/planted.rs: a call of fcntl with F_GETFD passes {operands}");
        assert_ne!(line, one[0], "{call}");
        assert_eq!(asks(call), [line, one[1].clone(), one[2].clone()], "{call}");
    }
    let raw = RECORDER.replace(
        CALL,
        &format!("{CALL};\n        libc::fcntl(fd, libc::r#F_GETFD)"),
    );
    assert_eq!(
        planted(&raw),
        [
            "src/planted.rs: a call of fcntl with F_GETFD passes fd , libc :: F_GETFD",
            one[0].as_str(),
            one[1].as_str(),
            one[2].as_str(),
        ],
        "a raw spelling of the command beside the accepted call gives a line of its own"
    );
    let second = RECORDER.replace(", 0 as libc::c_ulong", "");
    let both = report(&[
        ("src/planted.rs".to_owned(), RECORDER.to_owned()),
        ("src/second.rs".to_owned(), second),
    ]);
    assert_eq!(
        both,
        [
            one[0].as_str(),
            one[1].as_str(),
            one[2].as_str(),
            "src/second.rs: a call of fcntl with F_GETFD passes fd , libc :: F_GETFD",
            "src/second.rs: a function closed_at_start is defined",
            "src/second.rs: a link_section names .init_array on # [cfg(target_os = \"linux\")] # [used] # [unsafe(link_section = \".init_array\")] static RECORD : extern \"C\" fn () = record ;",
        ],
        "a second recorder and a second reader each give their lines"
    );
    let two = "static RECORD: [extern \"C\" fn(); 2] = [record, other];";
    assert_eq!(
        planted(&RECORDER.replace(STATIC, two)),
        [
            one[0].as_str(),
            one[1].as_str(),
            "src/planted.rs: a link_section names .init_array on # [cfg(target_os = \"linux\")] # [used] # [unsafe(link_section = \".init_array\")] static RECORD : [extern \"C\" fn(); 2] = [record, other] ;",
        ],
        "one attribute over two callbacks gives another line than the one recorder's"
    );
    let attributes =
        "#[cfg(target_os = \"linux\")]\n#[used]\n#[unsafe(link_section = \".init_array\")]\n";
    let on = |item: &str| format!("src/planted.rs: a link_section names .init_array on {item}");
    let recorder = "static RECORD : extern \"C\" fn () = record ;";
    for (form, changed, item) in [
        (
            "a narrower cfg_attr",
            RECORDER.replace(
                "#[unsafe(link_section = \".init_array\")]",
                "#[cfg_attr(target_env = \"gnu\", unsafe(link_section = \".init_array\"))]",
            ),
            format!(
                "# [cfg(target_os = \"linux\")] # [used] # [cfg_attr(target_env = \"gnu\", \
                 unsafe(link_section = \".init_array\"))] {recorder}"
            ),
        ),
        (
            "a further cfg",
            RECORDER.replace("#[used]", "#[cfg(target_env = \"gnu\")]\n#[used]"),
            format!(
                "# [cfg(target_os = \"linux\")] # [cfg(target_env = \"gnu\")] # [used] \
                 # [unsafe(link_section = \".init_array\")] {recorder}"
            ),
        ),
        (
            "no used attribute",
            RECORDER.replace("#[used]\n", ""),
            format!(
                "# [cfg(target_os = \"linux\")] # [unsafe(link_section = \".init_array\")] {recorder}"
            ),
        ),
        (
            "a macro's body",
            RECORDER.replace(
                &format!("{attributes}{STATIC}"),
                &format!(
                    "macro_rules! register {{\n    () => {{\n{attributes}{STATIC}\n    }};\n}}"
                ),
            ),
            "an item inside a group".to_owned(),
        ),
    ] {
        assert_ne!(changed, RECORDER, "{form}");
        assert_eq!(
            planted(&changed),
            [one[0].clone(), one[1].clone(), on(&item)],
            "{form}"
        );
    }
    let outside = "src/planted.rs: an F_GETFD stands outside a call of fcntl";
    let beside = [one[0].as_str(), one[1].as_str(), one[2].as_str(), outside];
    let bound = RECORDER.replace(
        CALL,
        &format!(
            "{CALL};\n        let command = libc::F_GETFD;\n        let again = libc::F_GETFD;\n        \
             libc::fcntl(fd, command)"
        ),
    );
    assert_eq!(
        planted(&bound),
        [
            one[0].as_str(),
            one[1].as_str(),
            one[2].as_str(),
            outside,
            outside
        ],
        "each command bound to a name beside the accepted call gives a line of its own"
    );
    for call in [
        "(|fd, cmd, _| (unsafe { libc::fcntl(fd, cmd) }, libc::fcntl))\
         (fd, libc::F_GETFD, 0 as libc::c_ulong).0",
        "two(libc::fcntl)(fd, libc::F_GETFD, 0 as libc::c_ulong)",
        "({ two_operands; libc::fcntl })(fd, libc::F_GETFD, 0 as libc::c_ulong)",
    ] {
        assert_eq!(
            asks(call),
            [one[1].as_str(), one[2].as_str(), outside],
            "{call}"
        );
    }
    let callee = RECORDER.replace(
        CALL,
        &format!("{CALL};\n        (libc::fcntl)(fd, libc::F_GETFD)"),
    );
    assert_eq!(
        planted(&callee),
        beside,
        "a parenthesized callee beside the accepted call gives a line of its own"
    );
    let documented = RECORDER.replace("#[used]\n", "\x2f\x2f\x2f Starts once.\n#[used]\n");
    assert_ne!(documented, RECORDER);
    assert_eq!(
        planted(&documented),
        one,
        "a doc comment among the recorder's attributes changes no line"
    );
    let inner = format!(
        "#![allow(unused_imports)]\n{attributes}{STATIC}\n{}",
        RECORDER.replace(&format!("{attributes}{STATIC}\n"), "")
    );
    assert_eq!(
        planted(&inner),
        one,
        "an inner attribute ahead of the recorder stays out of the item's line"
    );
    let rows: [(&str, &[&str]); 8] = [
        (
            "#[cfg_attr(target_os = \"linux\", unsafe(link_section = \".init_array.00099\"))]\n\
             \x2f\x2f\x2f Starts once.\n#[used]\nstatic A: fn() = a;\n",
            &["src/planted.rs: a link_section names .init_array.00099 on \
               # [cfg_attr(target_os = \"linux\", unsafe(link_section = \".init_array.00099\"))] \
               # [used] static A : fn () = a ;"],
        ),
        (
            "#[r#link_section = r\".ctors\"]\nfn a() {\n    b();\n}\n",
            &[
                "src/planted.rs: a link_section names .ctors on # [r#link_section = r\".ctors\"] fn a () {..}",
            ],
        ),
        (
            "register!(link_section = \".init_array\");\n",
            &["src/planted.rs: a link_section names .init_array outside an attribute"],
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
            "\x2f\x2f link_section = \".init_array\"\nconst A: &str = \"fn closed_at_start\";\n",
            &[],
        ),
    ];
    for (text, lines) in rows {
        assert_eq!(planted(text), lines, "{text}");
    }
    assert_eq!(
        planted("fn f() {\n    (\n"),
        [format!(
            "src/planted.rs: line 2 does not lex: {}",
            rust_tokens::Reason::Lex
        )]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_walk_refuses_each_entry_that_could_hold_an_unread_source_and_passes_over_the_rest() {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    use crate::paths::tests::Scratch;

    let made = Scratch::within(crate::scratch_support::scratch_root(), "start-recorder");
    let scratch = &made.0;
    let src = scratch.join("src");
    fs::create_dir_all(src.join("tools")).expect("the tree is made");
    fs::write(src.join("tools/recorder.rs"), RECORDER).expect("the recorder is written");
    fs::write(src.join("plain.rs"), "fn f() {}\n").expect("a source is written");
    fs::write(src.join(".hidden.rs"), "pub fn closed_at_start() {}\n").expect("written");
    fs::write(src.join("rows.json"), "[\"link_section\"]\n").expect("written");
    fs::write(
        src.join("section.rs"),
        "#[link_section = \".rodata.tag\"]\nstatic TAG: u8 = 0;\n",
    )
    .expect("written");
    symlink("recorder.rs", src.join("tools/recorder.rs~")).expect("the backup link is made");
    // The `.#recorder.rs` fixture tests whether the leading-dot rule takes precedence over the
    // `.rs` suffix rule.
    symlink("absent", src.join(".#recorder.rs")).expect("the lock link is made");
    symlink("absent", src.join(".lock")).expect("the hidden link is made");
    let found = sources(scratch).expect("the tree reads");
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        ["src/.hidden.rs", "src/section.rs", "src/tools/recorder.rs"]
    );
    let recorded = RECORDED.map(|line| {
        line.replace(
            "src/tools/chaos_validate_contract.rs",
            "src/tools/recorder.rs",
        )
    });
    assert_eq!(
        report(&found),
        [
            "src/.hidden.rs: a function closed_at_start is defined",
            "src/section.rs: a link_section names .rodata.tag on # [link_section = \".rodata.tag\"] static TAG : u8 = 0 ;",
            recorded[0].as_str(),
            recorded[1].as_str(),
            recorded[2].as_str(),
        ],
        "the report reads each selected source of the tree"
    );

    let looped = std::io::Error::from_raw_os_error(libc::ELOOP).to_string();
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT).to_string();
    let neither = "the entry is neither a regular file nor a directory";
    for (name, to, refusal) in [
        ("module", "tools", neither),
        ("linked.rs", "tools/recorder.rs", neither),
        ("gone", "absent", absent.as_str()),
        ("turn", "turn", looped.as_str()),
    ] {
        let link = src.join(name);
        symlink(to, &link).expect("the link is made");
        assert_eq!(sources(scratch), Err(format!("src/{name}: {refusal}")));
        assert_eq!(read_source(&link), Err(looped.clone()), "{name}");
        fs::remove_file(&link).expect("the link is removed");
    }

    let pipe = src.join("pipe.rs");
    let name = std::ffi::CString::new(pipe.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(
        sources(scratch),
        Err("src/pipe.rs: the entry is neither a regular file nor a directory".to_owned())
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = {
        let pipe = pipe.clone();
        std::thread::spawn(move || sender.send(read_source(&pipe)))
    };
    let refused = receiver.recv_timeout(Duration::from_secs(30));
    if refused.is_err() {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !reader.is_finished() && std::time::Instant::now() < until {
            let _ = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if refused.is_ok() || reader.is_finished() {
        reader.join().expect("the reader ends").expect("sent");
    }
    assert_eq!(
        refused,
        Ok(Err("the opened source is no regular file".to_owned())),
        "the open of a pipe with no writer returns at once"
    );
    fs::remove_file(&pipe).expect("the pipe is removed");
    fs::rename(&src, scratch.join("held")).expect("the tree is renamed");
    symlink("held", &src).expect("the tree's link is made");
    assert_eq!(
        sources(scratch),
        Err("src: the source directory is a link or no directory".to_owned())
    );
    // The helper's drop ignores a failed removal, so the case hands its scratch to the entry that
    // returns the removal's error: the tree it leaves, with a link in the source directory's
    // place, removes whole. The case holds the directory open across the call and reads through
    // that descriptor that no link to it is left. It looks no name up behind the call, since the
    // name is released by then and another process can take it.
    let root = scratch.clone();
    let mut directory = fs::OpenOptions::new();
    directory
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    let held = directory.open(&root);
    let held = held.unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    if let Err(error) = made.removed() {
        panic!("{} is not removed: {error}", root.display());
    }
    let links = held
        .metadata()
        .map(|status| std::os::unix::fs::MetadataExt::nlink(&status));
    assert_eq!(links.ok(), Some(0), "{} keeps a link", root.display());
}

#[cfg(target_os = "linux")]
fn started(closed: &str, argument: &str) -> std::process::Output {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args(["-c", &format!("exec \"$@\"{closed}"), "sh"])
        .arg(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(&top)
        .args(["chaos-run-scenario", argument])
        .env_clear();
    crate::restart::bounded(command, std::time::Duration::from_secs(60))
}

#[cfg(target_os = "linux")]
#[test]
fn the_harness_writes_its_help_on_standard_error_where_it_started_without_standard_output() {
    let open = started("", "--help");
    assert_eq!(open.status.code(), Some(2), "{open:?}");
    assert!(
        open.stdout.starts_with(b"usage: chaos-run-scenario "),
        "{open:?}"
    );
    assert!(open.stderr.is_empty(), "{open:?}");
    let closed = started(" 1>&-", "--help");
    assert_eq!(
        (closed.status.code(), &closed.stdout, &closed.stderr),
        (Some(2), &Vec::new(), &open.stdout),
        "the help goes to standard error where descriptor 1 was closed at the start"
    );
    let neither = started(" 1>&- 2>&-", "--help");
    assert_eq!(
        (neither.status.code(), &neither.stdout, &neither.stderr),
        (Some(2), &Vec::new(), &Vec::new()),
        "the harness exits 2 where descriptors 1 and 2 were closed at the start"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_harness_writes_its_usage_on_standard_output_where_it_started_without_standard_error() {
    let help = started("", "--help").stdout;
    let block = help.windows(2).position(|pair| pair == b"\n\n");
    let usage = &help[..=block.expect("a blank line ends the usage block of the help")];
    assert!(usage.starts_with(b"usage: chaos-run-scenario "), "{help:?}");
    let refused = started("", "--no-such-option");
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty(), "{refused:?}");
    assert!(
        refused.stderr.starts_with(usage) && refused.stderr.len() > usage.len(),
        "the usage and the refusal go to standard error: {refused:?}"
    );
    let unheard = started(" 2>&-", "--no-such-option");
    assert_eq!(
        (
            unheard.status.code(),
            &unheard.stdout[..],
            &unheard.stderr[..]
        ),
        (Some(2), usage, &[][..]),
        "the usage goes to standard output where descriptor 2 was closed at the start"
    );
}
