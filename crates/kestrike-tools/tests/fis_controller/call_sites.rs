use std::collections::BTreeSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::host_stop_controller::script::{Token, tokens};

const DIRECTORIES: [&str; 2] = ["src/fis_controller", "src/hardware_host"];

const ROOT: &str = "src/tools/fis_controller.rs";

/// The file of the registry check, which the controller's judgment runs in its own process.
const REGISTRY: &str = "src/hardware_lane/registry.rs";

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

const LAUNCHES: [(&str, &str); 3] = [
    ("src/fis_controller/aws.rs", "child"),
    ("src/fis_controller/lane_case.rs", "start"),
    ("src/hardware_host/launch.rs", "git_revision_until"),
];

const STARTS: [(&str, &str, &str); 8] = [
    ("src/fis_controller/aws.rs", "call", "child"),
    ("src/fis_controller/aws.rs", "call", "output"),
    ("src/fis_controller/aws.rs", "started_by", "child"),
    ("src/fis_controller/aws.rs", "started_by", "spawn"),
    ("src/fis_controller/lane_case.rs", "start", "spawn"),
    ("src/fis_controller/lane_case.rs", "start", "spawn_holding"),
    (
        "src/hardware_host/launch.rs",
        "git_revision_until",
        "spawned",
    ),
    ("src/hardware_host/reservation.rs", "spawn_holding", "spawn"),
];

const BARRED: [&str; 13] = [
    "fork",
    "vfork",
    "forkpty",
    "daemon",
    "clone",
    "clone3",
    "syscall",
    "fexecve",
    "posix_spawn",
    "posix_spawnp",
    "system",
    "popen",
    "dlopen",
];

/// A request's service and verb, each `None` where no literal gives it.
type Shape = (Option<String>, Option<String>);

type Launch = (String, String);

type Start = (String, String, String);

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
    let mut files = vec![package().join(ROOT), package().join(REGISTRY)];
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

