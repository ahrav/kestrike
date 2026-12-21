//! The rule reads one entry of a tree at a time and judges the findings of the whole tree.
//!
//! [`findings`] takes an entry's path and, for a regular file, its bytes. [`faults`] turns the
//! findings of every entry into the tree's faults: one for each path whose name is a Python
//! file's, one for each first line that names a Python interpreter, and one for each difference
//! between the lines that start one and the port list. A line starts one by [`starts`] in a file
//! [`scanned`] takes, and by [`launches`] alone, which reads three forms, in a Rust source
//! [`sourced`] takes. A tree passes where [`faults`] returns no
//! line. The rule reads the tree alone: no commit before it, no file of the tree that lists
//! paths, no count.

use std::collections::BTreeMap;
use std::io::BufRead;

/// The endings of a Python file's name, compared in any ASCII case.
pub const ENDINGS: [&str; 4] = [".py", ".pyi", ".pyw", ".ipynb"];

/// [`faults`] evaluates `Named`, `Interpreter`, and `Starts`; the range check compares `Shell`
/// paths between a commit and its first parent, and admits a port-list row for a `Starts` line
/// of the first parent's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// The path ends in one of [`ENDINGS`].
    Named(Vec<u8>),
    /// The entry is a regular file whose first line is a script's and holds `python` in any
    /// ASCII case.
    Interpreter(Vec<u8>),
    /// A line that [`starts`] takes, in a regular file that [`scanned`] takes, or a line that
    /// [`launches`] takes, in a regular file that [`sourced`] takes: the path and the line
    /// without its line feed.
    Starts(Vec<u8>, Vec<u8>),
    /// The entry is a shell file by [`shell`].
    Shell(Vec<u8>),
}

/// `script` tells whether `first`, a file's first line, is a script's: `#!` and a word that
/// does not open with `[`, as a Rust attribute does.
fn script(first: &[u8]) -> bool {
    first.strip_prefix(b"#!").is_some_and(|rest| {
        let word = rest.trim_ascii_start();
        !word.is_empty() && !word.starts_with(b"[")
    })
}

/// `shell` returns `true` if `path` ends in `.sh` or `first` starts with `#!` and a token after
/// `#!` ends in `sh`. `shell` splits tokens at whitespace, `/`, `=`, and quote marks. Either
/// shebang token (`wish` or `--flush`) satisfies the suffix test.
pub fn shell(path: &[u8], first: &[u8]) -> bool {
    let cut = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'=' | b'\'' | b'"');
    let named = || first[2..].split(cut).any(|piece| piece.ends_with(b"sh"));
    path.ends_with(b".sh") || (script(first) && named())
}

/// `last` returns the name of `path`: the piece behind its last `/`.
fn last(path: &[u8]) -> &[u8] {
    path.rsplit(|&byte| byte == b'/').next().unwrap_or(path)
}

/// `blank` holds for a space and a tab.
fn blank(byte: &u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

/// `quote` tells whether the byte of `text` at `at` is a `"` that no backslash stands ahead of.
fn quote(text: &[u8], at: usize) -> bool {
    text[at] == b'"' && (at == 0 || text[at - 1] != b'\\')
}

/// `copied` returns a copy of `bytes`, and `None` where the allocator refuses the copy's
/// reservation.
fn copied(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len()).ok()?;
    copy.extend_from_slice(bytes);
    Some(copy)
}

/// `scanned` tells whether the rule reads the lines of the file at `path` whose first line is
/// `first` by [`starts`]: a file whose name ends in `.sh`, a script, a `.yml` or `.yaml` file under
/// `.github/`, a file named `Makefile`, `makefile` or `GNUmakefile` or whose name ends in `.mk`,
/// and a file under `scripts/` whose name ends in neither `.json` nor `.jsonl`. A Rust source
/// that [`sourced`] takes is read by [`launches`] alone, whatever this function says of it.
pub fn scanned(path: &[u8], first: &[u8]) -> bool {
    let name = last(path);
    let ends = |ending: &[u8]| name.ends_with(ending);
    let workflow = path.starts_with(b".github/") && (ends(b".yml") || ends(b".yaml"));
    let makefile = matches!(name, b"Makefile" | b"makefile" | b"GNUmakefile") || ends(b".mk");
    let entry = path.starts_with(b"scripts/") && !ends(b".json") && !ends(b".jsonl");
    ends(b".sh") || script(first) || workflow || makefile || entry
}

