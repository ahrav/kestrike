use std::collections::BTreeSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::host_stop_controller::script::{Token, tokens};

const DIRECTORIES: [&str; 2] = ["src/fis_controller", "src/hardware_host"];

const ROOT: &str = "src/tools/fis_controller.rs";

const SHAPES: [(&str, &str); 9] = [
    ("ec2", "describe-volume-status"),
    ("ec2", "describe-volumes"),
    ("fis", "create-experiment-template"),
    ("fis", "delete-experiment-template"),
    ("fis", "get-experiment"),
    ("fis", "list-experiment-templates"),
    ("fis", "list-experiments"),
    ("fis", "start-experiment"),
    ("fis", "stop-experiment"),
];

const LAUNCHES: [(&str, &str); 4] = [
    ("src/fis_controller/aws.rs", "child"),
    ("src/fis_controller/judge.rs", "judge"),
    ("src/fis_controller/lane_case.rs", "start"),
    ("src/hardware_host/launch.rs", "git_revision"),
];

const BARRED: [&str; 9] = [
    "fork",
    "vfork",
    "clone",
    "clone3",
    "syscall",
    "posix_spawn",
    "posix_spawnp",
    "system",
    "popen",
];

/// A request's service and verb, each `None` where no literal gives it.
type Shape = (Option<String>, Option<String>);

type Launch = (String, String);

struct Source {
    path: String,
    tokens: Vec<Token>,
}

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn sources() -> (Vec<(String, String)>, Vec<String>) {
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
    let mut files = vec![package().join(ROOT)];
    for dir in DIRECTORIES {
        walk(&package().join(dir), &mut files);
    }
    files.sort();
    let (mut scanned, mut unit) = (Vec::new(), Vec::new());
    for path in files {
        let rel = path
            .strip_prefix(package())
            .expect("under the package")
            .to_string_lossy()
            .into_owned();
        if rel.ends_with("_tests.rs") {
            unit.push(rel);
        } else {
            let text = fs::read_to_string(&path).expect("the source reads");
            scanned.push((rel, text));
        }
    }
    (scanned, unit)
}

/// Whether a scanned file names `unit`'s file in a `#[path]` behind `#[cfg(test)]` one or two lines
/// above it.
fn test_only(sources: &[(String, String)], unit: &str) -> bool {
    let file = unit.rsplit('/').next().expect("a file name");
    let quoted = format!("\"{file}\"");
    sources.iter().any(|(_, text)| {
        let lines: Vec<&str> = text.lines().collect();
        lines.iter().enumerate().any(|(at, line)| {
            line.contains("#[path")
                && line.contains(&quoted)
                && lines[at.saturating_sub(2)..at]
                    .iter()
                    .any(|above| above.trim() == "#[cfg(test)]")
        })
    })
}

fn parsed(sources: &[(String, String)]) -> Vec<Source> {
    sources
        .iter()
        .map(|(path, text)| Source {
            path: path.clone(),
            tokens: tokens(text),
        })
        .collect()
}

fn ident(token: Option<&Token>, name: &str) -> bool {
    matches!(token, Some(Token::Ident(found)) if found == name)
}

fn punct(token: Option<&Token>, c: char) -> bool {
    token == Some(&Token::Punct(c))
}

fn name(token: Option<&Token>) -> Option<&str> {
    match token {
        Some(Token::Ident(name)) => Some(name),
        _ => None,
    }
}

fn opens(token: &Token) -> bool {
    matches!(token, Token::Punct('(' | '[' | '{'))
}

fn closes(token: &Token) -> bool {
    matches!(token, Token::Punct(')' | ']' | '}'))
}

/// `close` returns `t.len()` where the group stays open to the end of `t`.
fn close(t: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in t.iter().enumerate().skip(open) {
        if opens(token) {
            depth += 1;
        } else if closes(token) {
            depth -= 1;
            if depth == 0 {
                return at;
            }
        }
    }
    t.len()
}

/// A comma inside a nested group belongs to its item.
fn items(t: &[Token], open: usize) -> Vec<Range<usize>> {
    let end = close(t, open);
    let mut found = Vec::new();
    let (mut depth, mut start) = (0usize, open + 1);
    for at in open + 1..end {
        if opens(&t[at]) {
            depth += 1;
        } else if closes(&t[at]) {
            depth -= 1;
        } else if depth == 0 && punct(t.get(at), ',') {
            found.push(start..at);
            start = at + 1;
        }
    }
    if start < end {
        found.push(start..end);
    }
    found
}

