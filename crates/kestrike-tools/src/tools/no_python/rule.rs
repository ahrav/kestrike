//! The rule reads one entry of a tree at a time and judges the findings of the whole tree.
//!
//! [`findings`] takes an entry's path and, for a regular file, its bytes. [`faults`] turns the
//! findings of every entry into the tree's faults: one for each path whose name is a Python
//! file's, one for each first line that names a Python interpreter, and one for each difference
//! between the lines that start one and the port list. A tree passes where [`faults`] returns no
//! line. The rule reads the tree alone: no commit before it, no file of the tree that lists
//! paths, no count.

use std::collections::BTreeMap;

/// The endings of a Python file's name, compared in any ASCII case.
pub const ENDINGS: [&str; 4] = [".py", ".pyi", ".pyw", ".ipynb"];

/// [`faults`] evaluates `Named`, `Interpreter`, and `Starts`; the range check compares `Shell`
/// paths between a commit and its first parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// The path ends in one of [`ENDINGS`].
    Named(Vec<u8>),
    /// The entry is a regular file whose first line is a script's and holds `python` in any
    /// ASCII case.
    Interpreter(Vec<u8>),
    /// A line that [`starts`] takes, in a regular file that [`scanned`] takes: the path and the
    /// line without its line feed.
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

/// `scanned` tells whether the rule reads the lines of the file at `path` whose first line is
/// `first`: a file whose name ends in `.sh`, a script, a `.yml` or `.yaml` file under
/// `.github/`, a file named `Makefile`, `makefile` or `GNUmakefile` or whose name ends in `.mk`,
/// and a file under `scripts/` whose name ends in neither `.json` nor `.jsonl`.
pub fn scanned(path: &[u8], first: &[u8]) -> bool {
    let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
    let ends = |ending: &[u8]| name.ends_with(ending);
    let workflow = path.starts_with(b".github/") && (ends(b".yml") || ends(b".yaml"));
    let makefile = matches!(name, b"Makefile" | b"makefile" | b"GNUmakefile") || ends(b".mk");
    let entry = path.starts_with(b"scripts/") && !ends(b".json") && !ends(b".jsonl");
    ends(b".sh") || script(first) || workflow || makefile || entry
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
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    if line.iter().find(|byte| !blank(byte)) == Some(&b'#') {
        return false;
    }
    (0..line.len()).any(|at| {
        let Some(rest) = line[at..].strip_prefix(b"python") else {
            return false;
        };
        let version = |byte: &&u8| byte.is_ascii_digit() || **byte == b'.';
        let digits = rest.iter().take_while(version).count();
        // The free-threaded build's name ends in `t` behind the last digit of its version.
        let threaded =
            digits > 0 && rest[digits - 1].is_ascii_digit() && rest.get(digits) == Some(&b't');
        let end = digits + usize::from(threaded);
        let joined = match &line[..at] {
            [.., before, b'-'] => name(before),
            [.., before] => name(before) || *before == b'.',
            [] => false,
        };
        let goes_on = |byte: &u8| name(byte) || *byte == b'-';
        !joined && !rest.get(end).is_some_and(goes_on)
    })
}

/// `findings` reads the entry at `path`. `held` is the bytes of a regular file and `None` for a
/// link, a submodule and every other entry, which the rule reads by its path alone.
pub fn findings(path: &[u8], held: Option<&[u8]>) -> Vec<Finding> {
    let mut room = u64::MAX;
    bounded(path, held, &mut room).unwrap_or_default()
}

/// [`bounded`] charges [`ALLOCATION`] bytes for the allocator's record of one buffer.
/// [`bounded`] charges twice [`ALLOCATION`] per finding because `Finding::Starts` owns two buffers.
const ALLOCATION: usize = 32;

/// `bounded` returns the findings of the entry at `path` and charges each finding to `room`.
/// When `held` is `None`, only `Finding::Named` and `Finding::Shell` can match.
/// A charge is the size of a `Finding`, twice [`ALLOCATION`], and the bytes the finding copies.
/// The copied bytes are the path and, for `Finding::Starts`, the matching line.
/// `bounded` returns `None` at the first finding whose charge exceeds `room`.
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
    let mut lines = held.split(|&byte| byte == b'\n');
    let first = lines.next().unwrap_or_default();
    let letters = |piece: &[u8]| piece.eq_ignore_ascii_case(b"python");
    if script(first) && first.windows(6).any(letters) {
        charged(path.len())?;
        found.push(Finding::Interpreter(path.to_vec()));
    }
    if scanned(path, first) {
        for line in std::iter::once(first).chain(lines) {
            if starts(line) {
                charged(path.len().checked_add(line.len())?)?;
                found.push(Finding::Starts(path.to_vec(), line.to_vec()));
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