/// `word` returns the length of the Python name that opens `text`: `python`, alone or followed
/// by digits and dots, which one `t` may follow behind a digit. The name ends at the text's end
/// and at each byte other than an ASCII letter, a digit, `_` and `-`.
fn word(text: &[u8]) -> Option<usize> {
    let rest = text.strip_prefix(b"python")?;
    let version = |byte: &&u8| byte.is_ascii_digit() || **byte == b'.';
    let digits = rest.iter().take_while(version).count();
    // The free-threaded build's name ends in `t` behind the last digit of its version.
    let threaded =
        digits > 0 && rest[digits - 1].is_ascii_digit() && rest.get(digits) == Some(&b't');
    let end = digits + usize::from(threaded);
    let goes_on = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    (!rest.get(end).is_some_and(goes_on)).then_some(b"python".len() + end)
}

/// `starts` tells whether `line` starts a Python interpreter: the line is no comment, its first
/// byte that is no space or tab being other than `#`, and it holds `python` as a whole word,
/// alone or followed by digits and dots, which one `t` may follow behind a digit. A word ends
/// at the line's end and at each byte other than an ASCII letter, a digit, `_` and `-`. To its
/// left a `.` continues it as well, and a `-` continues it only behind a letter, a digit or `_`, so
/// `setup-python` holds no such word and `${PYTHON:-python3}`, `env python3`,
/// `python3.12 -m venv` and `python3.13t` each hold one.
pub fn starts(line: &[u8]) -> bool {
    let name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    if line.iter().find(|byte| !blank(byte)) == Some(&b'#') {
        return false;
    }
    (0..line.len()).any(|at| {
        let joined = || match &line[..at] {
            [.., before, b'-'] => name(before),
            [.., before] => name(before) || *before == b'.',
            [] => false,
        };
        word(&line[at..]).is_some() && !joined()
    })
}

/// The rule's own two directories. A Rust source below one holds the forms as the rule's text
/// and its cases, and [`sourced`] takes none of them.
const OWN: [&[u8]; 2] = [
    b"crates/kestrike-tools/src/tools/no_python/",
    b"crates/kestrike-tools/tests/no_python/",
];

/// `sourced` tells whether the rule reads the lines of the file at `path` by [`launches`]: a
/// file whose name ends in `.rs`, outside the rule's own two directories.
pub fn sourced(path: &[u8]) -> bool {
    path.ends_with(b".rs") && !OWN.iter().any(|own| path.starts_with(own))
}

/// `spelled` tells whether `piece` is `python` in any ASCII case.
fn spelled(piece: &[u8]) -> bool {
    piece.eq_ignore_ascii_case(b"python")
}

/// `letters` tells whether `text` holds `python` in any ASCII case.
fn letters(text: &[u8]) -> bool {
    text.windows(6).any(spelled)
}

/// `names` tells whether `first`, the first line of a file or of a literal, is a script's and
/// holds `python` in any ASCII case.
fn names(first: &[u8]) -> bool {
    script(first) && letters(first)
}

