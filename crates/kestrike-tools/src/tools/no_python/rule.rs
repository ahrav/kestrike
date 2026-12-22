//! The rule reads one entry of a tree at a time and judges the findings of the whole tree.
//!
//! [`findings`] takes an entry's path and, for a regular file, its bytes. [`faults`] turns the
//! findings of every entry into the tree's faults: one for each path whose name is a Python
//! file's, one for each first line that names a Python interpreter, one for each line of a Rust
//! source that names one as a program to start, and one for each difference
//! between the lines that start one and the port list. A line starts one by [`starts`] in a file
//! [`scanned`] takes that is no Rust source, and by [`invokes`] in a Rust source outside the
//! rule's own two directories. A tree passes where [`faults`] returns no
//! line. The rule reads the tree alone: no commit before it, no file of the tree that lists
//! paths, no count.

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;

/// The endings of a Python file's name, compared in any ASCII case.
pub const ENDINGS: [&str; 4] = [".py", ".pyi", ".pyw", ".ipynb"];

/// [`faults`] evaluates `Named`, `Interpreter`, `Starts` and `Launches`; the range check compares
/// `Shell` paths between a commit and its first parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finding {
    /// The path ends in one of [`ENDINGS`].
    Named(Vec<u8>),
    /// The entry is a regular file whose first line is a script's and holds `python` in any
    /// ASCII case.
    Interpreter(Vec<u8>),
    /// A line that [`starts`] takes, in a regular file that [`scanned`] takes and [`source`] does
    /// not, or a line that
    /// [`invokes`] takes and [`launches`] does not, in a Rust source outside the rule's own two
    /// directories: the path and the line without its line feed.
    Starts(Vec<u8>, Vec<u8>),
    /// A line that [`launches`] takes, in a regular file that [`source`] takes: the path and the
    /// line without its line feed. No row of the port list passes it.
    Launches(Vec<u8>, Vec<u8>),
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

/// `lettered` tells whether `text` holds `python` in any ASCII case.
fn lettered(text: &[u8]) -> bool {
    let letters = |piece: &[u8]| piece.eq_ignore_ascii_case(b"python");
    text.windows(6).any(letters)
}

/// `names` tells whether `first`, the first line of a file or of a string literal's text, is a
/// script's and holds `python` in any ASCII case.
fn names(first: &[u8]) -> bool {
    script(first) && lettered(first)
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
/// `first` by [`starts`]: a file whose name ends in `.sh`, a script, a `.yml` or `.yaml` file under
/// `.github/`, a file named `Makefile`, `makefile` or `GNUmakefile` or whose name ends in `.mk`,
/// and a file under `scripts/` whose name ends in neither `.json` nor `.jsonl`. A Rust source
/// that [`source`] takes is read by [`launches`] and [`invokes`] alone, whatever this function
/// says of it.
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
        let end = version(rest);
        let joined = match &line[..at] {
            [.., before, b'-'] => name(before),
            [.., before] => name(before) || *before == b'.',
            [] => false,
        };
        let goes_on = |byte: &u8| name(byte) || *byte == b'-';
        !joined && !rest.get(end).is_some_and(goes_on)
    })
}

/// `version` returns how many of the bytes of `rest`, which stand behind `python`, belong to the
/// interpreter's name: digits and dots, and one `t` behind a digit, which ends the name of the
/// free-threaded build.
fn version(rest: &[u8]) -> usize {
    let part = |byte: &&u8| byte.is_ascii_digit() || **byte == b'.';
    let digits = rest.iter().take_while(part).count();
    let threaded =
        digits > 0 && rest[digits - 1].is_ascii_digit() && rest.get(digits) == Some(&b't');
    digits + usize::from(threaded)
}

/// `source` tells whether the rule reads the file at `path` as Rust source: its name ends in
/// `.rs`.
pub fn source(path: &[u8]) -> bool {
    path.ends_with(b".rs")
}

/// `program` tells whether `word` names a Python interpreter as a program: `python` and the
/// version [`starts`] reads behind it and nothing more, alone or as the last part of a path.
fn program(word: &[u8]) -> bool {
    let name = word.rsplit(|&byte| byte == b'/').next().unwrap_or(word);
    name.strip_prefix(b"python")
        .is_some_and(|rest| version(rest) == rest.len())
}

