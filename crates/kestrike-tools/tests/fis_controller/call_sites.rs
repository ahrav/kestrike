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

fn sources() -> Vec<(String, String)> {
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
    files
        .into_iter()
        .filter_map(|path| {
            let rel = path
                .strip_prefix(package())
                .expect("under the package")
                .to_string_lossy()
                .into_owned();
            (!rel.ends_with("_tests.rs"))
                .then(|| (rel, fs::read_to_string(&path).expect("the source reads")))
        })
        .collect()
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
fn parameters(t: &[Token], f: usize) -> Vec<String> {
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
    items(t, open)
        .into_iter()
        .filter_map(|range| {
            let words: Vec<&str> = t[range]
                .iter()
                .take_while(|token| !punct(Some(token), ':'))
                .filter_map(|token| name(Some(token)))
                .filter(|word| *word != "mut")
                .collect();
            match words.as_slice() {
                ["self"] | [] => None,
                [.., last] => Some((*last).to_owned()),
            }
        })
        .collect()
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

/// The `let` statement ends ahead of `at`, so a name read inside its own initializer, as in
/// `let fixed = fixed.iter()`, resolves to the earlier binding or the parameter. For a tuple
/// pattern, `binding` returns the item at `wanted`'s position only when one parenthesized group
/// spans the whole initializer.
fn binding(t: &[Token], f: usize, at: usize, wanted: &str) -> Option<Range<usize>> {
    for l in (f..at).rev() {
        if !ident(t.get(l), "let") {
            continue;
        }
        let p = if ident(t.get(l + 1), "mut") {
            l + 2
        } else {
            l + 1
        };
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
        let initializer = equals + 1..end;
        return match place {
            None => Some(initializer),
            Some(place)
                if punct(t.get(initializer.start), '(')
                    && close(t, initializer.start) + 1 == initializer.end =>
            {
                items(t, initializer.start).into_iter().nth(place)
            }
            Some(_) => None,
        };
    }
    None
}

/// A parameter takes its value from the argument at its place in each call of its function's name
/// across `sources`.
fn meant(sources: &[Source], file: usize, at: usize, wanted: &str) -> Vec<(usize, Range<usize>)> {
    let t = &sources[file].tokens;
    let Some(f) = enclosing(t, at) else {
        return Vec::new();
    };
    if let Some(initializer) = binding(t, f, at, wanted) {
        return vec![(file, initializer)];
    }
    let Some(place) = parameters(t, f).iter().position(|p| p == wanted) else {
        return Vec::new();
    };
    let callee = name(t.get(f + 1)).expect("a function is named");
    let mut found = Vec::new();
    for (other, source) in sources.iter().enumerate() {
        let u = &source.tokens;
        for c in 1..u.len() {
            if ident(u.get(c), callee) && punct(u.get(c + 1), '(') && !ident(u.get(c - 1), "fn") {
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
            let barred = name(t.get(at)).is_some_and(|called| {
                let method = at > 0 && punct(t.get(at - 1), '.');
                let of_libc = at > 2
                    && ident(t.get(at - 3), "libc")
                    && punct(t.get(at - 2), ':')
                    && punct(t.get(at - 1), ':');
                (method && called == "exec")
                    || (of_libc && (BARRED.contains(&called) || called.starts_with("exec")))
            }) && punct(t.get(at + 1), '(');
            if new || barred {
                let holder = enclosing(t, at).and_then(|f| name(t.get(f + 1)));
                found.push((source.path.clone(), holder.unwrap_or_default().to_owned()));
            }
        }
    }
    found.sort();
    found
}

fn scan(sources: &[(String, String)]) -> (BTreeSet<Shape>, Vec<Launch>) {
    let parsed = parsed(sources);
    (requests(&parsed), launches(&parsed))
}

fn expected(shape: Option<Shape>, launch: Option<(&str, &str)>) -> (BTreeSet<Shape>, Vec<Launch>) {
    let mut shapes: BTreeSet<Shape> = SHAPES
        .iter()
        .map(|(service, verb)| (Some((*service).to_owned()), Some((*verb).to_owned())))
        .collect();
    shapes.extend(shape);
    let mut launches: Vec<Launch> = LAUNCHES
        .iter()
        .chain(launch.as_ref())
        .map(|(path, holder)| ((*path).to_owned(), (*holder).to_owned()))
        .collect();
    launches.sort();
    (shapes, launches)
}

fn literal(word: &str) -> Option<String> {
    Some(word.to_owned())
}

#[test]
fn the_controller_s_source_sends_only_describes_and_fis_calls() {
    let sources = sources();
    assert!(
        sources.iter().any(|(path, _)| path == ROOT),
        "the tool's root is scanned"
    );
    assert_eq!(scan(&sources), expected(None, None));
    let planted = [
        (
            "a detach request",
            "src/fis_controller/stop.rs",
            "        let id = self.acknowledged()?;\n",
            "        let _ = words(&[&Text::from(\"ec2\"), &Text::from(\"detach-volume\"), &Text::from(\"--force\")], self.operator);\n",
            Some((literal("ec2"), literal("detach-volume"))),
            None,
        ),
        (
            "a verb in a field",
            "src/fis_controller/cleanup.rs",
            "        let request = words(&[&fis, &verb, &flag, id], self.operator);\n",
            "        let _ = words(&[&Text::from(\"ec2\"), &self.verb], self.operator);\n",
            Some((literal("ec2"), None)),
            None,
        ),
        (
            "a direct launch",
            "src/fis_controller/cleanup.rs",
            "        if !self.ran {\n",
            "        let _ = std::process::Command::new(\"aws\").args([\"ec2\", \"detach-volume\"]).spawn();\n",
            None,
            Some(("src/fis_controller/cleanup.rs", "cleanup")),
        ),
        (
            "a second case",
            "src/fis_controller/lane_case.rs",
            "        let mut command = Command::new(program);\n",
            "        let _second = Command::new(program).spawn();\n",
            None,
            Some(("src/fis_controller/lane_case.rs", "start")),
        ),
    ];
    for (name, path, anchor, line, shape, launch) in planted {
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
        assert_eq!(scan(&changed), expected(shape, launch), "{name}");
    }
}
