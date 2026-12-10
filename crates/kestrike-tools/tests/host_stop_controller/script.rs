//! The controller's Rust source, read with the crate's lexer: its calls go through `Controller::aws`
//! as the five calls alone, `Controller::aws` reaches the seam once, the seam `System` is named once,
//! in the tool's root, the one `launch` call stands in `src/host_stop/seam.rs`, the one
//! `Command::new` stands in `src/host_stop/launch.rs`, and no other way to start a process or open a
//! connection stands in the source. The scans check source sites; that a call starts one child is
//! the launch cases' to show.
//!
//! The scanned source is each production file under `src/host_stop/`, `src/host_stop_controller/`,
//! `src/gameday/` and the tool's root `src/tools/host_stop_controller/`: every `.rs` file there but
//! the unit test files (`*_tests.rs`) and the two test-only files `src/gameday/test_support.rs` and
//! `src/gameday/window_controls.rs`, which `src/gameday/mod.rs` declares under `cfg(test)`. A `use` item
//! names no call, so the counts below pass over the tokens between `use` and its `;`.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::rust_text::{Lexeme, lexemes};

/// The five calls, each as its first two words.
const FIVE: [(&str, &str); 5] = [
    ("cloudwatch", "describe-alarms"),
    ("ec2", "describe-instance-status"),
    ("ec2", "describe-instances"),
    ("ec2", "stop-instances"),
    ("sts", "get-caller-identity"),
];

/// The test-only files the scan passes over, by their paths below the package.
const TEST_ONLY: [&str; 2] = [
    "src/gameday/test_support.rs",
    "src/gameday/window_controls.rs",
];

const DIRECTORIES: [&str; 4] = [
    "src/host_stop",
    "src/host_stop_controller",
    "src/gameday",
    "src/tools/host_stop_controller",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

/// One scanned file: its path below the package and its tokens.
#[derive(Clone, Debug)]
struct Source {
    path: String,
    tokens: Vec<Token>,
}

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The tokens of `text`: identifiers, the contents of string literals and every other character
/// outside whitespace, comments, char literals and numbers.
pub(crate) fn tokens(text: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut at = 0;
    for (kind, start, end) in lexemes(text) {
        code(&text[at..start], &mut found);
        if kind == Lexeme::String {
            let literal = &text[start..end];
            let open = literal
                .find('"')
                .expect("a string literal opens with a quote");
            let close = literal
                .rfind('"')
                .expect("a string literal closes with a quote");
            found.push(Token::Str(literal[open + 1..close].to_owned()));
        }
        at = end;
    }
    code(&text[at..], &mut found);
    found
}

fn code(text: &str, found: &mut Vec<Token>) {
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            let mut end = start + c.len_utf8();
            while let Some(&(at, next)) = chars.peek() {
                if !(next.is_alphanumeric() || next == '_') {
                    break;
                }
                end = at + next.len_utf8();
                chars.next();
            }
            if !c.is_ascii_digit() {
                found.push(Token::Ident(text[start..end].to_owned()));
            }
        } else if !c.is_whitespace() {
            found.push(Token::Punct(c));
        }
    }
}

/// The scanned files, in the order of their paths.
fn scanned() -> Vec<Source> {
    fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("the directory lists") {
            let path = entry.expect("the directory lists").path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for dir in DIRECTORIES {
        walk(&package().join(dir), &mut files);
    }
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let rel = path
                .strip_prefix(package())
                .expect("under the package")
                .to_string_lossy()
                .into_owned();
            is_scanned(&rel).then(|| Source {
                tokens: tokens(&fs::read_to_string(&path).expect("the source reads")),
                path: rel,
            })
        })
        .collect()
}

/// Whether the file at `rel`, a path below the package, is production source: no unit test file
/// (`*_tests.rs`) and none of [`TEST_ONLY`].
fn is_scanned(rel: &str) -> bool {
    !rel.ends_with("_tests.rs") && !TEST_ONLY.contains(&rel)
}

fn ident(token: Option<&Token>, name: &str) -> bool {
    matches!(token, Some(Token::Ident(found)) if found == name)
}

fn punct(token: Option<&Token>, c: char) -> bool {
    token == Some(&Token::Punct(c))
}

/// The indices of `tokens` outside `use` items.
fn outside_use(tokens: &[Token]) -> Vec<usize> {
    let mut kept = Vec::new();
    let mut inside = false;
    for (at, token) in tokens.iter().enumerate() {
        if !inside && ident(Some(token), "use") {
            inside = true;
        }
        if !inside {
            kept.push(at);
        }
        if inside && punct(Some(token), ';') {
            inside = false;
        }
    }
    kept
}