/// One piece of Rust source outside its comments and its char literals.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece<'a> {
    /// An identifier, a keyword or a number.
    Word(&'a [u8]),
    /// A string literal: the bytes between its quotes as the source spells them, and whether a
    /// backslash escapes among them, which it does in every literal that is not raw.
    Text(&'a [u8], bool),
    /// Any other byte that is no white space.
    Mark(u8),
}

/// `closing` returns the offset in `rest`, which opens with `"`, of the quote that closes the
/// literal, a backslash taking the byte behind it, or the length of `rest` where none closes it.
fn closing(rest: &[u8]) -> usize {
    let mut at = 1;
    while let Some(&byte) = rest.get(at) {
        match byte {
            b'"' => return at,
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    rest.len()
}

/// `character` returns the length of the char literal that opens `rest`, which opens with `'`,
/// and `None` where that quote opens a lifetime or a label. A literal holds an escape, which
/// ends at the next quote behind the escaped byte, or one character of one to four bytes.
fn character(rest: &[u8]) -> Option<usize> {
    let first = *rest.get(1)?;
    if first == b'\\' {
        let close = rest.get(3..)?.iter().position(|&byte| byte == b'\'')?;
        return Some(close + 4);
    }
    let length = match first {
        0..0xc0 => 1,
        0xc0..0xe0 => 2,
        0xe0..0xf0 => 3,
        _ => 4,
    };
    (first != b'\'' && rest.get(length + 1) == Some(&b'\'')).then_some(length + 2)
}

/// `blank` returns the length of the white space outside ASCII that opens `rest`, by Rust's own
/// list: U+0085, U+200E, U+200F, U+2028 and U+2029. It returns 0 where none opens it.
fn blank(rest: &[u8]) -> usize {
    match rest {
        [0xc2, 0x85, ..] => 2,
        [0xe2, 0x80, 0x8e | 0x8f | 0xa8 | 0xa9, ..] => 3,
        _ => 0,
    }
}

/// `pieces` cuts Rust source into its pieces, each with the offset of its first byte. A line
/// comment, a block comment with the comments nested in it and a char literal hold no piece. A
/// string literal is one piece, its prefix `b` or `c` and, where it is raw, its `r` and `#` marks
/// aside. A comment or a string literal that never closes runs to the end of the source, and a
/// quote that opens no char literal stays a mark. A byte order mark ahead of the first piece is
/// no piece, and neither is white space, Rust's white space outside ASCII and a vertical tab
/// among it. A raw identifier is the word behind its `r#`. The pieces take `most` bytes at the
/// most: the room for them is charged and reserved ahead of each turn, and a spent limit or a
/// refused reserve gives `None`.
fn pieces(held: &[u8], most: usize) -> Option<Vec<(usize, Piece<'_>)>> {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80;
    // The length of the word that opens `text`, which ends at white space outside ASCII as well.
    let run = |text: &[u8]| {
        let mut wide = false;
        let goes_on = |byte: &&u8| {
            wide |= **byte >= 0x80;
            word(**byte)
        };
        let length = text.iter().take_while(goes_on).count();
        let ends = || (0..length).find(|&at| blank(&text[at..]) > 0);
        if wide {
            ends().unwrap_or(length)
        } else {
            length
        }
    };
    let mut found: Vec<(usize, Piece<'_>)> = Vec::new();
    let mut at = 3 * usize::from(held.starts_with(b"\xef\xbb\xbf"));
    while let Some(&byte) = held.get(at) {
        // A turn adds two pieces at the most.
        if found.capacity() - found.len() < 2 {
            let more = found.len().max(32);
            let room = found.len().checked_add(more)?;
            if room.checked_mul(size_of::<(usize, Piece<'_>)>())? > most {
                return None;
            }
            found.try_reserve_exact(more).ok()?;
        }
        let rest = &held[at..];
        if rest.starts_with(b"//") {
            let line = rest.iter().position(|&byte| byte == b'\n');
            at += line.unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            let (mut depth, mut end) = (1_usize, 2);
            while depth > 0 && end < rest.len() {
                let (opens, closes) = (
                    rest[end..].starts_with(b"/*"),
                    rest[end..].starts_with(b"*/"),
                );
                depth = depth + usize::from(opens) - usize::from(closes);
                end += if opens || closes { 2 } else { 1 };
            }
            at += end;
        } else if byte == b'"' {
            let end = closing(rest);
            found.push((at, Piece::Text(&rest[1..end], true)));
            at += end + 1;
        } else if byte == b'\'' {
            at += character(rest).unwrap_or_else(|| {
                // A lifetime or a label: its name is a word, and no prefix of a literal behind it.
                found.push((at, Piece::Mark(byte)));
                let name = run(&rest[1..]);
                if name > 0 {
                    found.push((at + 1, Piece::Word(&rest[1..=name])));
                }
                1 + name
            });
        } else if byte >= 0x80 && blank(rest) > 0 {
            at += blank(rest);
        } else if word(byte) {
            let length = run(rest);
            let (name, behind) = rest.split_at(length);
            let marks = behind.iter().take_while(|&&byte| byte == b'#').count();
            if matches!(name, b"b" | b"c") && behind.first() == Some(&b'"') {
                let end = closing(behind);
                found.push((at, Piece::Text(&behind[1..end], true)));
                at += length + end + 1;
            } else if matches!(name, b"r" | b"br" | b"cr") && behind.get(marks) == Some(&b'"') {
                // A raw literal ends at the first quote that as many `#` marks follow as open it.
                let body = &behind[marks + 1..];
                let closes = |quote: &usize| {
                    let behind = body[quote + 1..].iter().take(marks);
                    body[*quote] == b'"' && behind.filter(|&&byte| byte == b'#').count() == marks
                };
                let end = (0..body.len()).find(closes).unwrap_or(body.len());
                found.push((at, Piece::Text(&body[..end], false)));
                at += length + 2 * marks + end + 2;
            } else if name == b"r" && marks == 1 && run(&behind[1..]) > 0 {
                let length = run(&behind[1..]);
                found.push((at, Piece::Word(&behind[1..=length])));
                at += 2 + length;
            } else {
                found.push((at, Piece::Word(name)));
                at += length;
            }
        } else {
            if !byte.is_ascii_whitespace() && byte != 0x0b {
                found.push((at, Piece::Mark(byte)));
            }
            at += 1;
        }
    }
    Some(found)
}

/// `spelled` returns the bytes a string literal holds: `text` as it stands where the literal is
/// raw, and otherwise `text` with `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"` read as the bytes
/// they spell and a backslash at a line's end read as nothing, with the white space behind it.
/// Every other escape stands as the source spells it.
fn spelled(text: &[u8], escapes: bool) -> Vec<u8> {
    if !escapes {
        return text.to_vec();
    }
    let mut held = Vec::with_capacity(text.len());
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        at += 1;
        if byte != b'\\' {
            held.push(byte);
            continue;
        }
        match text.get(at) {
            Some(b'n') => held.push(b'\n'),
            Some(b'r') => held.push(b'\r'),
            Some(b't') => held.push(b'\t'),
            Some(b'0') => held.push(0),
            Some(&quoted @ (b'\\' | b'\'' | b'"')) => held.push(quoted),
            Some(&feed @ (b'\n' | b'\r')) if feed == b'\n' || text.get(at + 1) == Some(&b'\n') => {
                let blank = |byte: &&u8| byte.is_ascii_whitespace();
                at += text[at..].iter().take_while(blank).count();
                continue;
            }
            _ => {
                held.push(byte);
                continue;
            }
        }
        at += 1;
    }
    held
}

/// `executes` tells whether the word behind an `exec` of `line`, a line of a script's text, is an
/// absolute path to a Python interpreter, the quote marks around the word aside. A word ends at
/// white space and at a shell operator: `;`, `&`, `|`, `<`, `>`, `(` and `)`.
fn executes(line: &[u8]) -> bool {
    let ends = |byte: &u8| byte.is_ascii_whitespace() || b";&|<>()".contains(byte);
    let mut words = line.split(ends).filter(|word| !word.is_empty());
    let quote = |byte: &u8| matches!(byte, b'"' | b'\'');
    while let Some(word) = words.next() {
        if word != b"exec" {
            continue;
        }
        let Some(given) = words.next() else {
            return false;
        };
        let from = given.iter().take_while(|byte| quote(byte)).count();
        let to = given.len() - given.iter().rev().take_while(|byte| quote(byte)).count();
        let path = given.get(from..to).unwrap_or_default();
        if path.starts_with(b"/") && program(path) {
            return true;
        }
    }
    false
}

/// `found` tells whether `take` holds for the offset of some `byte` of `held`, tried in order. It
/// finds each `byte` through the standard library's search of a reader, which reads a slice
/// many bytes at a step.
fn found(held: &[u8], byte: u8, mut take: impl FnMut(usize) -> bool) -> bool {
    let mut rest = held;
    while let Ok(1..) = rest.skip_until(byte) {
        let at = held.len() - rest.len() - 1;
        if held[at] == byte && take(at) {
            return true;
        }
    }
    false
}

/// `spells` tells where `held` spells the interpreter's name as a form of [`launches`] holds it:
/// `python` and its version directly behind a `"`, the first of the pair, or directly behind a
/// `/`, the second, with a quote mark, a backslash, white space, a shell operator or the end of
/// `held` behind the version. A name behind a backslash at a line's end and the white space
/// behind it stands behind the byte ahead of that backslash, as [`spelled`] joins it.
fn spells(held: &[u8]) -> (bool, bool) {
    let (mut alone, mut path) = (false, false);
    found(held, b'y', |at| {
        let name = at
            .checked_sub(1)
            .and_then(|from| held[from..].strip_prefix(b"python"));
        let ends = name.is_some_and(|rest| {
            let closes = |byte: &u8| byte.is_ascii_whitespace() || b"\"'\\;&|<>()".contains(byte);
            rest.get(version(rest)).is_none_or(closes)
        });
        if !ends {
            return false;
        }
        let ahead = &held[..at - 1];
        let joined = ahead.trim_ascii_end();
        let feed = |byte: &u8| b"\r\n".contains(byte);
        let broken = joined.ends_with(b"\\") && ahead.get(joined.len()).is_some_and(feed);
        match joined[..joined.len() - usize::from(broken)].last() {
            Some(b'"') if broken || joined.len() == ahead.len() => alone = true,
            Some(b'/') if broken || joined.len() == ahead.len() => path = true,
            _ => {}
        }
        alone && path
    });
    (alone, path)
}

/// `launches` returns each line of the Rust source `held` that names a Python interpreter as a
/// program to start, in the source's order and once each, without its line feed. The name is the
/// one [`starts`] reads, `python` alone or with a version, and such a line holds one of three
/// forms:
///
/// - the one argument of a `Command::new`, behind any `&` and with or without a comma behind it:
///   a string literal that spells the name,
///   alone or as the last part of a path, or a constant or static of this source whose value is
///   such a literal, named alone or by a path. A path of module words places the constant at
///   a module this source holds; a constant so placed passes where each constant of its name
///   there is a `const` whose value is a literal other than the name, and every other
///   constant counts as any constant of this source under that name. `<Command>::new` is the same
///   start, and so is one with a generic list behind `new` or in the constant's path;
/// - the value of a constant or static: a string literal that spells an absolute path whose last
///   part is the name;
/// - the opening of a string literal that spells a script's text, its first line opening with
///   `#!` and a word, in which the word behind an `exec` is such an absolute path.
///
/// A comment and a char literal hold no form. A literal of the first two forms counts by the
/// bytes the source spells between its quotes, and a script's text by the bytes [`spelled`]
/// gives for it. The function reads one source by its text, so these pass it: a name the source
/// spells in pieces, with an escape or builds at run time, a constant of another source that
/// no constant of this source shares its name with, a
/// program that a function looks up on the `PATH`, a start behind another program or through a
/// function other than `Command::new`, a line of a script's text that the shell itself joins
/// with the next, a literal in parentheses, and the code of a doctest, which stands in a
/// comment. An `exec` in a comment of a script's text is refused as one in its code is. An
/// `exec` of the bare name, which the `PATH` resolves, and a script's text with no `#!` line
/// hold no form of this function either, and [`invokes`] reads both.
///
/// The pieces of the source take `most` bytes at the most, [`SCRATCH`] for a tree. The bytes
/// counted are the room that the reader asks for the pieces ahead of each growth, so a source
/// whose pieces would fit in less can pass the limit: a source whose request passes it has no
/// list of lines, `None`, and so has one for whose pieces the memory is refused.
pub fn launches(held: &[u8], most: usize) -> Option<Vec<&[u8]>> {
    // The first form and its constant spell the bare name behind a literal's quote in a source
    // that names `Command`, and every other form spells the name behind a `/`, in each case
    // with or without a continuation between the two. A source that spells neither, its
    // comments among its bytes, is read no further, which spares each build the cutting of
    // nearly every source.
    let (alone, path) = spells(held);
    let starts = || found(held, b'C', |at| held[at..].starts_with(b"Command"));
    if !(path || alone && starts()) {
        return Some(Vec::new());
    }
    let pieces = pieces(held, most)?;
    let at = |index: usize| pieces.get(index).map(|(_, piece)| *piece);
    let mark = |index: usize, byte: u8| at(index) == Some(Piece::Mark(byte));
    let text = |index: usize| match at(index) {
        Some(Piece::Text(text, _)) => Some(text),
        _ => None,
    };
    // A named scope is the block of a `mod`. `opened` holds each one with the scope around it,
    // its name and whether it stands deeper than that scope's own braces, as in a function's
    // body, behind the source itself at index 0; `open` holds the brace depth and the index of
    // each one that stands open.
    let mut opened: Vec<(usize, &[u8], bool)> = vec![(0, b"", false)];
    let mut open: Vec<(usize, usize)> = Vec::new();
    let (mut braces, mut opening) = (0_usize, None);
    // Each constant and static with its scope, whether its value names the interpreter, and
    // whether it tells a start what it names: a `const` at its scope's own depth whose value
    // is one string literal with no backslash that is not the interpreter's. Each name that a
    // `use` brings into a scope, `*` where it brings every name. The scope of each word
    // `Command`.
    let mut declared = Vec::new();
    let mut brought: Vec<(usize, &[u8])> = Vec::new();
    let mut sites = BTreeMap::new();
    let mut named = BTreeSet::new();
    // Whether the item whose keyword stands at `index` is plain: ahead of it, behind a `pub`
    // where one stands, the source opens or a `;`, a `{` or a `}` stands, and so no attribute,
    // which can disable or rewrite the item, and no `pub(..)`.
    let edge = |index: usize| {
        let ahead = index - usize::from(index > 0 && at(index - 1) == Some(Piece::Word(b"pub")));
        ahead == 0 || matches!(at(ahead - 1), Some(Piece::Mark(b';' | b'{' | b'}')))
    };
    for (index, (offset, piece)) in pieces.iter().enumerate() {
        let (level, scope) = open.last().copied().unwrap_or_default();
        match piece {
            Piece::Mark(b'{') => {
                braces += 1;
                if let Some((name, deep)) = opening.take() {
                    opened.push((scope, name, deep));
                    open.push((braces, opened.len() - 1));
                }
            }
            Piece::Mark(b'}') => {
                if open.last().is_some_and(|(depth, _)| *depth == braces) {
                    open.pop();
                }
                braces = braces.saturating_sub(1);
            }
            // A `mod` with no block names a module that this source does not hold: its name
            // has no place, as a name that a `use` brings.
            Piece::Mark(b';') => brought.extend(opening.take().map(|(name, _)| (scope, name))),
            Piece::Word(b"mod") => {
                if let Some(Piece::Word(name)) = at(index + 1) {
                    // A module below its scope's own depth, one that is no plain item and one
                    // whose block opens with a `#` are no module that a path's word names.
                    let deep = braces > level || !edge(index) || mark(index + 3, b'#');
                    opening = Some((name, deep));
                }
            }
            Piece::Word(b"Command") => drop(sites.insert(index, scope)),
            // A `use` holds words, `::`, braces, commas and `*` up to its `;`. It brings the
            // last word of each path, behind an `as` where one stands, every name by a `*`,
            // by a `self` in braces the word ahead of those braces, and every name by braces
            // that no word stands ahead of.
            Piece::Word(b"use") => {
                let (mut groups, mut last) = (Vec::new(), &b""[..]);
                for (ahead, (_, piece)) in pieces.iter().enumerate().skip(index + 1) {
                    let ends = matches!(at(ahead + 1), Some(Piece::Mark(b',' | b';' | b'}')));
                    match piece {
                        Piece::Mark(b'*') => brought.push((scope, b"*")),
                        Piece::Mark(b'{') => {
                            if !mark(ahead - 1, b':') {
                                brought.push((scope, b"*"));
                            }
                            groups.push(last);
                        }
                        Piece::Mark(b'}') => drop(groups.pop()),
                        Piece::Word(b"self") if ends => {
                            brought.extend(groups.last().map(|group| (scope, *group)));
                            if mark(ahead - 1, b':') {
                                brought.push((scope, b"*"));
                            }
                        }
                        Piece::Word(word) if ends => brought.push((scope, *word)),
                        Piece::Word(word) => last = *word,
                        Piece::Mark(b':' | b',') => {}
                        _ => break,
                    }
                }
            }
            // `'static` names a lifetime and declares nothing.
            Piece::Word(kind @ (b"const" | b"static")) if index == 0 || !mark(index - 1, b'\'') => {
                let name = index + 1 + usize::from(at(index + 1) == Some(Piece::Word(b"mut")));
                let Some(Piece::Word(constant)) = at(name) else {
                    continue;
                };
                // A declaration has a `:` behind its name, which the `const` of a raw pointer's
                // type has not. The value stands behind the first `=` outside a bracketed type,
                // where no `;` and no `{` comes first.
                let mut depth = 0_usize;
                let ends = |(_, piece): &(usize, Piece<'_>)| {
                    match piece {
                        Piece::Mark(b'[') => depth += 1,
                        Piece::Mark(b']') => depth = depth.saturating_sub(1),
                        Piece::Mark(b'=' | b';' | b'{') => return depth == 0,
                        _ => {}
                    }
                    false
                };
                let Some(equals) = pieces[name..].iter().position(ends) else {
                    continue;
                };
                let value = name + equals + 1;
                if !mark(name + 1, b':') || !mark(value - 1, b'=') {
                    continue;
                }
                let literal = text(value).filter(|_| mark(value + 1, b';'));
                let python = literal.is_some_and(program);
                let plain = literal.is_some_and(|text| !program(text) && !text.contains(&b'\\'));
                // A `!` between the name and the `=` is a macro's in the type, which can hold
                // an `=` of its own.
                let typed = &pieces[name..name + equals];
                let banged = typed.iter().any(|(_, piece)| *piece == Piece::Mark(b'!'));
                let tells = *kind == b"const" && braces == level && plain && edge(index) && !banged;
                declared.push((scope, constant, python, tells));
                if python && literal.is_some_and(|path| path.starts_with(b"/")) {
                    named.insert(pieces[value].0);
                }
            }
            // A cooked literal may open with a backslash at a line's end, ahead of its `#!`.
            Piece::Text(text, escapes)
                if text.starts_with(b"#!") || (*escapes && text.starts_with(b"\\")) =>
            {
                let script_text = spelled(text, *escapes);
                let mut lines = script_text.split(|&byte| byte == b'\n');
                if script(lines.next().unwrap_or_default()) && lines.any(executes) {
                    named.insert(*offset);
                }
            }
            _ => {}
        }
    }
    // The index behind a generic list `::<..>` that opens at `index`, and `index` where none
    // opens there or the list never closes.
    let generics = |index: usize| {
        let mut depth = 0_usize;
        let closes = |end: &usize| {
            depth += usize::from(mark(*end, b'<'));
            depth -= usize::from(mark(*end, b'>'));
            depth == 0
        };
        let opens = mark(index, b':') && mark(index + 1, b':') && mark(index + 2, b'<');
        let closed = opens
            .then(|| (index + 2..pieces.len()).find(closes))
            .flatten();
        closed.map_or(index, |end| end + 1)
    };
    // Whether the constant that a start in the module `site` names by `name`, behind the words
    // `path`, holds the interpreter's name. It does where a constant of any scope of the
    // source under that name does, unless a path of module words places the constant and the
    // module it reaches tells what the name is: a name that only matches by its spelling can
    // add a finding and takes none away. The path opens with `self`, with `super` words or
    // with a module's name, and goes on by modules' names; a bare name, `Self`, `crate` and a
    // type's word place nothing. A word names a module where the module it is looked up in
    // holds one `mod` block of that name, at its own depth, where no `use` there brings the
    // word or every name, and where the source spells the word nowhere but behind `mod` or
    // beside `::`. The module reached tells the name where no `use` there brings it or every
    // name and each constant of the name there is a `const` at the module's own depth whose
    // value is one string literal with no backslash that is not the interpreter's.
    let resolved = |site: usize, path: &[&[u8]], name: &[u8]| {
        let brings = |within: usize, word: &[u8]| {
            let here = |(scope, name): &(usize, &[u8])| {
                *scope == within && (*name == word || *name == b"*")
            };
            brought.iter().any(here)
        };
        // Whether the source spells `word` only as a module's name or as a word of a path.
        let pathed = |word: &[u8]| {
            let spells = |index: &usize| at(*index) == Some(Piece::Word(word));
            (0..pieces.len()).filter(spells).all(|index| {
                let behind = index > 0 && at(index - 1) == Some(Piece::Word(b"mod"));
                let ahead = index > 1 && mark(index - 1, b':') && mark(index - 2, b':');
                // Two colons behind the word and no third: a bound that opens with `::`, as
                // `T: ::a::Tool`, puts three behind the word it declares.
                let far = mark(index + 1, b':') && mark(index + 2, b':') && !mark(index + 3, b':');
                behind || ahead || far
            })
        };
        // The one module that `word` names inside the module `from`.
        let inside = |from: usize, word: &[u8]| {
            let names = |at: &usize| opened[*at].0 == from && opened[*at].1 == word;
            let mut found = (1..opened.len()).filter(names);
            match (found.next(), found.next()) {
                (Some(at), None)
                    if !opened[at].2 && !brings(from, word) && pathed(word) && word.is_ascii() =>
                {
                    Some(at)
                }
                _ => None,
            }
        };
        let mut reached = (!path.is_empty()).then_some(site);
        for (index, word) in path.iter().enumerate() {
            let leads = path[..index]
                .iter()
                .all(|word| matches!(*word, b"self" | b"super"));
            reached = reached.and_then(|from| match *word {
                b"self" if index == 0 => Some(from),
                b"super" if leads && from != 0 => Some(opened[from].0),
                b"self" | b"super" | b"Self" | b"crate" => None,
                word => inside(from, word),
            });
        }
        let named = |module: &usize| {
            let own = |(scope, constant, _, _): &&(usize, &[u8], bool, bool)| {
                scope == module && *constant == name
            };
            let mut own = declared.iter().filter(own).peekable();
            own.peek().is_some() && own.all(|constant| constant.3) && !brings(*module, name)
        };
        let anywhere =
            |(_, constant, python, _): &(usize, &[u8], bool, bool)| *constant == name && *python;
        // A source that holds `r#mod`, which the pieces read as the word that opens a module,
        // or `macro_rules`, whose text stands in another module than its call, places nothing.
        let holds = |word: &[u8]| found(held, word[0], |at| held[at..].starts_with(word));
        let placed = || !holds(b"r#mod") && !holds(b"macro_rules");
        declared.iter().any(anywhere) && !(reached.as_ref().is_some_and(named) && placed())
    };
    for index in 0..pieces.len() {
        if at(index) != Some(Piece::Word(b"Command")) {
            continue;
        }
        // `<Command>::new` is the plain form with its type in angle brackets, and a generic
        // list may stand between `new` and the call's parenthesis.
        let colons = index + 1 + usize::from(mark(index + 1, b'>'));
        let opens = mark(colons, b':')
            && mark(colons + 1, b':')
            && at(colons + 2) == Some(Piece::Word(b"new"));
        let open = generics(colons + 3);
        if !opens || !mark(open, b'(') {
            continue;
        }
        let mut given = open + 1;
        while mark(given, b'&') {
            given += 1;
        }
        // A path may lead to a constant, as `Self::NAME` and `Runner::<u8>::NAME` do: its last
        // word names the constant and the words ahead of it the constant's scope.
        let mut path = Vec::new();
        let mut listed = false;
        while let Some(Piece::Word(word)) = at(given) {
            let behind = generics(given + 1);
            if !(mark(behind, b':') && mark(behind + 1, b':')) {
                break;
            }
            listed |= behind != given + 1;
            path.push(word);
            given = behind + 2;
        }
        // A path with a generic list behind one of its words is a type's, and counts as a
        // bare name.
        if listed {
            path.clear();
        }
        let site = sites.get(&index).copied().unwrap_or_default();
        let started = match at(given) {
            Some(Piece::Word(constant)) => resolved(site, &path, constant),
            _ => text(given).is_some_and(program),
        };
        // A comma may stand behind the one argument, as rustfmt writes a call it breaks.
        let closes = given + 1 + usize::from(mark(given + 1, b','));
        if started && mark(closes, b')') {
            named.insert(pieces[given].0);
        }
    }
    let mut lines = BTreeSet::new();
    for offset in named {
        let before = held[..offset].iter().rposition(|&byte| byte == b'\n');
        lines.insert(before.map_or(0, |feed| feed + 1));
    }
    let line = |from: usize| {
        let length = held[from..].iter().position(|&byte| byte == b'\n');
        &held[from..from + length.unwrap_or(held.len() - from)]
    };
    Some(lines.into_iter().map(line).collect())
}

/// The most bytes that the pieces of one Rust source take while the rule reads it.
pub const SCRATCH: usize = 1 << 27;

/// Why [`bounded`] gives no findings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spent {
    /// The findings take more than the room given, or the allocator refuses the place of a
    /// finding of a line or a copy of its bytes.
    Room,
    /// The pieces of a Rust source take more than [`SCRATCH`] bytes, or their memory is refused.
    Scratch,
}

/// The rule's own two directories. A Rust source below one holds the texts [`invokes`] takes as
/// the rule's words and its cases, and the rule reads none of them by that function.
const OWN: [&[u8]; 2] = [
    b"crates/kestrike-tools/src/tools/no_python/",
    b"crates/kestrike-tools/tests/no_python/",
];

/// `ends` tells whether `byte` ends a word of a shell line: a space, a tab, a line feed, a
/// carriage return, `<`, `>`, `|`, `&`, `;`, `(`, `)`, a quote mark and a backtick.
fn ends(byte: &u8) -> bool {
    b" \t\n\r<>|&;()\"'`".contains(byte)
}

/// `runs` tells whether `text`, the bytes a string literal spells, holds `exec` or `env`, one
/// space or tab or more, and the executable's word, which names a Python interpreter by
/// [`program`]. The word runs to the text's end or to its first byte that [`ends`] takes, and a
/// word that opens with `-` or holds `=` ahead of its first `/` is none.
fn runs(text: &[u8]) -> bool {
    found(text, b'e', |at| {
        let rest = &text[at..];
        let behind = rest
            .strip_prefix(b"exec")
            .or_else(|| rest.strip_prefix(b"env"));
        let Some(behind) = behind else {
            return false;
        };
        let blank = |byte: &&u8| matches!(byte, b' ' | b'\t');
        let gap = behind.iter().take_while(blank).count();
        let word = behind[gap..].split(ends).next().unwrap_or_default();
        // An option opens with `-` and an assignment holds `=` ahead of any `/`: neither is the
        // executable.
        let ahead = word.split(|&byte| byte == b'/').next().unwrap_or_default();
        gap > 0 && !word.starts_with(b"-") && !ahead.contains(&b'=') && program(word)
    })
}

/// `carries` tells whether `line`, a line of a text without its line feed, ends in a backslash,
/// a carriage return aside. In a literal with escapes the bytes of the next line then stand on
/// the same line of the text the literal spells.
fn carries(line: &[u8]) -> bool {
    line.strip_suffix(b"\r").unwrap_or(line).ends_with(b"\\")
}

/// `opening` returns the first line of `text` as the source spells it, with its line feed and
/// with each line that a backslash at a line's end carries it on to.
fn opening(text: &[u8]) -> &[u8] {
    let mut end = 0;
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        end += line.len();
        if !line.strip_suffix(b"\n").is_some_and(carries) {
            break;
        }
    }
    &text[..end]
}

/// `heads` tells whether `text` opens with `#!` and holds `python` in any ASCII case on its
/// [`opening`] line.
fn heads(text: &[u8]) -> bool {
    text.starts_with(b"#!") && lettered(opening(text))
}

/// `words` tells whether `text` spells the interpreter's name where the word behind an `exec`
/// or an `env` holds it: `python` and its version behind a `/`, white space or the escape of a
/// tab, with the end of `text`, a byte that [`ends`] a word or a backslash behind the version,
/// and with a call ahead of it by [`calls`].
fn words(text: &[u8]) -> bool {
    // Each name ahead of `read` was read and its line held no call, so a later name's line is
    // searched for one from `read` on: the search reads a byte once, however many names a line
    // holds.
    let mut read = 0;
    found(text, b'y', |at| {
        // Most of a source's `y` bytes stand in another word, which the next byte tells.
        if text.get(at + 1) != Some(&b't') {
            return false;
        }
        let name = at
            .checked_sub(1)
            .and_then(|from| text[from..].strip_prefix(b"python"));
        let Some(rest) = name else {
            return false;
        };
        let ahead = &text[..at - 1];
        let opens = matches!(ahead, [.., b'/'] | [.., b'\\', b't'])
            || ahead.last().is_some_and(u8::is_ascii_whitespace);
        let closes = |byte: &u8| ends(byte) || *byte == b'\\';
        if !(opens && rest.get(version(rest)).is_none_or(closes)) {
            return false;
        }
        let called = calls(&ahead[read..]);
        read = ahead.len();
        called
    })
}

/// `calls` tells whether `ahead`, bytes of a text that end where a name opens, hold `exec` or
/// `env` with a space, a tab or a backslash behind it on the name's line as the source spells
/// it, or on a line before it that a backslash at its end carries on. No line feed stands
/// between the two in the bytes a form holds, so a call on any other line is none of the name's.
fn calls(ahead: &[u8]) -> bool {
    let called = |line: &[u8]| {
        found(line, b'e', |at| {
            let rest = &line[at..];
            let behind = rest
                .strip_prefix(b"exec")
                .or_else(|| rest.strip_prefix(b"env"));
            matches!(behind, Some([b' ' | b'\t' | b'\\', ..]))
        })
    };
    let mut lines = ahead.rsplit(|&byte| byte == b'\n');
    let mut line = lines.next().unwrap_or_default();
    loop {
        if called(line) {
            return true;
        }
        match lines.next() {
            Some(before) if carries(before) => line = before,
            _ => return false,
        }
    }
}

/// `invokes` returns each line of the Rust source `held` on which a string literal opens whose
/// text starts a Python interpreter, in the source's order and once each, without its line
/// feed. The text is the bytes [`spelled`] gives for the literal, and it holds one of two forms:
///
/// - its first line, which ends at the text's first line feed, is a script's and names the
///   interpreter, by the test of a file's first line: `#!`, a word that does not open with `[`,
///   and `python` in any ASCII case. A text that opens with a Rust attribute holds none, as a
///   file that opens with one is no script;
/// - `exec` or `env`, one space or tab or more, and the executable's word, which is the name
///   [`starts`] reads, `python` alone or with a version, and nothing more, alone or as the last
///   part of a path. The word ends at the text's end, at a space, a tab, a line feed and a
///   carriage return, and at `<`, `>`, `|`, `&`, `;`, `(`, `)`, a quote mark and a backtick. A
///   word that opens with `-`, or that holds `=` ahead of its first `/`, is an option or an
///   assignment and no executable. The form reads `exec` and `env` at any byte of the text,
///   also at the end of a longer word, as in `pyenv python3`.
///
/// Code outside a string literal, a comment and a char literal hold no form, and the line of a
/// form that stands on a later line of its literal is the line on which the literal opens. A
/// literal is read for a form only where its text holds the letters as the source spells them,
/// by [`heads`] for the first form and by [`words`] for the second, so the verdict on a literal
/// is that of its own bytes. The function reads one source by its text, so these pass it: a
/// name behind an option of `env` or of `exec`, behind an assignment or behind a quote mark, a
/// file that the text calls by its name with neither `exec` nor `env` ahead of it, and a name
/// that a literal spells in pieces, with another escape than [`spelled`] reads or builds at run
/// time.
///
/// The pieces of the source take `most` bytes at the most, as [`launches`] counts them: a source
/// whose pieces pass that limit, or for whose pieces the memory is refused, has no list of
/// lines, `None`.
pub fn invokes(held: &[u8], most: usize) -> Option<Vec<&[u8]>> {
    // A source whose bytes pass neither test holds no literal that passes one, which spares
    // each build the cutting of nearly every source. The bytes ahead of `clear` stand on an
    // opening line that holds no letters, so a `#!` among them opens none that does.
    let mut clear = 0;
    let opens = |at: usize| {
        let quoted = at >= clear && at > 0 && held[at - 1] == b'"';
        if !(quoted && held[at..].starts_with(b"#!")) {
            return false;
        }
        let line = opening(&held[at..]);
        clear = at + line.len();
        lettered(line)
    };
    if !(words(held) || found(held, b'#', opens)) {
        return Some(Vec::new());
    }
    // The pieces stand in the source's order, so the line of each literal opens at or behind
    // `start`, where the line of the byte at `read` opens.
    let (mut read, mut start) = (0, 0);
    let mut opened: Vec<usize> = Vec::new();
    for (offset, piece) in pieces(held, most)? {
        let Piece::Text(text, escapes) = piece else {
            continue;
        };
        let (headed, worded) = (heads(text), words(text));
        if !(headed || worded) {
            continue;
        }
        let text = spelled(text, escapes);
        let first = text.split(|&byte| byte == b'\n').next().unwrap_or_default();
        if headed && names(first) || worded && runs(&text) {
            let feed = held[read..offset].iter().rposition(|&byte| byte == b'\n');
            start = feed.map_or(start, |feed| read + feed + 1);
            read = offset;
            if opened.last() != Some(&start) {
                opened.push(start);
            }
        }
    }
    let line = |from: usize| {
        let length = held[from..].iter().position(|&byte| byte == b'\n');
        &held[from..from + length.unwrap_or(held.len() - from)]
    };
    Some(opened.into_iter().map(line).collect())
}

/// `copied` returns a copy of `bytes`, and [`Spent::Room`] where the allocator refuses the
/// copy's reservation.
fn copied(bytes: &[u8]) -> Result<Vec<u8>, Spent> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| Spent::Room)?;
    copy.extend_from_slice(bytes);
    Ok(copy)
}