fn enclosing(t: &[Token], at: usize) -> Option<usize> {
    (0..at)
        .rev()
        .find(|&f| ident(t.get(f), "fn") && name(t.get(f + 1)).is_some())
}

/// `parameters` indexes a method's explicit parameters by their argument positions at a call.
fn parameters(t: &[Token], f: usize) -> (Vec<String>, bool) {
    let mut open = f + 2;
    if punct(t.get(open), '<') {
        let mut depth = 0usize;
        while open < t.len() {
            if punct(t.get(open), '<') {
                depth += 1;
            } else if punct(t.get(open), '>') {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            open += 1;
        }
        open += 1;
    }
    assert!(punct(t.get(open), '('), "a function's parameters open");
    let mut method = false;
    let names = items(t, open)
        .into_iter()
        .filter_map(|range| {
            let words: Vec<&str> = t[range]
                .iter()
                .take_while(|token| !punct(Some(token), ':'))
                .filter_map(|token| name(Some(token)))
                .filter(|word| *word != "mut")
                .collect();
            match words.as_slice() {
                ["self"] => {
                    method = true;
                    None
                }
                [] => None,
                [.., last] => Some((*last).to_owned()),
            }
        })
        .collect();
    (names, method)
}

/// `outside` counts nesting from `from`: a close at depth zero ends the search with `None`.
fn outside(t: &[Token], from: usize, to: usize, c: char) -> Option<usize> {
    let mut depth = 0usize;
    for at in from..to.min(t.len()) {
        if opens(&t[at]) {
            depth += 1;
        } else if closes(&t[at]) {
            depth = depth.checked_sub(1)?;
        } else if depth == 0 && punct(t.get(at), c) {
            return Some(at);
        }
    }
    None
}

enum Bound {
    Absent,
    Resolved(Range<usize>),
    Opaque,
}

const KEEPING: [&str; 6] = ["extend", "push", "iter", "as_deref", "len", "clone"];

fn changed(t: &[Token], from: usize, at: usize, wanted: &str) -> bool {
    (from..at).any(|w| {
        let before = t.get(w.wrapping_sub(1));
        ident(t.get(w), wanted)
            && !punct(before, '.')
            && !ident(before, "let")
            && !ident(before, "mut")
            && (punct(t.get(w + 1), '[')
                || (punct(t.get(w + 1), '=') && !punct(t.get(w + 2), '='))
                || (punct(t.get(w + 1), '.')
                    && name(t.get(w + 2)).is_some_and(|method| !KEEPING.contains(&method))))
    })
}

fn closure_bound(t: &[Token], f: usize, at: usize, wanted: &str) -> bool {
    let pipes: Vec<usize> = (f..at).filter(|&p| punct(t.get(p), '|')).collect();
    pipes.chunks(2).any(
        |pair| matches!(pair, [open, end] if (open + 1..*end).any(|w| ident(t.get(w), wanted))),
    )
}

/// The `let` statement ends ahead of `at`, so a name read inside its own initializer, as in
/// `let fixed = fixed.iter()`, resolves to the earlier binding or the parameter. For a tuple
/// pattern, `binding` returns the item at `wanted`'s position only when one parenthesized group
/// spans the whole initializer.
fn binding(t: &[Token], f: usize, at: usize, wanted: &str) -> Bound {
    for l in (f..at).rev() {
        if !ident(t.get(l), "let") {
            continue;
        }
        let mutable = ident(t.get(l + 1), "mut");
        let p = if mutable { l + 2 } else { l + 1 };
        let place = if punct(t.get(p), '(') {
            let named = items(t, p).into_iter().position(|item| {
                t[item].iter().rev().find_map(|token| name(Some(token))) == Some(wanted)
            });
            let Some(place) = named else { continue };
            Some(place)
        } else if ident(t.get(p), wanted) {
            None
        } else {
            continue;
        };
        let Some(equals) = outside(t, p, at, '=') else {
            continue;
        };
        let Some(end) = outside(t, equals + 1, at, ';') else {
            continue;
        };
        if mutable && changed(t, end, at, wanted) {
            return Bound::Opaque;
        }
        let initializer = equals + 1..end;
        return match place {
            None => Bound::Resolved(initializer),
            Some(place)
                if punct(t.get(initializer.start), '(')
                    && close(t, initializer.start) + 1 == initializer.end =>
            {
                items(t, initializer.start)
                    .into_iter()
                    .nth(place)
                    .map_or(Bound::Opaque, Bound::Resolved)
            }
            Some(_) => Bound::Opaque,
        };
    }
    Bound::Absent
}

/// A parameter takes its value from the argument at its place in each call of its function's name
/// across `sources`.
fn meant(sources: &[Source], file: usize, at: usize, wanted: &str) -> Vec<(usize, Range<usize>)> {
    let t = &sources[file].tokens;
    let Some(f) = enclosing(t, at) else {
        return Vec::new();
    };
    if closure_bound(t, f, at, wanted) {
        return Vec::new();
    }
    match binding(t, f, at, wanted) {
        Bound::Resolved(initializer) => return vec![(file, initializer)],
        Bound::Opaque => return Vec::new(),
        Bound::Absent => {}
    }
    let (names, method) = parameters(t, f);
    let Some(place) = names.iter().position(|p| p == wanted) else {
        return Vec::new();
    };
    let callee = name(t.get(f + 1)).expect("a function is named");
    let mut found = Vec::new();
    for (other, source) in sources.iter().enumerate() {
        let u = &source.tokens;
        for c in 1..u.len() {
            if ident(u.get(c), callee)
                && punct(u.get(c + 1), '(')
                && !ident(u.get(c - 1), "fn")
                && punct(u.get(c - 1), '.') == method
            {
                found.extend(
                    items(u, c + 1)
                        .into_iter()
                        .nth(place)
                        .map(|arg| (other, arg)),
                );
            }
        }
    }
    found
}

fn stripped(t: &[Token], mut range: Range<usize>) -> Range<usize> {
    while range.start < range.end
        && (punct(t.get(range.start), '&')
            || punct(t.get(range.start), '*')
            || ident(t.get(range.start), "mut"))
    {
        range.start += 1;
    }
    range
}

fn word(sources: &[Source], file: usize, range: Range<usize>, depth: usize) -> Vec<Option<String>> {
    let t = &sources[file].tokens;
    let range = stripped(t, range);
    if depth > 16 {
        return vec![None];
    }
    match &t[range.clone()] {
        [Token::Str(text)] => vec![Some(text.clone())],
        [Token::Ident(wanted)] => {
            let meant = meant(sources, file, range.start, wanted);
            if meant.is_empty() {
                return vec![None];
            }
            meant
                .into_iter()
                .flat_map(|(file, range)| word(sources, file, range, depth + 1))
                .collect()
        }
        [
            Token::Ident(kind),
            Token::Punct(':'),
            Token::Punct(':'),
            Token::Ident(from),
            Token::Punct('('),
            ..,
        ] if kind == "Text" && from == "from" && close(t, range.start + 4) + 1 == range.end => {
            match items(t, range.start + 4).as_slice() {
                [only] => word(sources, file, only.clone(), depth + 1),
                _ => vec![None],
            }
        }
        _ => vec![None],
    }
}

/// A name followed by methods, such as `fixed.iter()`, takes the sequence that name holds.
fn sequence(sources: &[Source], file: usize, range: Range<usize>, depth: usize) -> Vec<Shape> {
    let t = &sources[file].tokens;
    let range = stripped(t, range);
    if depth > 16 || range.is_empty() {
        return vec![(None, None)];
    }
    let at = range.start;
    let open = if punct(t.get(at), '[') {
        Some(at)
    } else if ident(t.get(at), "vec") && punct(t.get(at + 1), '!') && punct(t.get(at + 2), '[') {
        Some(at + 2)
    } else {
        None
    };
    if let Some(open) = open {
        let listed = items(t, open);
        let nth = |n: usize| {
            listed.get(n).map_or(vec![None], |item| {
                word(sources, file, item.clone(), depth + 1)
            })
        };
        let (first, second) = (nth(0), nth(1));
        return first
            .iter()
            .flat_map(|a| second.iter().map(move |b| (a.clone(), b.clone())))
            .collect();
    }
    let Some(head) = name(t.get(at)) else {
        return vec![(None, None)];
    };
    let meant = meant(sources, file, at, head);
    if meant.is_empty() {
        return vec![(None, None)];
    }
    meant
        .into_iter()
        .flat_map(|(file, range)| sequence(sources, file, range, depth + 1))
        .collect()
}

fn requests(sources: &[Source]) -> BTreeSet<Shape> {
    let mut found = BTreeSet::new();
    for (file, source) in sources.iter().enumerate() {
        let t = &source.tokens;
        for at in 1..t.len() {
            if ident(t.get(at), "words")
                && punct(t.get(at + 1), '(')
                && !punct(t.get(at - 1), '.')
                && !ident(t.get(at - 1), "fn")
            {
                let first = items(t, at + 1)
                    .into_iter()
                    .next()
                    .unwrap_or(at + 2..at + 2);
                found.extend(sequence(sources, file, first, 0));
            }
        }
    }
    found
}

fn launches(sources: &[Source]) -> Vec<Launch> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 0..t.len() {
            let new = ident(t.get(at), "Command")
                && punct(t.get(at + 1), ':')
                && punct(t.get(at + 2), ':')
                && ident(t.get(at + 3), "new");
            let method = at > 0 && punct(t.get(at - 1), '.');
            let barred = name(t.get(at)).is_some_and(|called| {
                let of_libc = at > 2
                    && ident(t.get(at - 3), "libc")
                    && punct(t.get(at - 2), ':')
                    && punct(t.get(at - 1), ':');
                (method && called == "exec" && punct(t.get(at + 1), '('))
                    || (of_libc && (BARRED.contains(&called) || called.starts_with("exec")))
            });
            if new || barred {
                let holder = enclosing(t, at).and_then(|f| name(t.get(f + 1)));
                found.push((source.path.clone(), holder.unwrap_or_default().to_owned()));
            }
        }
    }
    found.sort();
    found
}