/// Each place in `sources` where `name` stands as a free call, `name(` not after `.` or `fn`, a
/// path's last name included, with the file's path.
fn free_calls(sources: &[Source], name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in outside_use(t) {
            let before = at.checked_sub(1).map(|b| &t[b]);
            if ident(t.get(at), name)
                && punct(t.get(at + 1), '(')
                && !punct(before, '.')
                && !ident(before, "fn")
            {
                found.push(source.path.clone());
            }
        }
    }
    found
}

/// Each place outside `use` items where the identifier `name` stands, with the file's path.
fn named(sources: &[Source], name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources {
        for at in outside_use(&source.tokens) {
            if ident(source.tokens.get(at), name) {
                found.push(source.path.clone());
            }
        }
    }
    found
}

/// The tokens from the `(` at `open` to its matching `)`, split at the commas at depth one.
fn arguments(t: &[Token], open: usize) -> Vec<Vec<Token>> {
    let mut depth = 0usize;
    let mut args = vec![Vec::new()];
    for token in &t[open..] {
        match token {
            Token::Punct('(' | '[' | '{') => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            Token::Punct(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Token::Punct(',') if depth == 1 => {
                args.push(Vec::new());
                continue;
            }
            _ => {}
        }
        args.last_mut()
            .expect("one argument stands")
            .push(token.clone());
    }
    args
}

/// Whether `t[b]` is `name` bound by `let name =` or `let mut name =`, with or without a type
/// written between the name and the `=`.
fn binds(t: &[Token], b: usize, name: &str) -> bool {
    let before = |back: usize| b.checked_sub(back).and_then(|at| t.get(at));
    let introduced =
        ident(before(1), "let") || (ident(before(1), "mut") && ident(before(2), "let"));
    if !(ident(t.get(b), name) && introduced) {
        return false;
    }
    if punct(t.get(b + 1), '=') {
        return true;
    }
    punct(t.get(b + 1), ':')
        && !punct(t.get(b + 2), ':')
        && (b + 2..t.len())
            .take_while(|&at| !punct(t.get(at), ';'))
            .any(|at| punct(t.get(at), '='))
}

/// The first two string literals in `tokens`.
fn words(tokens: &[Token]) -> Option<(String, String)> {
    let mut strings = tokens.iter().filter_map(|token| match token {
        Token::Str(text) => Some(text.clone()),
        _ => None,
    });
    Some((strings.next()?, strings.next()?))
}

/// A call site's first two words and the name after `Kind::`.
type Site = ((String, String), String);

/// Each `.aws(` call site of `sources`: its first two words and the name after `Kind::`. The first
/// argument is a slice literal or `&` and the name of a binding whose `let` before the site holds the
/// words.
fn call_sites(sources: &[Source]) -> Result<Vec<Site>, String> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 1..t.len() {
            if !(punct(t.get(at - 1), '.') && ident(t.get(at), "aws") && punct(t.get(at + 1), '('))
            {
                continue;
            }
            let args = arguments(t, at + 1);
            let [first, _, kind] = args.as_slice() else {
                return Err(format!(
                    "{}: a call of aws takes three arguments: {args:?}",
                    source.path
                ));
            };
            let words = match first.as_slice() {
                [Token::Punct('&'), Token::Ident(binding)] => {
                    let bound = (0..at).rev().find(|&b| binds(t, b, binding));
                    let Some(bound) = bound else {
                        return Err(format!(
                            "{}: {binding} is bound before its call",
                            source.path
                        ));
                    };
                    let end = (bound..at).find(|&e| punct(t.get(e), ';')).unwrap_or(at);
                    words(&t[bound..end])
                }
                [Token::Punct('&'), Token::Punct('['), ..] => words(first),
                other => return Err(format!("{}: aws is called with {other:?}", source.path)),
            };
            let Some(words) = words else {
                return Err(format!("{}: a call of aws names no two words", source.path));
            };
            let kind = match kind.as_slice() {
                [
                    Token::Ident(kind),
                    Token::Punct(':'),
                    Token::Punct(':'),
                    Token::Ident(name),
                ] if kind == "Kind" => name.clone(),
                other => {
                    return Err(format!(
                        "{}: aws is called with the kind {other:?}",
                        source.path
                    ));
                }
            };
            found.push((words, kind));
        }
    }
    Ok(found)
}

/// The stop request alone among `sites` passes `Kind::Stop`, and every other site passes
/// `Kind::Read`.
fn kinds_rule(sites: &[Site]) -> Result<(), String> {
    let stops: Vec<&String> = sites
        .iter()
        .filter(|(_, kind)| kind != "Read")
        .map(|((_, op), _)| op)
        .collect();
    if stops != ["stop-instances"]
        || sites
            .iter()
            .any(|(_, kind)| kind != "Read" && kind != "Stop")
    {
        return Err(format!("the calls other than reads are {stops:?}"));
    }
    Ok(())
}