/// `launches` tells whether `line`, a line of a Rust source, holds a start form of a Python
/// interpreter. A comment line, whose first bytes behind its spaces and tabs are `//`, holds
/// none. A Python name is the word [`starts`] takes. The forms, each at any place of the line:
///
/// 1. `Command::new(`, spaces and tabs or none, the quote of a literal and a Python name up to
///    the literal's closing `"`: `Command::new("python3")`. A raw literal opens as a plain one
///    does, behind `r` and any number of `#`, and a `"` behind a backslash closes none. A path
///    may stand ahead of the name, every byte of the literal up to its last `/`:
///    `Command::new("/usr/bin/python3")`. The form reads `Command::new` at any byte, also at
///    the end of a longer name, as in `RecordedCommand::new("python3")`.
/// 2. A literal whose first line is a script's and names the interpreter, by the test of a
///    file's first line: a `"` that no backslash stands ahead of and, up to the next `\`, the
///    next `"` and the line's end, `#!`, a word that does not open with `[`, and `python` in
///    any ASCII case. A literal that opens with a Rust attribute passes, as a file that opens
///    with one does.
/// 3. `exec` or `env`, one space or tab or more, and the executable's word, whose name is a
///    Python name: `exec python3`. The word ends at a space, a tab and each byte that ends a
///    word of a shell line or the literal around it (`<`, `>`, `|`, `&`, `;`, `(`, `)`, `\`,
///    `"`, `'` and a backtick); its name is the piece behind its last `/`, so a path may stand
///    ahead of the name: `env /usr/bin/python3`. A word that opens with `-`, or that holds `=`
///    ahead of its first `/`, is an option or an assignment and no executable. The form reads
///    `exec` and `env` at any byte, also at the end of a longer word, as in `pyenv python3`.
///
/// A name passes behind an option of `env`, behind a quote, as an argument of another call
/// (`join("python3")`) and where a constant or a format argument holds it.
pub fn launches(line: &[u8]) -> bool {
    let blanks = |text: &[u8]| text.iter().take_while(|byte| blank(byte)).count();
    if line[blanks(line)..].starts_with(b"//") {
        return false;
    }
    let called = |rest: &[u8]| {
        let behind = rest.strip_prefix(b"Command::new(")?;
        let opened = &behind[blanks(behind)..];
        // A raw literal opens with `r` and any number of `#` ahead of its quote.
        let hashes = |raw: &[u8]| raw.iter().take_while(|&&byte| byte == b'#').count();
        let opened = opened
            .strip_prefix(b"r")
            .map_or(opened, |raw| &raw[hashes(raw)..]);
        let literal = opened.strip_prefix(b"\"")?;
        let closes = (0..literal.len()).find(|&at| quote(literal, at))?;
        let name = last(&literal[..closes]);
        (word(name) == Some(name.len())).then_some(())
    };
    let scripted = |rest: &[u8]| {
        let literal = rest.strip_prefix(b"\"")?;
        let first = literal.split(|byte| matches!(byte, b'\\' | b'"')).next()?;
        names(first).then_some(())
    };
    let executed = |rest: &[u8]| {
        let behind = rest
            .strip_prefix(b"exec")
            .or_else(|| rest.strip_prefix(b"env"))?;
        // The executable is one shell word, which ends at a blank and at each byte that ends a
        // word of a shell line or the literal around it.
        let ends = |byte: &u8| blank(byte) || b"<>|&;()\\\"'`".contains(byte);
        let name = match blanks(behind) {
            0 => return None,
            gap => behind[gap..].split(ends).next()?,
        };
        // An option of `env` and an assignment are no executable.
        let assigned = name.split(|&byte| byte == b'/').next()?.contains(&b'=');
        (!name.starts_with(b"-") && !assigned)
            .then(|| word(last(name)))?
            .map(drop)
    };
    // Each form opens with one of three bytes, so every other place of the line costs one
    // comparison in the build script's unoptimized build.
    (0..line.len()).any(|at| {
        let rest = &line[at..];
        let form = match line[at] {
            b'C' => called(rest),
            b'"' if quote(line, at) => scripted(rest),
            b'e' => executed(rest),
            _ => None,
        };
        form.is_some()
    })
}

