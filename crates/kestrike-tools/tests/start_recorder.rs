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
//! sources. The runtime test starts the harness under the deadline of `restart::bounded` and
//! checks that the harness writes help to standard error when standard output starts closed.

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
        let direct: Vec<usize> = self
            .tokens
            .direct_entries(None)?
            .map(|(index, _)| index)
            .collect();
        let at = direct.iter().position(|index| *index == attribute)?;
        Some(self.item(&direct, at.checked_sub(1)?))
    }

    fn item(&self, direct: &[usize], mut first: usize) -> String {
        let entries = self.tokens.entries();
        loop {
            let before = |back: usize| first.checked_sub(back).map(|place| direct[place]);
            if before(1).is_some_and(|index| matches!(entries[index].kind(), Kind::DocComment)) {
                first -= 1;
            } else if before(1).is_some_and(|index| self.bracket(index) == Some(Bracket::Square))
                && before(2).is_some_and(|index| self.spelled(index) == "#")
            {
                first -= 2;
            } else {
                break;
            }
        }
        let mut item = Vec::new();
        for index in direct[first..].iter().copied() {
            if matches!(entries[index].kind(), Kind::DocComment) {
                continue;
            }
            let spelled = self.spelled(index);
            item.push(spelled);
            if spelled == ";" || self.bracket(index) == Some(Bracket::Brace) {
                break;
            }
        }
        item.join(" ")
    }

    fn declaration(&self, at: usize) -> Option<String> {
        if self.tokens.entries()[at].group().is_some() {
            return None;
        }
        let direct: Vec<usize> = self
            .tokens
            .direct_entries(None)?
            .map(|(index, _)| index)
            .collect();
        let first = direct.iter().position(|index| *index == at)?;
        Some(self.item(&direct, first))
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
    let mut asked = Vec::new();
    let mut calls = Vec::new();
    let mut named = Vec::new();
    for (at, entry) in tokens.entries().iter().enumerate() {
        match source.word(at) {
            Some("link_section") => sections.push(source.section(at)),
            Some("closed_at_start") if at > 0 && source.word(at - 1) == Some("fn") => {
                found.push("a function closed_at_start is defined".to_owned());
            }
            Some("fcntl") => {
                if let Some((call, line)) = source.asked(at) {
                    calls.push(call);
                    asked.push(line);
                }
            }
            Some("F_GETFD") => named.push(entry.range().start),
            _ => {}
        }
    }
    if !sections.is_empty() {
        found.append(&mut asked);
        let outside = named
            .iter()
            .filter(|name| !calls.iter().any(|call| call.contains(name)));
        found.extend(outside.map(|_| "an F_GETFD stands outside a call of fcntl".to_owned()));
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
            if !kind.is_file() {
                let bytes = name.as_encoded_bytes();
                if bytes.starts_with(b".") {
                    continue;
                }
                if !bytes.ends_with(b".rs") {
                    let to = fs::metadata(package.join(&path))
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    if !to.is_dir() {
                        continue;
                    }
                }
                return Err(format!(
                    "{}: the entry is neither a regular file nor a directory",
                    path.display()
                ));
            }
            if path.extension().is_none_or(|ending| ending != "rs") {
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
    let asks = |call: &str| planted(&RECORDER.replace(CALL, call)).swap_remove(0);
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
        assert_eq!(asks(call), line, "{call}");
        assert_ne!(line, one[0], "{call}");
    }
    let raw = RECORDER.replace(
        CALL,
        &format!("{CALL};\n        libc::fcntl(fd, libc::r#F_GETFD)"),
    );
    assert_eq!(
        planted(&raw)[..2],
        [
            "src/planted.rs: a call of fcntl with F_GETFD passes fd , libc :: F_GETFD".to_owned(),
            one[0].clone(),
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
        planted(&RECORDER.replace(STATIC, two))[2],
        "src/planted.rs: a link_section names .init_array on # [cfg(target_os = \"linux\")] # [used] # [unsafe(link_section = \".init_array\")] static RECORD : [extern \"C\" fn(); 2] = [record, other] ;",
        "one attribute over two callbacks gives another line than the one recorder's"
    );
    let attributes =
        "#[cfg(target_os = \"linux\")]\n#[used]\n#[unsafe(link_section = \".init_array\")]\n";
    for (form, changed) in [
        (
            "a narrower cfg_attr",
            RECORDER.replace(
                "#[unsafe(link_section = \".init_array\")]",
                "#[cfg_attr(target_env = \"gnu\", unsafe(link_section = \".init_array\"))]",
            ),
        ),
        (
            "a further cfg",
            RECORDER.replace("#[used]", "#[cfg(target_env = \"gnu\")]\n#[used]"),
        ),
        ("no used attribute", RECORDER.replace("#[used]\n", "")),
        (
            "a macro's body",
            RECORDER.replace(
                &format!("{attributes}{STATIC}"),
                &format!(
                    "macro_rules! register {{\n    () => {{\n{attributes}{STATIC}\n    }};\n}}"
                ),
            ),
        ),
    ] {
        assert_ne!(changed, RECORDER, "{form}");
        let report = planted(&changed);
        assert_eq!(report[..2], one[..2], "{form}");
        assert_ne!(report[2], one[2], "{form}");
    }
    assert_eq!(
        planted(&RECORDER.replace(
            &format!("{attributes}{STATIC}"),
            &format!("macro_rules! register {{\n    () => {{\n{attributes}{STATIC}\n    }};\n}}"),
        ))[2],
        "src/planted.rs: a link_section names .init_array on an item inside a group"
    );
    let bound = RECORDER.replace(
        CALL,
        &format!("{CALL};\n        let command = libc::F_GETFD;\n        libc::fcntl(fd, command)"),
    );
    assert_eq!(
        planted(&bound)[3],
        "src/planted.rs: an F_GETFD stands outside a call of fcntl",
        "a command bound to a name beside the accepted call gives a line of its own"
    );
    for call in [
        "(|fd, cmd, _| (unsafe { libc::fcntl(fd, cmd) }, libc::fcntl))\
         (fd, libc::F_GETFD, 0 as libc::c_ulong).0",
        "two(libc::fcntl)(fd, libc::F_GETFD, 0 as libc::c_ulong)",
        "({ two_operands; libc::fcntl })(fd, libc::F_GETFD, 0 as libc::c_ulong)",
    ] {
        assert_eq!(
            planted(&RECORDER.replace(CALL, call)),
            [
                one[1].as_str(),
                one[2].as_str(),
                "src/planted.rs: an F_GETFD stands outside a call of fcntl",
            ],
            "{call}"
        );
    }
    let callee = RECORDER.replace(
        CALL,
        &format!("{CALL};\n        (libc::fcntl)(fd, libc::F_GETFD)"),
    );
    assert_eq!(
        planted(&callee)[3],
        "src/planted.rs: an F_GETFD stands outside a call of fcntl",
        "a parenthesized callee beside the accepted call gives a line of its own"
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
fn the_walk_passes_over_a_hidden_link_and_refuses_each_other_entry_that_is_no_regular_file() {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    let scratch = kestrike_tools::temp_dir::make_temp_dir(
        "start-recorder-",
        crate::scratch_support::scratch_root(),
    )
    .expect("the scratch is made");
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
    symlink("absent", src.join(".#recorder.rs")).expect("the lock link is made");
    symlink("absent", src.join(".lock")).expect("the hidden link is made");
    let found = sources(&scratch).expect("the tree reads");
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        ["src/.hidden.rs", "src/section.rs", "src/tools/recorder.rs"]
    );

    let looped = std::io::Error::from_raw_os_error(libc::ELOOP).to_string();
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT).to_string();
    for (name, to, refusal) in [
        (
            "module",
            "tools",
            "the entry is neither a regular file nor a directory",
        ),
        ("gone", "absent", absent.as_str()),
        ("turn", "turn", looped.as_str()),
    ] {
        let link = src.join(name);
        symlink(to, &link).expect("the link is made");
        assert_eq!(sources(&scratch), Err(format!("src/{name}: {refusal}")));
        fs::remove_file(&link).expect("the link is removed");
    }

    let linked = src.join("linked.rs");
    symlink("tools/recorder.rs", &linked).expect("the link is made");
    assert_eq!(
        sources(&scratch),
        Err("src/linked.rs: the entry is neither a regular file nor a directory".to_owned())
    );
    assert_eq!(read_source(&linked), Err(looped));
    fs::remove_file(&linked).expect("the link is removed");

    let pipe = src.join("pipe.rs");
    let name = std::ffi::CString::new(pipe.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(
        sources(&scratch),
        Err("src/pipe.rs: the entry is neither a regular file nor a directory".to_owned())
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    let reader = {
        let pipe = pipe.clone();
        std::thread::spawn(move || sender.send(read_source(&pipe)))
    };
    let refused = receiver.recv_timeout(Duration::from_secs(30));
    if refused == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !reader.is_finished() && std::time::Instant::now() < until {
            let _ = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe);
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if reader.is_finished() {
        let _ = reader.join();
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
        sources(&scratch),
        Err("src: the source directory is a link or no directory".to_owned())
    );
    fs::remove_dir_all(&scratch).expect("the scratch is removed");
}

#[cfg(target_os = "linux")]
#[test]
fn the_harness_writes_its_help_on_standard_error_where_it_started_without_standard_output() {
    use std::process::Command;
    use std::time::Duration;

    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let started = |closed: &str| {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &format!("exec \"$@\"{closed}"), "sh"])
            .arg(env!("CARGO_BIN_EXE_kestrike-tools"))
            .arg(&top)
            .args(["chaos-run-scenario", "--help"])
            .env_clear();
        crate::restart::bounded(command, Duration::from_secs(60))
    };
    let open = started("");
    assert_eq!(open.status.code(), Some(2), "{open:?}");
    assert!(
        open.stdout.starts_with(b"usage: chaos-run-scenario "),
        "{open:?}"
    );
    assert!(open.stderr.is_empty(), "{open:?}");
    let closed = started(" 1>&-");
    assert_eq!(
        (closed.status.code(), &closed.stdout, &closed.stderr),
        (Some(2), &Vec::new(), &open.stdout),
        "the help goes to standard error where descriptor 1 was closed at the start"
    );
    let neither = started(" 1>&- 2>&-");
    assert_eq!(
        neither.status.code(),
        Some(2),
        "the harness exits 2 where descriptors 1 and 2 were closed at the start"
    );
}