/// The five calls' check over `sources`, `Err` naming the first rule that fails.
fn five_calls(sources: &[Source]) -> Result<(), String> {
    let sites = call_sites(sources)?;
    let mut ops: Vec<(String, String)> = sites.iter().map(|(words, _)| words.clone()).collect();
    ops.sort();
    let five: Vec<(String, String)> = FIVE
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
    if ops != five {
        return Err(format!("the call sites name {ops:?}"));
    }
    kinds_rule(&sites)?;
    for source in sources {
        let t = &source.tokens;
        for at in outside_use(t) {
            if !ident(t.get(at), "aws") {
                continue;
            }
            let before = at.checked_sub(1).map(|b| &t[b]);
            let called = punct(before, '.') && punct(t.get(at + 1), '(');
            let defined = ident(before, "fn");
            if !called && !defined {
                return Err(format!(
                    "{}: aws is named other than in a call",
                    source.path
                ));
            }
        }
    }
    let replies = free_calls(sources, "reply");
    if replies != ["src/host_stop_controller/controller.rs"] {
        return Err(format!("the seam's reply is called in {replies:?}"));
    }
    let calls = method_calls(sources, "call");
    if calls != ["src/host_stop/call.rs"] {
        return Err(format!("a seam's call is made in {calls:?}"));
    }
    for source in sources {
        let t = &source.tokens;
        for at in 2..t.len() {
            if punct(t.get(at - 2), ':') && punct(t.get(at - 1), ':') && ident(t.get(at), "call") {
                return Err(format!("{}: a seam's call is named by a path", source.path));
            }
        }
    }
    Ok(())
}

/// Each place in `sources` where `.name(` stands, with the file's path.
fn method_calls(sources: &[Source], name: &str) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 1..t.len() {
            if punct(t.get(at - 1), '.') && ident(t.get(at), name) && punct(t.get(at + 1), '(') {
                found.push(source.path.clone());
            }
        }
    }
    found
}

/// The seam's check over `sources`: `System` is named once, in the tool's root, outside its own
/// file and the layer's list of exports, and `launch` is called once, in the seam's file, and named
/// nowhere else as a value: each other `launch` is a binding, a member, a module or a definition of
/// that name.
fn named_once(sources: &[Source]) -> Result<(), String> {
    let others: Vec<Source> = sources
        .iter()
        .filter(|s| s.path != "src/host_stop/seam.rs" && s.path != "src/host_stop/mod.rs")
        .cloned()
        .collect();
    let system = named(&others, "System");
    if system != ["src/tools/host_stop_controller/mod.rs"] {
        return Err(format!("System is named in {system:?}"));
    }
    let launches = free_calls(sources, "launch");
    if launches != ["src/host_stop/seam.rs"] {
        return Err(format!("launch is called in {launches:?}"));
    }
    for source in sources {
        let t = &source.tokens;
        for at in outside_use(t) {
            if !ident(t.get(at), "launch") {
                continue;
            }
            let before = at.checked_sub(1).map(|b| &t[b]);
            let after = t.get(at + 1);
            let call_or_member = punct(after, '(') || punct(after, '.') || punct(after, ':');
            let binding = ident(before, "let") || ident(before, "mut");
            let access = punct(before, '.') || ident(before, "fn") || ident(before, "mod");
            if !(call_or_member || binding || access) {
                return Err(format!("{}: launch is named as a value", source.path));
            }
        }
    }
    Ok(())
}

/// The names of `libc` whose call starts a program, replaces this one, or loads code, beside every
/// name that starts with `exec`.
const LAUNCHES: [&str; 20] = [
    "fork",
    "vfork",
    "forkpty",
    "daemon",
    "syscall",
    "clone",
    "clone3",
    "execv",
    "execve",
    "execvp",
    "execvpe",
    "execl",
    "execle",
    "execlp",
    "fexecve",
    "posix_spawn",
    "posix_spawnp",
    "system",
    "popen",
    "dlopen",
];

/// The types of the standard library that open a connection.
const NETWORK_TYPES: [&str; 7] = [
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "UnixListener",
    "UnixDatagram",
    "ToSocketAddrs",
];

/// The names of `libc` that open a connection.
const NETWORK_CALLS: [&str; 2] = ["socket", "connect"];

/// The launch's file, which names `process`.
const LAUNCH: &str = "src/host_stop/launch.rs";

/// The tool's root, which names `process` in the one path `crate::process::ignore_file_size_signal`.
const ROOT: &str = "src/tools/host_stop_controller/mod.rs";

/// The items of a library module that a `crate::` path may name, each with the one file the table
/// admits it in, or none where the table admits it in every scanned file. The test of the
/// identifier `process` stands beside the table and refuses a file the table admits.
type Items = &'static [(&'static str, Option<&'static str>)];