/// `findings` reads the entry at `path`. `held` is the bytes of a regular file and `None` for a
/// link, a submodule and every other entry, which the rule reads by its path alone. It charges
/// the findings to no room and gives the cause where [`bounded`] gives one: a Rust source whose
/// pieces it does not hold has no list of findings, and no empty one.
pub fn findings(path: &[u8], held: Option<&[u8]>) -> Result<Vec<Finding>, Spent> {
    let mut room = u64::MAX;
    bounded(path, held, &mut room)
}

/// [`bounded`] charges [`ALLOCATION`] bytes for the allocator's record of one buffer.
/// [`bounded`] charges twice [`ALLOCATION`] per finding because `Finding::Starts` owns two buffers.
const ALLOCATION: usize = 32;

/// `bounded` returns the findings of the entry at `path` and charges each finding to `room`.
/// When `held` is `None`, only `Finding::Named` and `Finding::Shell` can match.
/// A charge is the size of a `Finding`, twice [`ALLOCATION`], and the bytes the finding copies.
/// The copied bytes are the path and, for `Finding::Starts` and `Finding::Launches`, the
/// matching line.
/// `bounded` returns [`Spent::Room`] at the first finding whose charge exceeds `room`, and at
/// the first finding of a line for whose two copies or whose place among the findings the
/// allocator refuses the reservation: such a finding takes its place and its copies ahead of
/// its charge. It returns
/// [`Spent::Scratch`] for a Rust source whose pieces [`launches`] or [`invokes`] does not hold.
/// On failure, `room` retains only the deductions for earlier findings.
pub fn bounded(path: &[u8], held: Option<&[u8]>, room: &mut u64) -> Result<Vec<Finding>, Spent> {
    let record = u64::try_from(size_of::<Finding>() + 2 * ALLOCATION).ok();
    let mut charged = |bytes: usize| -> Result<(), Spent> {
        let cost = record.and_then(|record| record.checked_add(u64::try_from(bytes).ok()?));
        *room = cost
            .and_then(|cost| room.checked_sub(cost))
            .ok_or(Spent::Room)?;
        Ok(())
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
        return Ok(found);
    };
    let mut lines = held.split(|&byte| byte == b'\n');
    let first = lines.next().unwrap_or_default();
    if names(first) {
        charged(path.len())?;
        found.push(Finding::Interpreter(path.to_vec()));
    }
    // A line of a file read whole can be as long as the file, so the finding's place and its
    // two copies stand behind reservations that can fail, and its charge comes last.
    let mut lined = |found: &mut Vec<Finding>,
                     line: &[u8],
                     class: fn(Vec<u8>, Vec<u8>) -> Finding|
     -> Result<(), Spent> {
        found.try_reserve(1).map_err(|_| Spent::Room)?;
        let (place, text) = (copied(path)?, copied(line)?);
        charged(path.len().checked_add(line.len()).ok_or(Spent::Room)?)?;
        found.push(class(place, text));
        Ok(())
    };
    // The word stands in a Rust source's module names, recorded arguments and comments, which
    // start nothing, so a Rust source is read by its own two readings alone.
    if !source(path) && scanned(path, first) {
        for line in std::iter::once(first).chain(lines) {
            if starts(line) {
                lined(&mut found, line, Finding::Starts)?;
            }
        }
    }
    if source(path) {
        let launched = launches(held, SCRATCH).ok_or(Spent::Scratch)?;
        for line in &launched {
            lined(&mut found, line, Finding::Launches)?;
        }
        // A line that names an interpreter as a program to start is a finding of that class
        // alone, so one line gives one fault. Both readings give their lines in the source's
        // order.
        let classed = |line: &[u8]| {
            let place = |taken: &&[u8]| taken.as_ptr();
            launched.binary_search_by_key(&line.as_ptr(), place).is_ok()
        };
        if !OWN.iter().any(|own| path.starts_with(own)) {
            for line in invokes(held, SCRATCH).ok_or(Spent::Scratch)? {
                if !classed(line) {
                    lined(&mut found, line, Finding::Starts)?;
                }
            }
        }
    }
    if shell(path, first) {
        charged(path.len())?;
        found.push(Finding::Shell(path.to_vec()));
    }
    Ok(found)
}