const SENDERS: [(&str, bool, usize); 4] = [
    ("ask", false, 3),
    ("call", false, 3),
    ("call", true, 1),
    ("starts", true, 1),
];

fn defines_words(sources: &[Source], callee: &str) -> bool {
    sources.iter().any(|source| {
        let t = &source.tokens;
        (0..t.len()).any(|f| {
            ident(t.get(f), "fn")
                && ident(t.get(f + 1), callee)
                && (f..t.len())
                    .find(|&open| punct(t.get(open), '{'))
                    .is_some_and(|open| {
                        (open..close(t, open)).any(|w| {
                            ident(t.get(w), "words")
                                && punct(t.get(w + 1), '(')
                                && !punct(t.get(w - 1), '.')
                                && !ident(t.get(w - 1), "fn")
                        })
                    })
        })
    })
}

/// `sourced` returns one entry per origin: `None` for a call of `words` or of a function that calls
/// it, else the origin's file and token; `seen` ends a cycle through a forwarding parameter.
fn sourced(
    sources: &[Source],
    file: usize,
    range: Range<usize>,
    seen: &mut BTreeSet<(usize, usize)>,
) -> Vec<Option<(usize, usize)>> {
    let t = &sources[file].tokens;
    let range = stripped(t, range);
    if range.is_empty() || !seen.insert((file, range.start)) {
        return Vec::new();
    }
    let mut at = range.start;
    if ident(t.get(at), "self") && punct(t.get(at + 1), '.') {
        at += 2;
    }
    let Some(head) = name(t.get(at)) else {
        return vec![Some((file, at))];
    };
    if punct(t.get(at + 1), '(') {
        let called = head == "words" || defines_words(sources, head);
        return vec![(!called).then_some((file, at))];
    }
    let meant = meant(sources, file, at, head);
    if meant.is_empty() {
        return vec![Some((file, at))];
    }
    meant
        .into_iter()
        .flat_map(|(file, range)| sourced(sources, file, range, seen))
        .collect()
}