/// The library modules the scanned files may name by a `crate::` path. A module with an empty list
/// may be named whole; any other may be named only as one of its listed items, and an item listed
/// with a file only in that file: no module named whole and no item named alone starts a process.
const CRATE_MODULES: [(&str, Items); 14] = [
    ("args", &[]),
    ("classes", &[]),
    ("decimal", &[]),
    ("environ", &[]),
    ("fixtures", &[("close", None)]),
    ("gameday", &[]),
    ("host_stop", &[]),
    ("host_stop_controller", &[]),
    ("json", &[]),
    ("paths", &[]),
    ("plants", &[("files", None)]),
    (
        "process",
        &[
            ("refuse_ignored_sigchld", None),
            ("ignore_file_size_signal", Some(ROOT)),
        ],
    ),
    ("python", &[]),
    ("text", &[]),
];

fn barred(name: &str) -> bool {
    LAUNCHES.contains(&name) || name.starts_with("exec") || NETWORK_CALLS.contains(&name)
}

/// `CACHE_DROPS` groups libc page-cache advice APIs with the kernel's `drop_caches` control.
const CACHE_DROPS: [&str; 5] = [
    "posix_fadvise",
    "posix_fadvise64",
    "madvise",
    "posix_madvise",
    "drop_caches",
];

/// `cache_kept` reports the first identifier equal to a [`CACHE_DROPS`] entry or string literal
/// containing one.
fn cache_kept(sources: &[Source]) -> Result<(), String> {
    for source in sources {
        for token in &source.tokens {
            let named = match token {
                Token::Ident(name) => CACHE_DROPS.contains(&name.as_str()),
                Token::Str(text) => CACHE_DROPS.iter().any(|name| text.contains(name)),
                Token::Punct(_) => false,
            };
            if named {
                return Err(format!("{}: {token:?} drops cached pages", source.path));
            }
        }
    }
    Ok(())
}

/// The process check over `sources`: `Command::new` stands once, in the launch's file, which alone
/// names `process` beside the root's one path `crate::process::ignore_file_size_signal`; no `use`
/// renames an item of `std` or `libc`, renames `launch`, `call` or
/// `reply`, takes a launch of `libc` or takes every name of `libc`; no `libc` call starts a program
/// or loads code, no `.exec(` replaces this one, no connection opens, each `crate::` path names a
/// library module of [`CRATE_MODULES`] by its own name, and no path climbs by `super::super`.
fn one_launch(sources: &[Source]) -> Result<(), String> {
    let mut news = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 0..t.len() {
            let path = |name: &str| {
                ident(t.get(at), name) && punct(t.get(at + 1), ':') && punct(t.get(at + 2), ':')
            };
            let file_size_signal = source.path == ROOT
                && at >= 3
                && ident(t.get(at - 3), "crate")
                && punct(t.get(at - 2), ':')
                && punct(t.get(at - 1), ':')
                && punct(t.get(at + 1), ':')
                && punct(t.get(at + 2), ':')
                && ident(t.get(at + 3), "ignore_file_size_signal");
            if ident(t.get(at), "process") && source.path != LAUNCH && !file_size_signal {
                return Err(format!("{}: process is named", source.path));
            }
            if path("Command") && ident(t.get(at + 3), "new") {
                news.push(source.path.clone());
            }
            if path("libc")
                && let Some(Token::Ident(name)) = t.get(at + 3)
                && barred(name)
            {
                return Err(format!("{}: libc::{name} is called", source.path));
            }
            if path("crate") && !matches!(t.get(at + 3), Some(Token::Ident(_))) {
                return Err(format!(
                    "{}: a crate:: path names no module by its name",
                    source.path
                ));
            }
            if path("super") && ident(t.get(at + 3), "super") {
                return Err(format!("{}: a path climbs by super::super", source.path));
            }
            if path("crate")
                && let Some(Token::Ident(module)) = t.get(at + 3)
            {
                let allowed = CRATE_MODULES.iter().find(|(name, _)| name == module);
                let item = |name: &str| {
                    punct(t.get(at + 4), ':')
                        && punct(t.get(at + 5), ':')
                        && ident(t.get(at + 6), name)
                };
                let admitted = allowed.is_some_and(|(_, items)| {
                    items.is_empty()
                        || items.iter().any(|(only, file)| {
                            item(only) && file.is_none_or(|file| file == source.path)
                        })
                });
                if !admitted {
                    return Err(format!("{}: crate::{module} is named", source.path));
                }
            }
            if path("std") && ident(t.get(at + 3), "net")
                || path("unix") && ident(t.get(at + 3), "net")
            {
                return Err(format!("{}: a network module is named", source.path));
            }
            if let Some(Token::Ident(name)) = t.get(at)
                && NETWORK_TYPES.contains(&name.as_str())
            {
                return Err(format!("{}: {name} is named", source.path));
            }
            if punct(t.get(at), '.') && ident(t.get(at + 1), "exec") && punct(t.get(at + 2), '(') {
                return Err(format!("{}: exec replaces the process", source.path));
            }
        }
        let mut item: Option<Vec<&Token>> = None;
        for token in t {
            if ident(Some(token), "use") {
                item = Some(Vec::new());
            }
            let Some(held) = item.as_mut() else {
                continue;
            };
            held.push(token);
            if punct(Some(token), ';') {
                let renames = held.iter().any(|token| ident(Some(token), "as"));
                let system = held
                    .iter()
                    .any(|token| ident(Some(token), "std") || ident(Some(token), "libc"));
                if renames && system {
                    return Err(format!(
                        "{}: a use item renames an item of std or libc",
                        source.path
                    ));
                }
                let seam = held.iter().any(|token| {
                    ident(Some(token), "launch")
                        || ident(Some(token), "call")
                        || ident(Some(token), "reply")
                });
                if renames && seam {
                    return Err(format!("{}: a use item renames a seam's item", source.path));
                }
                let libc = held.iter().any(|token| ident(Some(token), "libc"));
                let named = held
                    .iter()
                    .any(|token| matches!(token, Token::Ident(name) if barred(name)));
                if libc && named {
                    return Err(format!(
                        "{}: a use item takes a launch of libc",
                        source.path
                    ));
                }
                if libc && held.iter().any(|token| punct(Some(token), '*')) {
                    return Err(format!(
                        "{}: a use item takes every name of libc",
                        source.path
                    ));
                }
                item = None;
            }
        }
    }
    if news != [LAUNCH] {
        return Err(format!("Command::new stands in {news:?}"));
    }
    Ok(())
}