/// `shown` writes `bytes` as one line of UTF-8: each byte sequence outside it as U+FFFD and each
/// control character as its escape.
pub fn shown(bytes: &[u8]) -> String {
    preview(bytes, usize::MAX)
}

/// The most bytes of a line that a fault shows.
pub const SHOWN: usize = 4096;

/// `preview` writes the start of `bytes` as [`shown`] writes the whole: as many characters as
/// keep the text within `most` bytes, and behind a cut the count of the bytes it leaves out. It
/// holds no copy of `bytes`.
fn preview(bytes: &[u8], most: usize) -> String {
    let mut line = String::new();
    let mut read = 0;
    'cut: for chunk in bytes.utf8_chunks() {
        for character in chunk.valid().chars() {
            let escaped = character.is_control();
            let length = match escaped {
                true => character.escape_default().count(),
                false => character.len_utf8(),
            };
            if line.len() + length > most {
                break 'cut;
            }
            match escaped {
                true => line.extend(character.escape_default()),
                false => line.push(character),
            }
            read += character.len_utf8();
        }
        if !chunk.invalid().is_empty() {
            if line.len() + char::REPLACEMENT_CHARACTER.len_utf8() > most {
                break;
            }
            line.push(char::REPLACEMENT_CHARACTER);
            read += chunk.invalid().len();
        }
    }
    if read < bytes.len() {
        line.push_str(&format!(" [{} more bytes]", bytes.len() - read));
    }
    line
}

/// `faults` returns one line for each fault of the tree whose entries gave `found`, in the order
/// of the paths' bytes. `left` is the port list, [`super::left::LEFT`] for a tree of the
/// repository: a starting line passes where the list holds a row of its path and its bytes that
/// no other line of the file has taken, and each row that no line takes is a fault. A fault shows
/// its line within [`SHOWN`] bytes.
pub fn faults(found: &[Finding], left: &[(&str, &str)]) -> Vec<String> {
    faults_within(found, left, SHOWN)
}

/// `faults_within` is [`faults`] with `most` as the bytes of a line that a fault shows: a longer
/// line is cut while it is written, with the count of the bytes left out behind it.
pub fn faults_within(found: &[Finding], left: &[(&str, &str)], most: usize) -> Vec<String> {
    let shown_line = |line: &[u8]| preview(line, most);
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
                        format!("the line starts a Python interpreter: {}", shown_line(line)),
                    ),
                }
            }
            Finding::Launches(path, line) => (
                path,
                format!(
                    "the line of Rust source names a Python interpreter as a program to start: {}",
                    shown_line(line)
                ),
            ),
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
                    shown_line(line)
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