/// `lettered` yields each line of `held` that holds `python` in any ASCII case, once, in the
/// file's order and without its line feed. [`starts`] and [`launches`] take no other line. It
/// finds the word by its second letter through the library's byte search, which keeps the read
/// of every Rust source of the index a fraction of a second in the build script's unoptimized
/// build.
fn lettered(held: &[u8]) -> impl Iterator<Item = &[u8]> {
    // The offset of the first `byte` at or behind `from`, or the length of `held`. A slice
    // reads with no error.
    let next = |from: usize, byte: u8| {
        let from = from.min(held.len());
        let mut rest = &held[from..];
        let read = rest.skip_until(byte).unwrap_or_default();
        match from + read {
            behind if read > 0 && held[behind - 1] == byte => behind - 1,
            _ => held.len(),
        }
    };
    let mut ahead = [(b'y', next(0, b'y')), (b'Y', next(0, b'Y'))];
    std::iter::from_fn(move || {
        loop {
            let at = ahead[0].1.min(ahead[1].1);
            if at == held.len() {
                return None;
            }
            let opens = at.checked_sub(1);
            let found = opens.and_then(|opens| held.get(opens..opens + 6));
            let found = found.is_some_and(spelled);
            // Behind a line that holds the word, the search goes on behind its line feed.
            let end = if found { next(at, b'\n') } else { at };
            for (letter, offset) in &mut ahead {
                if *offset <= end {
                    *offset = next(end + 1, *letter);
                }
            }
            if found {
                let feed = held[..at].iter().rposition(|&byte| byte == b'\n');
                return Some(&held[feed.map_or(0, |feed| feed + 1)..end]);
            }
        }
    })
}

/// `findings` reads the entry at `path`. `held` is the bytes of a regular file and `None` for a
/// link, a submodule and every other entry, which the rule reads by its path alone.
///
/// # Panics
///
/// `findings` panics where the allocator refuses the copy of a starting line, which
/// [`bounded`] reports to a caller that holds a bound.
pub fn findings(path: &[u8], held: Option<&[u8]>) -> Vec<Finding> {
    let mut room = u64::MAX;
    bounded(path, held, &mut room).expect("the allocator holds the copy of a starting line")
}

/// [`bounded`] charges [`ALLOCATION`] bytes for the allocator's record of one buffer.
/// [`bounded`] charges twice [`ALLOCATION`] per finding because `Finding::Starts` owns two buffers.
const ALLOCATION: usize = 32;

/// `bounded` returns the findings of the entry at `path` and charges each finding to `room`.
/// When `held` is `None`, only `Finding::Named` and `Finding::Shell` can match.
/// A charge is the size of a `Finding`, twice [`ALLOCATION`], and the bytes the finding copies.
/// The copied bytes are the path and, for `Finding::Starts`, the matching line.
/// `bounded` returns `None` at the first finding whose charge exceeds `room`, and at the first
/// starting line for whose copy or place among the findings the allocator refuses the
/// reservation.
/// On failure, `room` retains only the deductions for earlier findings.
pub fn bounded(path: &[u8], held: Option<&[u8]>, room: &mut u64) -> Option<Vec<Finding>> {
    let record = u64::try_from(size_of::<Finding>() + 2 * ALLOCATION).ok()?;
    let mut charged = |bytes: usize| -> Option<()> {
        let cost = record.checked_add(u64::try_from(bytes).ok()?)?;
        *room = room.checked_sub(cost)?;
        Some(())
    };
    let mut found = Vec::new();
    let named = |ending: &&str| {
        let from = path.len().saturating_sub(ending.len());
        path[from..].eq_ignore_ascii_case(ending.as_bytes())
    };
    if ENDINGS.iter().any(named) {
        charged(path.len())?;
        found.push(Finding::Named(path.to_vec()));
    }
    let Some(held) = held else {
        if shell(path, b"") {
            charged(path.len())?;
            found.push(Finding::Shell(path.to_vec()));
        }
        return Some(found);
    };
    let first = held.split(|&byte| byte == b'\n').next().unwrap_or_default();
    if names(first) {
        charged(path.len())?;
        found.push(Finding::Interpreter(path.to_vec()));
    }
    let forms = sourced(path);
    let words = !forms && scanned(path, first);
    if words || forms {
        for line in lettered(held) {
            if (words && starts(line)) || (forms && launches(line)) {
                charged(path.len().checked_add(line.len())?)?;
                found.try_reserve(1).ok()?;
                found.push(Finding::Starts(copied(path)?, copied(line)?));
            }
        }
    }
    if shell(path, first) {
        charged(path.len())?;
        found.push(Finding::Shell(path.to_vec()));
    }
    Some(found)
}