/// The planted libc calls exercise identifier matching; the `/proc/sys/vm/drop_caches` path
/// exercises substring matching in string literals.
#[test]
fn no_call_drops_cached_pages() {
    let sources = scanned();
    assert_eq!(cache_kept(&sources), Ok(()));
    for plant in [
        "fn f(fd: i32) { let _ = unsafe { libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED) }; }\n",
        "fn f(a: *mut c_void, n: usize) { let _ = unsafe { libc::madvise(a, n, 4) }; }\n",
        "fn f() { let _ = std::fs::write(\"/proc/sys/vm/drop_caches\", \"1\"); }\n",
    ] {
        let mut planted = sources.clone();
        planted.push(Source {
            path: "src/gameday/plant.rs".to_owned(),
            tokens: tokens(plant),
        });
        let failed = format!("{:?}", cache_kept(&planted));
        assert!(failed.contains("drops cached pages"), "{plant}: {failed}");
    }
}

/// The calls of the controller through `Controller::aws` are the five calls: the stop request
/// alone passes `Kind::Stop`, which turns the CLI's retries off, and every other call is a read.
/// `aws` is named only in a call or in its definition, `reply` reaches the seam once, from
/// `Controller::aws`, and a seam's `call` is made once, in `reply`.
#[test]
fn the_call_sites_are_the_five_calls() {
    let sources = scanned();
    assert!(
        sources
            .iter()
            .any(|s| s.path == "src/host_stop_controller/controller.rs")
    );
    five_calls(&sources).unwrap_or_else(|failed| panic!("{failed}"));
}

/// The scan passes over the unit test files and the two test-only files by their whole paths, which
/// `src/gameday/mod.rs` declares under `cfg(test)`; a file of either name elsewhere is scanned.
#[test]
fn the_scan_passes_over_the_test_only_files_alone() {
    for rel in TEST_ONLY {
        assert!(!is_scanned(rel), "{rel}");
        let name = rel.rsplit('/').next().expect("a file name");
        let module = name.strip_suffix(".rs").expect("a Rust file");
        let root =
            fs::read_to_string(package().join("src/gameday/mod.rs")).expect("the source reads");
        assert!(
            ["", "pub(crate) "]
                .iter()
                .any(|seen| root.contains(&format!("#[cfg(test)]\n{seen}mod {module};\n"))),
            "{rel} is declared under cfg(test)"
        );
    }
    for rel in [
        "src/host_stop/test_support.rs",
        "src/host_stop_controller/window_controls.rs",
        "src/gameday/more/test_support.rs",
        "src/gameday/window.rs",
    ] {
        assert!(is_scanned(rel), "{rel}");
    }
    assert!(!is_scanned("src/gameday/window_tests.rs"));
    let paths: Vec<String> = scanned().into_iter().map(|source| source.path).collect();
    assert!(paths.iter().any(|path| path == "src/gameday/window.rs"));
    assert!(
        TEST_ONLY
            .iter()
            .all(|rel| !paths.iter().any(|path| path == rel))
    );
}

/// The seam `System` is named once, where the tool's root builds the seam, and the one `launch`
/// call stands in the seam's `call`.
#[test]
fn aws_cli_is_named_once_as_mains_default() {
    named_once(&scanned()).unwrap_or_else(|failed| panic!("{failed}"));
}

/// One `Command::new`, in the launch's file, which alone names `std::process`; no `libc` call that
/// starts a program, replaces this one or loads code, and no network interface.
#[test]
fn one_process_launch_and_no_other_way_out() {
    one_launch(&scanned()).unwrap_or_else(|failed| panic!("{failed}"));
}