fn sends(sources: &[Source]) -> Vec<Launch> {
    let mut found = Vec::new();
    for (file, source) in sources.iter().enumerate() {
        let t = &source.tokens;
        for at in 1..t.len() {
            let method = punct(t.get(at - 1), '.');
            let Some(&(_, _, place)) = SENDERS
                .iter()
                .find(|(callee, by_method, _)| ident(t.get(at), callee) && *by_method == method)
            else {
                continue;
            };
            if !punct(t.get(at + 1), '(') || ident(t.get(at - 1), "fn") {
                continue;
            }
            let origins = items(t, at + 1)
                .into_iter()
                .nth(place)
                .map_or_else(Vec::new, |words| {
                    sourced(sources, file, words, &mut BTreeSet::new())
                });
            let mut offending: Vec<(usize, usize)> = origins.into_iter().flatten().collect();
            if offending.is_empty() && items(t, at + 1).len() <= place {
                offending.push((file, at));
            }
            for (file, at) in offending {
                let t = &sources[file].tokens;
                let holder = enclosing(t, at).and_then(|f| name(t.get(f + 1)));
                found.push((
                    sources[file].path.clone(),
                    holder.unwrap_or_default().to_owned(),
                ));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

const WHOLE: [&str; 10] = [
    "args",
    "environ",
    "fis_controller",
    "hardware_host",
    "hardware_lane",
    "json",
    "paths",
    "python",
    "shell",
    "text",
];

const ITEMS: [(&str, &str); 28] = [
    ("fixtures", "close"),
    ("host_stop", "DELIVERED"),
    ("host_stop", "Delivered"),
    ("host_stop", "Disk"),
    ("host_stop", "Ended"),
    ("host_stop", "Files"),
    ("host_stop", "Interrupted"),
    ("host_stop", "Links"),
    ("host_stop", "Record"),
    ("host_stop", "SLICE"),
    ("host_stop", "Seam"),
    ("host_stop", "Signal"),
    ("host_stop", "System"),
    ("host_stop", "find"),
    ("host_stop", "install_each"),
    ("host_stop", "output"),
    ("host_stop", "self"),
    ("host_stop", "sleep"),
    ("host_stop", "sync_directory"),
    ("host_stop_controller", "Fault"),
    ("host_stop_controller", "list_repr"),
    ("host_stop_controller", "os_error_class"),
    ("host_stop_controller", "pure"),
    ("ownership", "ignored"),
    ("ownership", "is_dir"),
    ("ownership", "self"),
    ("ownership", "status"),
    ("plants", "files"),
];

const PROCESS: [&str; 2] = ["refuse_ignored_sigchld", "ignore_file_size_signal"];

fn modules() -> Vec<String> {
    fs::read_to_string(package().join("src/lib.rs"))
        .expect("the library root reads")
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("pub ").unwrap_or(line);
            line.strip_prefix("mod ")?
                .strip_suffix(';')
                .map(str::to_owned)
        })
        .collect()
}

/// `crate_paths` reports `crate::<module>::<item>` references outside [`WHOLE`] and [`ITEMS`], with
/// the item `*` for a module named alone.
fn crate_paths(sources: &[Source]) -> Vec<String> {
    let modules = modules();
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 0..t.len() {
            let prefixed =
                ident(t.get(at), "crate") && punct(t.get(at + 1), ':') && punct(t.get(at + 2), ':');
            let start = if prefixed {
                at + 3
            } else if at > 0 && punct(t.get(at - 1), ':') {
                continue;
            } else {
                at
            };
            let Some(module) =
                name(t.get(start)).filter(|module| modules.iter().any(|m| m == module))
            else {
                continue;
            };
            let pathed = punct(t.get(start + 1), ':') && punct(t.get(start + 2), ':');
            let named: Vec<&str> = if !pathed {
                if !prefixed {
                    continue;
                }
                vec!["*"]
            } else if punct(t.get(start + 3), '{') {
                items(t, start + 3)
                    .into_iter()
                    .filter_map(|item| name(t.get(item.start)))
                    .collect()
            } else {
                name(t.get(start + 3)).into_iter().collect()
            };
            for item in named {
                let admitted = WHOLE.contains(&module)
                    || ITEMS.contains(&(module, item))
                    || (module == "process" && PROCESS.contains(&item));
                if !admitted {
                    found.push(format!("{}: crate::{module}::{item}", source.path));
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[derive(Debug, PartialEq)]
struct Scanned {
    shapes: BTreeSet<Shape>,
    launches: Vec<Launch>,
    sends: Vec<Launch>,
    paths: Vec<String>,
}

fn scan(sources: &[(String, String)]) -> Scanned {
    let parsed = parsed(sources);
    Scanned {
        shapes: requests(&parsed),
        launches: launches(&parsed),
        sends: sends(&parsed),
        paths: crate_paths(&parsed),
    }
}

#[derive(Default)]
struct Change {
    add: Option<Shape>,
    drop: Option<(&'static str, &'static str)>,
    launch: Option<(&'static str, &'static str)>,
    send: Option<(&'static str, &'static str)>,
    path: Option<&'static str>,
}

fn owned((path, holder): (&str, &str)) -> Launch {
    (path.to_owned(), holder.to_owned())
}

fn expected(change: Change) -> Scanned {
    let mut shapes: BTreeSet<Shape> = SHAPES
        .iter()
        .filter(|shape| change.drop.as_ref() != Some(*shape))
        .map(|(service, verb)| (Some((*service).to_owned()), Some((*verb).to_owned())))
        .collect();
    shapes.extend(change.add);
    let mut launches: Vec<Launch> = LAUNCHES
        .iter()
        .copied()
        .chain(change.launch)
        .map(owned)
        .collect();
    launches.sort();
    Scanned {
        shapes,
        launches,
        sends: change.send.into_iter().map(owned).collect(),
        paths: change.path.into_iter().map(str::to_owned).collect(),
    }
}

fn literal(word: &str) -> Option<String> {
    Some(word.to_owned())
}

#[test]
fn the_controller_s_source_sends_only_describes_and_fis_calls() {
    let (sources, unit) = sources();
    assert!(
        sources.iter().any(|(path, _)| path == ROOT),
        "the tool's root is scanned"
    );
    assert!(!unit.is_empty());
    for unit in &unit {
        assert!(
            test_only(&sources, unit),
            "{unit} is declared for tests alone"
        );
    }
    assert!(!test_only(&sources, "src/fis_controller/aws.rs"));
    assert_eq!(scan(&sources), expected(Change::default()));
    let planted = [
        (
            "a detach request",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = words(&[&Text::from(\"ec2\"), &Text::from(\"detach-volume\"), &Text::from(\"--force\")], self.operator);\n",
            Change {
                add: Some((literal("ec2"), literal("detach-volume"))),
                ..Change::default()
            },
        ),
        (
            "a verb in a field",
            "src/fis_controller/cleanup.rs",
            "        let request = words(&[&fis, &verb, &flag, id], self.operator);\n",
            "        let _ = words(&[&Text::from(\"ec2\"), &self.verb], self.operator);\n",
            Change {
                add: Some((literal("ec2"), None)),
                ..Change::default()
            },
        ),
        (
            "a direct launch",
            "src/fis_controller/cleanup.rs",
            "        if !self.ran {\n",
            "        let _ = std::process::Command::new(\"aws\").args([\"ec2\", \"detach-volume\"]).spawn();\n",
            Change {
                launch: Some(("src/fis_controller/cleanup.rs", "cleanup")),
                ..Change::default()
            },
        ),
        (
            "a second case",
            "src/fis_controller/lane_case.rs",
            "        let mut command = Command::new(program);\n",
            "        let _second = Command::new(program).spawn();\n",
            Change {
                launch: Some(("src/fis_controller/lane_case.rs", "start")),
                ..Change::default()
            },
        ),
        (
            "a request outside words",
            "src/fis_controller/cleanup.rs",
            "        if self.cleaned {\n",
            "        let _ = ask(seam, &self.deadlines, record, Some(&[OsString::from(\"ec2\"), OsString::from(\"detach-volume\")]), None);\n",
            Change {
                send: Some(("src/fis_controller/cleanup.rs", "cleanup")),
                ..Change::default()
            },
        ),
        (
            "a changed sequence",
            "src/fis_controller/targets.rs",
            "    request.extend(volumes);\n",
            "    request[1] = &detach;\n",
            Change {
                add: Some((None, None)),
                drop: Some(("ec2", "describe-volumes")),
                ..Change::default()
            },
        ),
        (
            "a launcher of another module",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = crate::host_stop::launch(record, &call);\n",
            Change {
                path: Some("src/fis_controller/stop.rs: crate::host_stop::launch"),
                ..Change::default()
            },
        ),
    ];
    for (name, path, anchor, line, change) in planted {
        let mut changed = sources.clone();
        let (_, text) = changed
            .iter_mut()
            .find(|(scanned, _)| scanned == path)
            .unwrap_or_else(|| panic!("{name}: {path} is scanned"));
        assert_eq!(
            text.matches(anchor).count(),
            1,
            "{name}: the anchor stands once"
        );
        *text = text.replacen(anchor, &format!("{anchor}{line}"), 1);
        assert_eq!(scan(&changed), expected(change), "{name}");
    }
}