/// `shown` writes `bytes` as one line of UTF-8: each byte sequence outside it as U+FFFD and each
/// control character as its escape.
pub fn shown(bytes: &[u8]) -> String {
    let mut line = String::new();
    for character in String::from_utf8_lossy(bytes).chars() {
        if character.is_control() {
            line.extend(character.escape_default());
        } else {
            line.push(character);
        }
    }
    line
}

/// `faults` returns one line for each fault of the tree whose entries gave `found`, in the order
/// of the paths' bytes. `left` is the port list, [`super::left::LEFT`] for a tree of the
/// repository: a starting line passes where the list holds a row of its path and its bytes that
/// no other line of the file has taken, and each row that no line takes is a fault.
pub fn faults(found: &[Finding], left: &[(&str, &str)]) -> Vec<String> {
    let mut rows: BTreeMap<(&[u8], &[u8]), usize> = BTreeMap::new();
    for (path, line) in left {
        *rows.entry((path.as_bytes(), line.as_bytes())).or_default() += 1;
    }
    let mut lines = Vec::new();
    for finding in found {
        let (path, fault) = match finding {
            Finding::Shell(_) => continue,
            Finding::Named(path) => (path, "the file's name is a Python file's".to_owned()),
            Finding::Interpreter(path) => (
                path,
                "the file's first line names a Python interpreter".to_owned(),
            ),
            Finding::Starts(path, line) => {
                match rows.get_mut(&(path.as_slice(), line.as_slice())) {
                    Some(free) if *free > 0 => {
                        *free -= 1;
                        continue;
                    }
                    _ => (
                        path,
                        format!("the line starts a Python interpreter: {}", shown(line)),
                    ),
                }
            }
        };
        lines.push((path.as_slice(), fault));
    }
    for ((path, line), free) in rows {
        for _ in 0..free {
            lines.push((
                path,
                format!(
                    "the port list names a line the file does not hold; remove its row from \
                     the list: {}",
                    shown(line)
                ),
            ));
        }
    }
    lines.sort();
    lines
        .into_iter()
        .map(|(path, fault)| format!("{}: {fault}", shown(path)))
        .collect()
}

/// The text that opens the port list in its source file.
const OPENS: &str = "pub const LEFT: &[(&str, &str)] = &[";

/// `listed` reads the rows of the port list from `source`, the text of its source file: after
/// the one [`OPENS`], which opens a line, each row is `(`, the path between double quotes, a comma, the line
/// between `r#"` and `"#`, an optional comma and `)`, with white space between the pieces.
/// Commas separate rows. The final comma is optional. `];` ends the list. The parser accepts
/// only whitespace after `];`. It returns `None` for a
/// text of any other form, a path that holds a backslash or a line feed and a line that holds
/// a line feed among them.
pub fn listed(source: &str) -> Option<Vec<(String, String)>> {
    let (ahead, mut rest) = source.split_once(OPENS)?;
    // The constant opens a line, so a comment that holds the same words opens no list.
    if rest.contains(OPENS) || !(ahead.is_empty() || ahead.ends_with('\n')) {
        return None;
    }
    let mut rows = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(behind) = rest.strip_prefix("];") {
            return behind.trim().is_empty().then_some(rows);
        }
        rest = rest.strip_prefix('(')?.trim_start();
        let (path, behind) = rest.strip_prefix('"')?.split_once('"')?;
        rest = behind.trim_start().strip_prefix(',')?.trim_start();
        let (line, behind) = rest.strip_prefix("r#\"")?.split_once("\"#")?;
        rest = behind.trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        rest = rest.strip_prefix(')')?.trim_start();
        rest = match rest.strip_prefix(',') {
            Some(behind) => behind,
            None if rest.starts_with("];") => rest,
            None => return None,
        };
        if path.contains(['\\', '\n']) || line.contains('\n') {
            return None;
        }
        rows.push((path.to_owned(), line.to_owned()));
    }
}