/// Each launch written another way, appended to the scanned source as a file of its own or added to
/// the launch's own file or the root's, fails the rule of the process check or of the seam's check
/// that names it. The root's path `crate::process::ignore_file_size_signal` passes in the root and
/// fails in the launch's file and in a file of its own; another item of `process`, the item the
/// launch's file names included, and the module named apart from that path, fail in the root.
#[test]
fn the_scan_sees_a_launch_written_another_way() {
    const PLANT: &str = "src/host_stop/plant.rs";
    const FILE_SIZE: &str = "fn f() { let _ = crate::process::ignore_file_size_signal(); }\n";
    let plants = [
        (
            PLANT,
            "use std::process::Command as Spawn;\n",
            "process is named",
        ),
        (PLANT, "use std::process as p;\n", "process is named"),
        (
            PLANT,
            "fn f() { let _ = std::process::Command::new(\"aws\").spawn(); }\n",
            "process is named",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::posix_spawnp(a, b, c, d, e, g) }; }\n",
            "libc::posix_spawnp is called",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::fork() }; }\n",
            "libc::fork is called",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::forkpty(a, b, c, d) }; }\n",
            "libc::forkpty is called",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::syscall(n) }; }\n",
            "libc::syscall is called",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::daemon(0, 0) }; }\n",
            "libc::daemon is called",
        ),
        (
            PLANT,
            "fn f() { let _ = unsafe { libc::execveat(a, b, c, d, e) }; }\n",
            "libc::execveat is called",
        ),
        (
            PLANT,
            "fn f() { let _ = std::net::TcpStream::connect(\"a:1\"); }\n",
            "a network module is named",
        ),
        (
            PLANT,
            "fn f(record: &mut Record<'_>, call: &Call<'_>) { let _ = launch(record, call); }\n",
            "launch is called in",
        ),
        (
            PLANT,
            "fn f(record: &mut Record<'_>, call: &Call<'_>) { let _ = System.call(record, call); }\n",
            "System is named in",
        ),
        (
            PLANT,
            "fn f() { let run = launch; }\n",
            "launch is named as a value",
        ),
        (
            PLANT,
            "fn f(r: &mut Record<'_>, c: &Call<'_>) { let _ = crate::host_stop::launch(r, c); }\n",
            "launch is called in",
        ),
        (
            PLANT,
            "fn f(r: &mut Record<'_>, c: &Call<'_>) { let _ = super::launch::launch(r, c); }\n",
            "launch is called in",
        ),
        (
            PLANT,
            "use libc::{fork};\nfn f() { let _ = unsafe { fork() }; }\n",
            "a use item takes a launch of libc",
        ),
        (
            PLANT,
            "use libc as c;\nfn f() { let _ = unsafe { c::fork() }; }\n",
            "a use item renames an item of std or libc",
        ),
        (
            PLANT,
            "use libc::*;\nfn f() { let _ = unsafe { fork() }; }\n",
            "a use item takes every name of libc",
        ),
        (
            PLANT,
            "fn f(e: &Environ, d: &Path) { let _ = crate::plants::git::text(e, d, &[]); }\n",
            "crate::plants is named",
        ),
        (
            LAUNCH,
            "fn f(c: &mut Child) { let _ = crate::process::exited_within(c, Duration::ZERO, None); }\n",
            "crate::process is named",
        ),
        (
            ROOT,
            "fn f(c: &mut Command) { let _ = crate::process::spawned(c); }\n",
            "crate::process is named",
        ),
        (
            ROOT,
            "use crate::process;\nfn f() { let _ = process::ignore_file_size_signal(); }\n",
            "crate::process is named",
        ),
        (
            ROOT,
            "fn f() { let _ = process::ignore_file_size_signal(); }\n",
            "mod.rs: process is named",
        ),
        (
            ROOT,
            "fn f() { let _ = crate::process::refuse_ignored_sigchld(); }\n",
            "mod.rs: process is named",
        ),
        (PLANT, FILE_SIZE, "crate::process is named"),
        (LAUNCH, FILE_SIZE, "crate::process is named"),
        (
            PLANT,
            "use crate::{plants::git};\n",
            "a crate:: path names no module by its name",
        ),
        (
            PLANT,
            "fn f(e: &Environ, d: &Path) { let _ = super::super::plants::git::text(e, d, &[]); }\n",
            "a path climbs by super::super",
        ),
        (
            PLANT,
            "use super::seam::launch as start;\n",
            "a use item renames a seam's item",
        ),
        (
            LAUNCH,
            "fn f() { let _ = Command::new(\"git\"); }\n",
            "Command::new stands in",
        ),
        (
            LAUNCH,
            "fn f(c: &mut Command) { let _ = c.exec(); }\n",
            "exec replaces the process",
        ),
    ];
    let sources = scanned();
    assert_eq!(one_launch(&sources), Ok(()));
    assert_eq!(named_once(&sources), Ok(()));
    let mut admitted = sources.clone();
    admitted.push(Source {
        path: ROOT.to_owned(),
        tokens: tokens(FILE_SIZE),
    });
    assert_eq!(
        one_launch(&admitted),
        Ok(()),
        "the root names the one item of process"
    );
    for (path, plant, rule) in plants {
        let mut planted = sources.clone();
        planted.push(Source {
            path: path.to_owned(),
            tokens: tokens(plant),
        });
        let failed = format!("{:?} {:?}", one_launch(&planted), named_once(&planted));
        assert!(failed.contains(rule), "{plant}: {failed}");
    }
    for (site, rule) in [
        (
            "fn f(&mut self) { let _ = self.aws(&[\"ec2\", \"start-instances\"], None, Kind::Read); }\n",
            "the call sites name",
        ),
        (
            "fn f(s: &mut System, r: &mut Record<'_>, c: &Call<'_>) { let _ = crate::host_stop::reply(s, r, c); }\n",
            "the seam's reply is called in",
        ),
        (
            "fn f(s: &mut dyn Seam, r: &mut Record<'_>, c: &Call<'_>) { let _ = Seam::call(s, r, c); }\n",
            "a seam's call is named by a path",
        ),
        (
            "fn f(s: &mut dyn Seam, r: &mut Record<'_>, c: &Call<'_>) { let _ = s.call(r, c); }\n",
            "a seam's call is made in",
        ),
        (
            "fn f(&mut self) { let run = aws; }\n",
            "aws is named other than in a call",
        ),
    ] {
        let mut calls = sources.clone();
        calls.push(Source {
            path: "src/host_stop_controller/plant.rs".to_owned(),
            tokens: tokens(site),
        });
        let failed = format!("{:?}", five_calls(&calls));
        assert!(failed.contains(rule), "{site}: {failed}");
    }
    let typed = Source {
        path: "src/host_stop_controller/plant.rs".to_owned(),
        tokens: tokens(
            "fn f(&mut self) { let argv: Vec<&str> = vec![\"ec2\", \"describe-instances\"]; \
             let _ = self.aws(&argv, None, Kind::Read); }\n",
        ),
    };
    assert_eq!(
        call_sites(&[typed]),
        Ok(vec![(
            ("ec2".to_owned(), "describe-instances".to_owned()),
            "Read".to_owned()
        )]),
        "a binding with its type written names its words"
    );
    let sites = call_sites(&sources).expect("the call sites read");
    for (from, to, rule) in [
        ("Stop", "Read", "the calls other than reads are []"),
        ("Read", "Stop", "the calls other than reads are"),
    ] {
        let mut kinds = sites.clone();
        let site = kinds
            .iter_mut()
            .find(|((_, op), kind)| kind == from && (from == "Stop") == (op == "stop-instances"))
            .expect("a site of that kind stands");
        site.1 = to.to_owned();
        let failed = format!("{:?}", kinds_rule(&kinds));
        assert!(failed.contains(rule), "{from} to {to}: {failed}");
    }
}