fn test_only(sources: &[(String, String)], unit: &str) -> bool {
    let (dir, file) = unit.rsplit_once('/').expect("a file in a directory");
    let quoted = format!("\"{file}\"");
    let plain = format!("mod {};", file.trim_end_matches(".rs"));
    let mut declared = false;
    for (path, text) in sources {
        if path.rsplit_once('/').map(|(here, _)| here) != Some(dir) {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            if !(line.contains("#[path") && line.contains(&quoted) || line.contains(&plain)) {
                continue;
            }
            if !lines[at.saturating_sub(2)..at]
                .iter()
                .any(|above| above.trim() == "#[cfg(test)]")
            {
                return false;
            }
            declared = true;
        }
    }
    declared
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

fn free_call(t: &[Token], at: usize, callee: &str) -> bool {
    at > 0
        && ident(t.get(at), callee)
        && punct(t.get(at + 1), '(')
        && !punct(t.get(at - 1), '.')
        && !ident(t.get(at - 1), "fn")
}

fn holder(sources: &[Source], file: usize, at: usize) -> Launch {
    let t = &sources[file].tokens;
    let held = enclosing(t, at).and_then(|f| name(t.get(f + 1)));
    (
        sources[file].path.clone(),
        held.unwrap_or_default().to_owned(),
    )
}

/// A `>` behind `-` ends an arrow inside a bound, so the depth skips it.
fn angle_close(t: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for at in open..t.len() {
        if punct(t.get(at), '<') {
            depth += 1;
        } else if punct(t.get(at), '>') && !punct(t.get(at.wrapping_sub(1)), '-') {
            depth -= 1;
            if depth == 0 {
                return at;
            }
        }
    }
    t.len()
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
        open = angle_close(t, open) + 1;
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
        if !kept(t, close(t, open) + 1, range.end) {
            return vec![(None, None)];
        }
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
    let Some(head) = name(t.get(at)).filter(|_| kept(t, at + 1, range.end)) else {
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

/// `sequence` treats the method chains `kept` accepts as preserving the first two words.
fn kept(t: &[Token], mut from: usize, end: usize) -> bool {
    while from < end {
        let Some(method) = name(t.get(from + 1)).filter(|_| punct(t.get(from), '.')) else {
            return false;
        };
        let mut open = from + 2;
        if punct(t.get(open), ':') && punct(t.get(open + 1), ':') && punct(t.get(open + 2), '<') {
            open = angle_close(t, open + 2) + 1;
        }
        if !punct(t.get(open), '(') {
            return false;
        }
        let shut = close(t, open);
        let admitted = match method {
            "iter" | "into_iter" | "copied" | "cloned" | "collect" => shut == open + 1,
            "chain" => true,
            "map" => converts(&t[open + 1..shut]),
            _ => false,
        };
        if !admitted {
            return false;
        }
        from = shut + 1;
    }
    from == end
}

fn converts(closure: &[Token]) -> bool {
    let Some(Token::Ident(param)) = closure.get(1) else {
        return false;
    };
    let head = [
        Token::Punct('|'),
        Token::Ident(param.clone()),
        Token::Punct('|'),
        Token::Ident("Text".to_owned()),
        Token::Punct(':'),
        Token::Punct(':'),
        Token::Ident("from".to_owned()),
        Token::Punct('('),
    ];
    let tail = [Token::Ident(param.clone()), Token::Punct(')')];
    closure.starts_with(&head)
        && matches!(
            &closure[head.len().min(closure.len())..],
            rest if rest == tail || (rest.first() == Some(&Token::Punct('*')) && rest[1..] == tail)
        )
}

fn requests(sources: &[Source]) -> BTreeSet<Shape> {
    let mut found = BTreeSet::new();
    for (file, source) in sources.iter().enumerate() {
        let t = &source.tokens;
        for at in 1..t.len() {
            if free_call(t, at, "words") {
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
    for (file, source) in sources.iter().enumerate() {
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
                    || (of_libc && barred(called))
            });
            if new
                || barred
                || through_git(t, at)
                || free_call(t, at, "output_within")
                || free_call(t, at, "command_within")
            {
                found.push(holder(sources, file, at));
            }
        }
    }
    found.sort();
    found
}

/// `through_git` holds at the name `spawned` behind the path `git::`, the crate's shared start.
fn through_git(t: &[Token], at: usize) -> bool {
    at > 2
        && ident(t.get(at), "spawned")
        && punct(t.get(at - 1), ':')
        && punct(t.get(at - 2), ':')
        && ident(t.get(at - 3), "git")
}

fn starts(sources: &[Source]) -> Vec<Start> {
    let mut found = Vec::new();
    for (file, source) in sources.iter().enumerate() {
        let t = &source.tokens;
        for at in 1..t.len() {
            let Some(called) = name(t.get(at)) else {
                continue;
            };
            let method = punct(t.get(at - 1), '.') && punct(t.get(at + 1), '(');
            let runs = method
                && punct(t.get(at + 2), ')')
                && ["spawn", "output", "status"].contains(&called)
                || method && ["spawn_holding", "child"].contains(&called)
                || called == "output" && free_call(t, at, "output")
                || through_git(t, at) && punct(t.get(at + 1), '(')
                || free_call(t, at, "output_within")
                || free_call(t, at, "command_within");
            if runs {
                let (path, held) = holder(sources, file, at);
                found.push((path, held, called.to_owned()));
            }
        }
    }
    found.sort();
    found
}

const SENDERS: [(&str, bool, usize); 5] = [
    ("ask", false, 3),
    ("call", false, 3),
    ("call", true, 1),
    ("starts", true, 1),
    ("started_by", true, 1),
];

/// `builds` requires at least one definition of `callee`. Each body must end in `words(..)`,
/// `Ok(words(..))` or `Some(words(..))`; a `return` token anywhere in the body disqualifies it.
fn builds(sources: &[Source], callee: &str) -> bool {
    let mut defined = false;
    for source in sources {
        let t = &source.tokens;
        for f in 0..t.len() {
            if !(ident(t.get(f), "fn") && ident(t.get(f + 1), callee)) {
                continue;
            }
            defined = true;
            let Some(open) = (f..t.len()).find(|&open| punct(t.get(open), '{')) else {
                return false;
            };
            let end = close(t, open);
            let (mut depth, mut tail) = (0usize, open + 1);
            for at in open + 1..end {
                if opens(&t[at]) {
                    depth += 1;
                } else if closes(&t[at]) {
                    depth -= 1;
                } else if depth == 0 && punct(t.get(at), ';') {
                    tail = at + 1;
                }
            }
            let mut last = end;
            if (ident(t.get(tail), "Ok") || ident(t.get(tail), "Some"))
                && punct(t.get(tail + 1), '(')
                && close(t, tail + 1) + 1 == end
            {
                tail += 2;
                last = end - 1;
            }
            let unchanged = free_call(t, tail, "words") && close(t, tail + 1) + 1 == last;
            if !unchanged || (open..end).any(|w| ident(t.get(w), "return")) {
                return false;
            }
        }
    }
    defined
}

/// `borrowed` accepts zero or more `?` or `.as_deref()` suffixes in any order across `from..end`.
fn borrowed(t: &[Token], mut from: usize, end: usize) -> bool {
    while from < end {
        if punct(t.get(from), '?') {
            from += 1;
        } else if punct(t.get(from), '.')
            && ident(t.get(from + 1), "as_deref")
            && punct(t.get(from + 2), '(')
            && punct(t.get(from + 3), ')')
        {
            from += 4;
        } else {
            return false;
        }
    }
    from == end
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
        let called = (head == "words" || builds(sources, head))
            && borrowed(t, close(t, at + 1) + 1, range.end);
        return vec![(!called).then_some((file, at))];
    }
    if !borrowed(t, at + 1, range.end) {
        return vec![Some((file, at))];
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
                found.push(holder(sources, file, at));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

const WHOLE: [&str; 11] = [
    "args",
    "cpuinfo",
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

const ITEMS: [(&str, &str); 41] = [
    ("fixtures", "close"),
    ("fixtures", "drained"),
    ("git", "spawned"),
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
    ("kani", "top"),
    ("measurement_frame", "child"),
    ("ownership", "Opened"),
    ("ownership", "ignored"),
    ("ownership", "is_dir"),
    ("ownership", "open_regular"),
    ("ownership", "self"),
    ("ownership", "status"),
    ("plants", "files"),
    ("selector", "Error"),
    ("selector", "Registry"),
    ("selector", "load_inventory"),
    ("selector", "load_registry"),
    ("selector", "self"),
    ("stream", "Unbuffered"),
    ("tools", "fis_controller"),
];

const PROCESS: [&str; 8] = [
    "refuse_ignored_sigchld",
    "ignore_file_size_signal",
    "FIRST_PAUSE",
    "POLL",
    "drain",
    "joined",
    "Environment",
    "exec_last",
];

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
            let prefixed = (ident(t.get(at), "crate")
                || ident(t.get(at), "super") && source.path.ends_with("/mod.rs"))
                && punct(t.get(at + 1), ':')
                && punct(t.get(at + 2), ':');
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
                    .filter_map(|item| {
                        name(t.get(item.start)).or(punct(t.get(item.start), '*').then_some("*"))
                    })
                    .collect()
            } else if punct(t.get(start + 3), '*') {
                vec!["*"]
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

fn barred(called: &str) -> bool {
    BARRED.contains(&called) || called.starts_with("exec")
}

fn escapes(sources: &[Source]) -> Vec<String> {
    let mut found = Vec::new();
    for source in sources {
        let t = &source.tokens;
        for at in 0..t.len() {
            if ident(t.get(at), "super")
                && punct(t.get(at + 1), ':')
                && punct(t.get(at + 2), ':')
                && ident(t.get(at + 3), "super")
            {
                found.push(format!("{}: super::super", source.path));
            }
            if !ident(t.get(at), "use") {
                continue;
            }
            let end = (at..t.len())
                .find(|&end| punct(t.get(end), ';'))
                .unwrap_or(t.len());
            let held = &t[at..end];
            let has = |word: &str| held.iter().any(|token| ident(Some(token), word));
            if (has("std") || has("libc") || has("git")) && has("as") {
                found.push(format!("{}: a use item renames", source.path));
            }
            if has("git") && (has("spawned") || held.iter().any(|token| punct(Some(token), '*'))) {
                found.push(format!("{}: a use item takes from git", source.path));
            }
            let takes = held
                .iter()
                .any(|token| punct(Some(token), '*') || name(Some(token)).is_some_and(barred));
            if has("libc") && takes {
                found.push(format!("{}: a use item takes from libc", source.path));
            }
        }
    }
    found.sort();
    found
}

#[derive(Debug, PartialEq)]
struct Scanned {
    shapes: BTreeSet<Shape>,
    launches: Vec<Launch>,
    starts: Vec<Start>,
    sends: Vec<Launch>,
    paths: Vec<String>,
    escapes: Vec<String>,
}

fn scan(sources: &[(String, String)]) -> Scanned {
    let parsed = parsed(sources);
    Scanned {
        shapes: requests(&parsed),
        launches: launches(&parsed),
        starts: starts(&parsed),
        sends: sends(&parsed),
        paths: crate_paths(&parsed),
        escapes: escapes(&parsed),
    }
}

#[derive(Default)]
struct Change {
    add: Option<Shape>,
    drop: Option<(&'static str, &'static str)>,
    launch: Option<(&'static str, &'static str)>,
    start: Option<(&'static str, &'static str, &'static str)>,
    send: &'static [(&'static str, &'static str)],
    path: Option<&'static str>,
    escape: Option<&'static str>,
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
        starts: {
            let mut starts: Vec<Start> = STARTS
                .iter()
                .copied()
                .chain(change.start)
                .map(|(path, held, called)| (path.to_owned(), held.to_owned(), called.to_owned()))
                .collect();
            starts.sort();
            starts
        },
        sends: change.send.iter().copied().map(owned).collect(),
        paths: change.path.into_iter().map(str::to_owned).collect(),
        escapes: change.escape.into_iter().map(str::to_owned).collect(),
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
    let declared = |text: &str| vec![("src/a/x.rs".to_owned(), text.to_owned())];
    let gated = "#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod tests;\n";
    assert!(test_only(&declared(gated), "src/a/x_tests.rs"));
    assert!(
        !test_only(&declared(gated), "src/b/x_tests.rs"),
        "a declaration in another directory names another file"
    );
    for second in ["#[path = \"x_tests.rs\"]\nmod again;\n", "mod x_tests;\n"] {
        assert!(
            !test_only(
                &declared(&format!("{gated}\n\n{second}")),
                "src/a/x_tests.rs"
            ),
            "{second} declares the file outside tests"
        );
    }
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
                start: Some(("src/fis_controller/cleanup.rs", "cleanup", "spawn")),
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
                start: Some(("src/fis_controller/lane_case.rs", "start", "spawn")),
                ..Change::default()
            },
        ),
        (
            "a registry child",
            "src/hardware_lane/registry.rs",
            "    let mut rows = Object::new();\n",
            "    let _ = std::process::Command::new(\"python3\").spawn();\n",
            Change {
                launch: Some(("src/hardware_lane/registry.rs", "rows_through")),
                start: Some(("src/hardware_lane/registry.rs", "rows_through", "spawn")),
                ..Change::default()
            },
        ),
        (
            "a launch through the crate's command",
            "src/fis_controller/cleanup.rs",
            "        if !self.ran {\n",
            "        let _ = crate::git::spawned(&Vec::new(), \"aws\", |aws| { aws.args([\"ec2\", \"detach-volume\"]); Ok(()) });\n",
            Change {
                launch: Some(("src/fis_controller/cleanup.rs", "cleanup")),
                start: Some(("src/fis_controller/cleanup.rs", "cleanup", "spawned")),
                ..Change::default()
            },
        ),
        (
            "an imported command",
            "src/fis_controller/stop.rs",
            "use std::ffi::OsString;\n",
            "use crate::git::spawned;\n",
            Change {
                launch: Some(("src/fis_controller/stop.rs", "")),
                escape: Some("src/fis_controller/stop.rs: a use item takes from git"),
                ..Change::default()
            },
        ),
        (
            "a grouped import of the command",
            "src/fis_controller/stop.rs",
            "use std::ffi::OsString;\n",
            "use crate::git::{spawned};\n",
            Change {
                escape: Some("src/fis_controller/stop.rs: a use item takes from git"),
                ..Change::default()
            },
        ),
        (
            "a request outside words",
            "src/fis_controller/cleanup.rs",
            "        if self.cleaned {\n",
            "        let _ = ask(seam, &self.deadlines, record, Some(&[OsString::from(\"ec2\"), OsString::from(\"detach-volume\")]), None);\n",
            Change {
                send: &[("src/fis_controller/cleanup.rs", "cleanup")],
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
        (
            "a bound with an arrow",
            "src/fis_controller/cleanup.rs",
            "use crate::text::{Text, text};\n",
            "fn relayed<F: Fn(&Text) -> bool>(verb: &Text, _keep: F) -> Option<Vec<OsString>> { words(&[&Text::from(\"ec2\"), verb], None) }\n\
             fn relaying() { let _ = relayed(&Text::from(\"detach-volume\"), |_: &Text| true); }\n",
            Change {
                add: Some((literal("ec2"), literal("detach-volume"))),
                ..Change::default()
            },
        ),
        (
            "a second start of git's command",
            "src/hardware_host/launch.rs",
            "        .stderr(Stdio::piped());\n",
            "    let _again = command.output();\n",
            Change {
                start: Some((
                    "src/hardware_host/launch.rs",
                    "git_revision_until",
                    "output",
                )),
                ..Change::default()
            },
        ),
        (
            "a start of the call's command elsewhere",
            "src/fis_controller/aws.rs",
            "        Ok(stopped)\n    }\n",
            "\n    fn again(&self, words: &[OsString]) {\n        let _ = self.child(words);\n    }\n",
            Change {
                start: Some(("src/fis_controller/aws.rs", "again", "child")),
                ..Change::default()
            },
        ),
        (
            "a start of words of its own",
            "src/fis_controller/aws.rs",
            "        Ok(stopped)\n    }\n",
            "\n    fn own(&self, record: &mut Record<'_>) {\n        let _ = self.started_by(record, &[OsString::from(\"ec2\"), OsString::from(\"detach-volume\")], Child::kill, Child::wait);\n    }\n",
            Change {
                send: &[("src/fis_controller/aws.rs", "own")],
                ..Change::default()
            },
        ),
        (
            "a renamed import",
            "src/fis_controller/aws.rs",
            "use std::process::{Child, Command, ExitStatus, Stdio};\n",
            "use std::process::Command as Started;\n",
            Change {
                escape: Some("src/fis_controller/aws.rs: a use item renames"),
                ..Change::default()
            },
        ),
        (
            "a grouped libc import",
            "src/fis_controller/stop.rs",
            "use std::ffi::OsString;\n",
            "use libc::{fork};\n",
            Change {
                escape: Some("src/fis_controller/stop.rs: a use item takes from libc"),
                ..Change::default()
            },
        ),
        (
            "a glob libc import",
            "src/fis_controller/stop.rs",
            "use std::ffi::OsString;\n",
            "use libc::*;\n",
            Change {
                escape: Some("src/fis_controller/stop.rs: a use item takes from libc"),
                ..Change::default()
            },
        ),
        (
            "a pseudo-terminal fork",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = unsafe { libc::forkpty(a, b, c, d) };\n",
            Change {
                launch: Some(("src/fis_controller/stop.rs", "by_id")),
                ..Change::default()
            },
        ),
        (
            "a parent-relative launcher",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = super::super::host_stop::launch(record, &call);\n",
            Change {
                escape: Some("src/fis_controller/stop.rs: super::super"),
                ..Change::default()
            },
        ),
        (
            "a glob of a crate module",
            "src/fis_controller/stop.rs",
            "use crate::host_stop::Record;\n",
            "use crate::host_stop::*;\n",
            Change {
                path: Some("src/fis_controller/stop.rs: crate::host_stop::*"),
                ..Change::default()
            },
        ),
        (
            "the root of another tool",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = crate::tools::native_install::NAME;\n",
            Change {
                path: Some("src/fis_controller/stop.rs: crate::tools::native_install"),
                ..Change::default()
            },
        ),
    ];
    let rewritten = [
        (
            "a reordered sequence",
            "src/fis_controller/stop.rs",
            "call_words.iter().collect::<Vec<_>>()",
            "call_words.iter().skip(1).collect::<Vec<_>>()",
            Change {
                add: Some((None, None)),
                drop: Some(("ec2", "describe-volume-status")),
                ..Change::default()
            },
        ),
        (
            "a helper that returns its own vector",
            "src/fis_controller/stop.rs",
            "        Ok(words(&[&fis, &verb, &flag, &id], self.operator))\n",
            "        let _ = words(&[&fis, &verb, &flag, &id], self.operator);\n        Ok(Some(vec![OsString::from(\"ec2\"), OsString::from(\"detach-volume\")]))\n",
            Change {
                send: &[
                    ("src/fis_controller/stop.rs", "await_end_unguarded"),
                    ("src/fis_controller/stop.rs", "request_stop"),
                ],
                ..Change::default()
            },
        ),
    ];
    let planted = planted
        .into_iter()
        .map(|(name, path, anchor, line, change)| {
            (name, path, anchor, format!("{anchor}{line}"), change)
        })
        .chain(
            rewritten
                .into_iter()
                .map(|(name, path, from, to, change)| (name, path, from, to.to_owned(), change)),
        );
    for (name, path, anchor, with, change) in planted {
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
        *text = text.replacen(anchor, &with, 1);
        assert_eq!(scan(&changed), expected(change), "{name}");
    }
}