/// The first statement of the tool root's `run` on Linux, after its `use` items, installs the signal
/// record's handlers, `if let Err(error) = install(&DELIVERED)`.
fn installs_first(source: &Source) -> Result<(), String> {
    let t = &source.tokens;
    let start = (0..t.len())
        .find(|&at| ident(t.get(at), "fn") && ident(t.get(at + 1), "run"))
        .ok_or("the root holds no fn run")?;
    let open = (start..t.len())
        .find(|&at| punct(t.get(at), '{'))
        .ok_or("fn run has no body")?;
    let kept = outside_use(t);
    let first = kept
        .into_iter()
        .find(|&at| at > open)
        .ok_or("fn run's body is empty")?;
    let expected = [
        Token::Ident("if".to_owned()),
        Token::Ident("let".to_owned()),
        Token::Ident("Err".to_owned()),
        Token::Punct('('),
        Token::Ident("error".to_owned()),
        Token::Punct(')'),
        Token::Punct('='),
        Token::Ident("install".to_owned()),
        Token::Punct('('),
        Token::Punct('&'),
        Token::Ident("DELIVERED".to_owned()),
        Token::Punct(')'),
    ];
    if t.get(first..first + expected.len()) == Some(&expected[..]) {
        Ok(())
    } else {
        Err(format!(
            "fn run starts with {:?}",
            t.get(first..first + expected.len())
        ))
    }
}

/// The tool's root installs the signal record's handlers as the first statement of its `run`, ahead
/// of the argument reading and of every other act of the run; a `run` that reads the environment
/// first fails the scan.
#[test]
fn the_roots_first_statement_installs_the_handlers() {
    let root = scanned()
        .into_iter()
        .find(|source| source.path == "src/tools/host_stop_controller/mod.rs")
        .expect("the root is scanned");
    installs_first(&root).unwrap_or_else(|failed| panic!("{failed}"));
    let planted = Source {
        path: root.path.clone(),
        tokens: tokens(
            "pub fn run(top: &Path, args: &[OsString]) -> u8 {\n    use std::io;\n    \
             let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();\n    \
             if let Err(error) = install(&DELIVERED) {\n        return 2;\n    }\n    0\n}\n",
        ),
    };
    assert!(installs_first(&planted).is_err());
}

/// The root's `run` sets the panic hook ahead of its call of `entry`.
fn hooks_before_entry(source: &Source) -> Result<(), String> {
    let t = &source.tokens;
    let hook = (0..t.len()).find(|&at| ident(t.get(at), "set_hook") && punct(t.get(at + 1), '('));
    let entry = (1..t.len()).find(|&at| {
        ident(t.get(at), "entry") && punct(t.get(at + 1), '(') && !ident(t.get(at - 1), "fn")
    });
    match (hook, entry) {
        (Some(hook), Some(entry)) if hook < entry => Ok(()),
        other => Err(format!("set_hook and the call of entry stand at {other:?}")),
    }
}

/// The tool's root sets its silent panic hook before it calls the command's entry, so a panic the
/// entry catches is reported by the entry's line alone; a root that calls the entry first, or sets
/// no hook, fails the scan.
#[test]
fn the_root_sets_the_panic_hook_before_the_entry() {
    let root = scanned()
        .into_iter()
        .find(|source| source.path == "src/tools/host_stop_controller/mod.rs")
        .expect("the root is scanned");
    hooks_before_entry(&root).unwrap_or_else(|failed| panic!("{failed}"));
    for planted in [
        "fn run() -> u8 { let code = entry(&command, &mut cx); std::panic::set_hook(Box::new(|_| {})); code }\n",
        "fn run() -> u8 { entry(&command, &mut cx) }\n",
    ] {
        let source = Source {
            path: root.path.clone(),
            tokens: tokens(planted),
        };
        assert!(hooks_before_entry(&source).is_err(), "{planted}");
    }
}

/// The names whose call removes or renames a directory entry.
const NAME_CHANGES: [&str; 7] = [
    "rmdir",
    "remove_dir",
    "remove_dir_all",
    "rename",
    "renameat",
    "renameat2",
    "unlinkat",
];

/// Each call of a name of [`NAME_CHANGES`] in `sources`, as a method or a free call, with the
/// file's path. A definition `fn name(` is no call.
fn name_changes(sources: &[Source]) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in outside_use(t) {
            let before = at.checked_sub(1).map(|b| &t[b]);
            let called = punct(t.get(at + 1), '(') && !ident(before, "fn");
            if let Some(name) = NAME_CHANGES.iter().find(|name| ident(t.get(at), name))
                && called
            {
                found.push((source.path.clone(), *name));
            }
        }
    }
    found
}

/// A `restore` and a `seal` that hold the lock of the directory at the name rely on the run's
/// `rmdir` as the controller's one removal of a directory, with no rename beside it: the scanned
/// sources call `rmdir` once, in the run, and `remove_dir` once, in the file step's default. The
/// scan counts call sites by name; the cases of the lock show that the run's site runs under its
/// lock. A planted second removal and a planted rename each add a site.
#[test]
fn the_runs_rmdir_is_the_one_removal_of_a_directory_and_nothing_renames_one() {
    let sources = scanned();
    let sites = [
        ("src/host_stop/files.rs".to_owned(), "remove_dir"),
        ("src/host_stop_controller/run.rs".to_owned(), "rmdir"),
    ];
    assert_eq!(name_changes(&sources), sites);
    for (planted, name) in [
        (
            "fn f(p: &Path) { let _ = std::fs::remove_dir(p); }\n",
            "remove_dir",
        ),
        (
            "fn f(c: &Controller) { let _ = c.cx.files.rmdir(p); }\n",
            "rmdir",
        ),
        ("fn f() { let _ = unsafe { libc::rmdir(p) }; }\n", "rmdir"),
        (
            "fn f(a: &Path, b: &Path) { let _ = std::fs::rename(a, b); }\n",
            "rename",
        ),
        (
            "fn f() { let _ = unsafe { libc::renameat2(a, b, c, d, 0) }; }\n",
            "renameat2",
        ),
        (
            "fn f() { let _ = unsafe { libc::unlinkat(a, b, libc::AT_REMOVEDIR) }; }\n",
            "unlinkat",
        ),
    ] {
        let mut with = sources.clone();
        let path = "src/host_stop_controller/seal.rs";
        let seal = with.iter_mut().find(|source| source.path == path);
        seal.expect("the seal is scanned")
            .tokens
            .extend(tokens(planted));
        let mut expected = sites.to_vec();
        expected.push((path.to_owned(), name));
        assert_eq!(name_changes(&with), expected, "{planted}");
    }
}
