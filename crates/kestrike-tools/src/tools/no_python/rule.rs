//! The rule reads one entry of a tree at a time and judges the findings of the whole tree.
//!
//! [`findings`] takes an entry's path and, for a regular file, its bytes. [`faults`] turns the
//! findings of every entry into the tree's faults: one for each path whose name is a Python
//! file's, one for each first line that names a Python interpreter, one for each line of a Rust
//! source that names one as a program to start, and one for each difference
//! between the lines that start one and the port list. A line starts one by [`starts`], and in a
//! workflow by [`Scalars::fed`] as well, in a file [`scanned`] takes that is no Rust source, and by
//! [`invokes`] in a Rust source outside the rule's own two directories. A tree passes where
//! [`faults`] returns an empty list, and has no
//! verdict where it returns a cause. The rule reads the tree alone: no commit before it, no file
//! of the tree that lists paths, no count.

use std::borrow::Cow;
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
    /// A line that [`starts`] or, in a workflow, [`Scalars::fed`] takes, in a regular file that
    /// [`scanned`] takes and that [`source`] does not take or [`shell`] takes by its first line, a
    /// shell text, which both readings
    /// of a Rust source read as well, where a comment line of the shell that holds a form of
    /// theirs is a finding and a line that [`starts`] takes is this one unless [`launches`]
    /// takes it, or a line that [`invokes`] takes and [`launches`] does not, in a Rust source
    /// outside the rule's own two directories: the path and the line without its line feed.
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

/// `shell` returns `true` if `path` ends in `.sh` or `first` is a script's, by [`script`], and a
/// token after its `#!` ends in `sh` or its interpreter is a shell by [`versioned`]. `shell`
/// splits tokens at ASCII whitespace, `/`, `=`, and quote marks. Either
/// shebang token (`wish` or `--flush`) satisfies the suffix test.
pub fn shell(path: &[u8], first: &[u8]) -> bool {
    let cut = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'=' | b'\'' | b'"');
    let named = || first[2..].split(cut).any(|piece| piece.ends_with(b"sh"));
    path.ends_with(b".sh") || (script(first) && (named() || versioned(&first[2..])))
}

/// `versioned` tells whether the interpreter that `line`, a script's first line behind its `#!`,
/// names is a shell with or without a version: whether the last part of its path ends in `sh`
/// once the digits, dots and hyphens at its end are set aside, as `ksh93` and `bash-5.2` do. The
/// interpreter is the first word or, where the last part of that word is `env`, the first one
/// behind it that neither opens with `-` nor holds `=`. So a directory ahead of the name and a
/// word handed to the interpreter count for nothing here, and neither does a name behind an `-S`
/// with no space or behind the argument of another option of `env`.
fn versioned(line: &[u8]) -> bool {
    let cut = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'\'' | b'"');
    let handed = |word: &[u8]| word.starts_with(b"-") || word.contains(&b'=');
    let mut words = line.split(cut).filter(|word| !word.is_empty());
    let mut word = words.next().unwrap_or_default();
    if word.rsplit(|&byte| byte == b'/').next() == Some(b"env") {
        word = words.find(|word| !handed(word)).unwrap_or_default();
    }
    let part = |byte: &&u8| byte.is_ascii_digit() || matches!(byte, b'.' | b'-');
    let version = word.iter().rev().take_while(part).count();
    word[..word.len() - version].ends_with(b"sh")
}

/// `workflow` tells whether the file at `path` is read as a workflow's: a `.yml` or `.yaml` file
/// under `.github/`, an action's among them.
fn workflow(path: &[u8]) -> bool {
    path.starts_with(b".github/") && (path.ends_with(b".yml") || path.ends_with(b".yaml"))
}

/// `scanned` tells whether the rule reads the lines of the file at `path` whose first line is
/// `first` by [`starts`]: a file whose name ends in `.sh`, a script, a `.yml` or `.yaml` file under
/// `.github/`, a file named `Makefile`, `makefile` or `GNUmakefile` or whose name ends in `.mk`,
/// and a file under `scripts/` whose name ends in neither `.json` nor `.jsonl`. A Rust source
/// that [`source`] takes is read by [`launches`] and [`invokes`] alone, whatever this function
/// says of it, but for one whose first line is a shell's by [`shell`]: that file is a shell
/// text, which the rule reads line by line as well, as this function says, beside the two,
/// which read it as a Rust source and so take a comment line of the shell that holds a form
/// of theirs.
pub fn scanned(path: &[u8], first: &[u8]) -> bool {
    let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
    let ends = |ending: &[u8]| name.ends_with(ending);
    let makefile = matches!(name, b"Makefile" | b"makefile" | b"GNUmakefile") || ends(b".mk");
    let entry = path.starts_with(b"scripts/") && !ends(b".json") && !ends(b".jsonl");
    ends(b".sh") || script(first) || workflow(path) || makefile || entry
}

/// `starts` tells whether `line` starts a Python interpreter: the line is no comment, its first
/// byte that is no space or tab being other than `#`, and it holds `python` as a whole word,
/// alone or followed by digits and dots, which one `t` may follow behind a digit. A word ends
/// at the line's end and at each byte other than an ASCII letter, a digit, `_` and `-`. To its
/// left a `.` continues it as well, and a `-` continues it only behind a letter, a digit or `_`, so
/// `setup-python` holds no such word and `${PYTHON:-python3}`, `env python3`,
/// `python3.12 -m venv` and `python3.13t` each hold one. A `-` behind `${` and a name alone opens
/// the default of a shell's variable and continues no word, so `${PYTHON-python3}` holds one too,
/// and so does `${my-python}` in a makefile, where it is a variable's whole name.
pub fn starts(line: &[u8]) -> bool {
    let name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let variable = |ahead: &[u8]| {
        let length = ahead.iter().rev().take_while(|byte| name(byte)).count();
        ahead[..ahead.len() - length].ends_with(b"${")
    };
    if line.iter().find(|byte| !blank(byte)) == Some(&b'#') {
        return false;
    }
    (0..line.len()).any(|at| {
        let Some(rest) = line[at..].strip_prefix(b"python") else {
            return false;
        };
        let end = version(rest);
        let joined = match &line[..at] {
            [ahead @ .., b'-'] => ahead.last().is_some_and(name) && !variable(ahead),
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

/// What stands open at the end of a workflow's line, for the walk of [`Scalars::fed`] over the
/// file's lines.
#[derive(Default)]
struct Scalars {
    /// The quote mark of the quoted scalar that no mark has closed.
    quote: Option<u8>,
    /// The count of the `[` and `{` that no bracket has closed.
    depth: usize,
    /// The column of the last key, or of the `-` behind it that opens an item of a list.
    column: usize,
    /// Whether a block scalar or a plain one stands open. Each line of it is indented deeper than
    /// `column`, and the first line that is not closes it.
    text: bool,
}

impl Scalars {
    /// `fed` tells whether `line`, the next line of a workflow, starts an interpreter behind an
    /// escape `\n` of a double-quoted scalar, which YAML reads as a line feed: whether [`starts`]
    /// takes the bytes between one such escape and the next, or the line's end. It is handed each
    /// line of the file in order, since a scalar can run over several.
    ///
    /// A scalar opens where a node can stand: at a line's first byte that is no space, behind a
    /// key's `:`, a list's `-`, a tag or an anchor, and inside brackets. A quote mark anywhere else
    /// is a byte of a plain or a block scalar, in which the two bytes `\n` are text, as they are in
    /// a single-quoted scalar. In a double-quoted one a backslash takes the byte behind it, so
    /// `\\n` is a backslash and a letter. No other escape is read: a name behind `\t` or `\x0a`
    /// passes.
    fn fed(&mut self, line: &[u8]) -> bool {
        let indent = line.iter().take_while(|&&byte| byte == b' ').count();
        if line.trim_ascii().is_empty() || self.text && indent > self.column {
            return false;
        }
        self.text = false;
        let gap = |at: usize| line.get(at).is_none_or(u8::is_ascii_whitespace);
        // The column of the last node that opened on this line, a key where a `:` follows it, and
        // the offset behind the last escape.
        let (mut node, mut from) = (indent, None);
        let (mut at, mut found) = (indent, false);
        while let Some(&byte) = line.get(at) {
            at += match (self.quote, byte) {
                (Some(b'"'), b'\\') => {
                    if line.get(at + 1) == Some(&b'n') {
                        found |= from.is_some_and(|from| starts(&line[from..at]));
                        from = Some(at + 2);
                    }
                    2
                }
                (Some(b'\''), b'\'') if line.get(at + 1) == Some(&b'\'') => 2,
                (Some(quote), _) => {
                    if byte == quote {
                        self.quote = None;
                    }
                    1
                }
                (None, b'#') => break,
                (None, b'"' | b'\'') => {
                    (self.quote, node) = (Some(byte), at);
                    1
                }
                (None, b'[' | b'{') => {
                    self.depth += 1;
                    1
                }
                (None, b',' | b']' | b'}') if self.depth > 0 => {
                    self.depth -= usize::from(byte != b',');
                    1
                }
                (None, b':') => {
                    self.column = node;
                    1
                }
                (None, b'-' | b'?') if gap(at + 1) => {
                    self.column = at;
                    1
                }
                (None, b'&' | b'!') => (at..).take_while(|&at| !gap(at)).count(),
                (None, _) if gap(at) => 1,
                // A plain scalar, or the mark that opens a block one.
                (None, _) => {
                    let flow = self.depth > 0;
                    let ends = |&at: &usize| match line[at] {
                        b':' => gap(at + 1),
                        b'#' => gap(at - 1),
                        b',' | b'[' | b']' | b'{' | b'}' => flow,
                        _ => false,
                    };
                    node = at;
                    let end = (at + 1..line.len()).find(ends).unwrap_or(line.len());
                    self.text = !flow && line.get(end) != Some(&b':');
                    end - at
                }
            };
        }
        found || from.is_some_and(|from| starts(&line[from..]))
    }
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

/// `word` returns `true` for an ASCII letter, an ASCII digit, `_` and every byte at or above
/// `0x80`, also one that valid UTF-8 never holds. It judges one byte alone: the bytes of white
/// space outside ASCII pass it as well, and [`blank`] tells where that white space ends a word.
fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// `word_end` returns the length of the word that opens the `length` bytes whose byte at an
/// offset `byte` gives: the offset of the first byte that is no byte of a word by [`word`] or
/// that opens white space outside ASCII by [`blank`], and `length` where none ends the word.
/// `byte` is asked for the offsets in their order, for each once at the most, and for none
/// behind the byte or the white space that ends the word.
pub fn word_end(length: usize, mut byte: impl FnMut(usize) -> u8) -> usize {
    let mut last = [0; 3];
    for at in 0..length {
        last = [last[1], last[2], byte(at)];
        if !word(last[2]) {
            return at;
        }
        // White space outside ASCII shows at its last byte, and the word ends ahead of its first.
        let space = blank(&last).max(blank(&last[1..]));
        if space > 0 {
            return at + 1 - space;
        }
    }
    length
}

/// `quoted` returns how many bytes the body of a raw literal holds, the bytes between its
/// quotes: the offset of the first quote that `marks` marks `#` follow directly, in the
/// `length` bytes behind the literal's opening quote, and `length` where no quote closes the
/// literal. `byte` gives the byte at an offset of those bytes. It is asked once for each
/// offset up to the end and, behind a quote, for the marks that follow it and for the first
/// byte that is none, where the count of the marks stops: twice for one byte at the most.
pub fn quoted(length: usize, marks: usize, mut byte: impl FnMut(usize) -> u8) -> usize {
    let closes = |quote: &usize| {
        let behind = (quote + 1..length).take(marks);
        byte(*quote) == b'"' && behind.take_while(|&at| byte(at) == b'#').count() == marks
    };
    (0..length).find(closes).unwrap_or(length)
}

/// The two lists that [`pieces`] gives: the pieces of a source, each with the offset of its
/// first byte, and the counts of the pieces up to its char literals.
type Cut<'a> = (Vec<(usize, Piece<'a>)>, Vec<usize>);

/// `pieces` cuts Rust source into its pieces, each with the offset of its first byte. A line
/// comment, a block comment with the comments nested in it and a char literal hold no piece. A
/// string literal is one piece, its prefix `b` or `c` and, where it is raw, its `r` and `#` marks
/// aside. A comment or a string literal that never closes runs to the end of the source, and a
/// quote that opens no char literal stays a mark. A byte order mark ahead of the first piece is
/// no piece, and neither is white space, Rust's white space outside ASCII and a vertical tab
/// among it. A raw identifier is the word behind its `r#`. Beside the pieces `pieces` gives,
/// for each char literal, the count of the pieces ahead of it, each count once and in the
/// source's order: 0 for a literal ahead of the first piece, and one count for literals with no
/// piece between them, as a comment and white space are no piece. The pieces take `most` bytes
/// at the most, and so do those counts, of which there is at the most one more than there are
/// pieces: the room for each list is charged and reserved ahead of what it takes, and a spent
/// limit or a refused reserve gives `None`.
fn pieces(held: &[u8], most: usize) -> Option<Cut<'_>> {
    let mut found: Vec<(usize, Piece<'_>)> = Vec::new();
    let (mut literals, mut left) = (Vec::new(), most);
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
            let literal = character(rest);
            if literal.is_some() && literals.last() != Some(&found.len()) {
                kept(&mut literals, found.len(), &mut left)?;
            }
            at += literal.unwrap_or_else(|| {
                // A lifetime or a label: its name is a word, and no prefix of a literal behind it.
                found.push((at, Piece::Mark(byte)));
                let name = word_end(rest.len() - 1, |at| rest[at + 1]);
                if name > 0 {
                    found.push((at + 1, Piece::Word(&rest[1..=name])));
                }
                1 + name
            });
        } else if byte >= 0x80 && blank(rest) > 0 {
            at += blank(rest);
        } else if word(byte) {
            let length = word_end(rest.len(), |at| rest[at]);
            let (name, behind) = rest.split_at(length);
            let marks = behind.iter().take_while(|&&byte| byte == b'#').count();
            if matches!(name, b"b" | b"c") && behind.first() == Some(&b'"') {
                let end = closing(behind);
                found.push((at, Piece::Text(&behind[1..end], true)));
                at += length + end + 1;
            } else if matches!(name, b"r" | b"br" | b"cr") && behind.get(marks) == Some(&b'"') {
                // A raw literal ends at the first quote that as many `#` marks follow as open it.
                let body = &behind[marks + 1..];
                let end = quoted(body.len(), marks, |at| body[at]);
                found.push((at, Piece::Text(&body[..end], false)));
                at += length + 2 * marks + end + 2;
            } else if name == b"r"
                && marks == 1
                && word_end(behind.len() - 1, |at| behind[at + 1]) > 0
            {
                let length = word_end(behind.len() - 1, |at| behind[at + 1]);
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
    Some((found, literals))
}

/// `kept` puts `item` behind the items of `list`, one of the lists that a reading makes of
/// a source's pieces or one made of a port list's rows. Where the list is full it asks for as
/// many slots more as the list holds,
/// 32 at the least, charges their bytes to `room` and reserves them ahead of the item, as
/// [`pieces`] does for the pieces: a spent room or a refused reserve gives `None`.
pub fn kept<T>(list: &mut Vec<T>, item: T, room: &mut usize) -> Option<()> {
    if list.len() == list.capacity() {
        let more = list.len().max(32);
        *room = room.checked_sub(more.checked_mul(size_of::<T>())?)?;
        list.try_reserve_exact(more).ok()?;
    }
    list.push(item);
    Some(())
}

/// What [`launches`] holds for an open repetition of a `use`: the `set` and the `shared` that
/// its `)` restores, where the repetition may stand no time, and the name behind an `as` that
/// opens it.
type Entered<'a> = (Option<(usize, Option<usize>)>, Option<&'a [u8]>);

/// `cleared` leaves no word among the words that may end the path of a `use`, which
/// [`launches`] holds in `ends` from `set` on. Where an open repetition that may stand no time
/// keeps the words it was entered with, `shared` holds where those end: they stay, and `set`
/// moves behind them.
fn cleared(ends: &mut Vec<&[u8]>, set: &mut usize, shared: &mut Option<usize>) {
    if let Some(entered) = shared.take() {
        *set = entered;
    }
    ends.truncate(*set);
}

/// `matched` matches the brackets of `count` pieces of Rust source once, for every start,
/// every `$(` of a `use` and every declaration that asks where a group ends. `mark` gives
/// the byte of the piece at
/// an index where that piece is
/// a mark, and 0 for a word and for a literal. The list holds two indexes for each piece, each
/// the index behind the group that the piece opens, and 0 where the piece opens none or its
/// group never closes:
///
/// - the first for a `<`, by the count of `<` and `>` alone: its group ends at the `>` that
///   brings that count to nothing, the `>` of an arrow among them;
/// - the second for a `<` and for an opening round, square or curly bracket. A bracket's group
///   ends at the closing bracket, of any of the three kinds, that brings the count of the
///   brackets to nothing. The group of a `<` ends at the `>` that brings the count of `<` and
///   `>` outside brackets to nothing, the `>` of an arrow aside, and never closes where a
///   bracket closes ahead of that `>` which no bracket of the group opens.
///
/// The pieces are read from the last to the first. A walk that meets a piece which opens a
/// group of its own reading takes that piece's entry in the group's place, a group that never
/// closes as one that does, so no group is walked for a second start. `mark` is called five
/// times for one piece at the most: once for the piece itself, once in each of the three
/// kinds of walk, since one walk of a kind at the most passes a piece outside every inner
/// group, and once where a `>` stands behind it, for the `-` of an arrow. The list is charged
/// to `room` through [`kept`]: a spent room or a refused reserve gives `None`.
pub fn matched(
    count: usize,
    mut mark: impl FnMut(usize) -> u8,
    room: &mut usize,
) -> Option<Vec<[usize; 2]>> {
    let mut ends = Vec::new();
    for _ in 0..count {
        kept(&mut ends, [0; 2], room)?;
    }
    for index in (0..count).rev() {
        let opens = mark(index);
        let angle = opens == b'<';
        for whole in [false, true] {
            if !(angle || (whole && matches!(opens, b'(' | b'[' | b'{'))) {
                continue;
            }
            let reading = usize::from(whole);
            let mut at = index + 1;
            while at < count {
                let byte = mark(at);
                let bracket = whole && matches!(byte, b'(' | b'[' | b'{');
                if bracket || (angle && byte == b'<') {
                    // An inner group: the walk goes on behind it, or ends with it.
                    at = match ends[at][reading] {
                        0 => break,
                        behind => behind,
                    };
                    continue;
                }
                let closing = whole && matches!(byte, b')' | b']' | b'}');
                let ended = if angle {
                    byte == b'>' && !(whole && mark(at - 1) == b'-')
                } else {
                    closing
                };
                if ended {
                    ends[index][reading] = at + 1;
                }
                if ended || closing {
                    break;
                }
                at += 1;
            }
        }
    }
    Some(ends)
}

/// `valued` records, for each of `count` pieces of Rust source, where the search for a
/// constant's value ends that begins at the piece: the index of the first `=`, `;` or `{`
/// outside square brackets, and `count` where it meets none. `kind` gives the byte of the
/// piece at an index where that piece is a mark, `a` for a word and 0 for a literal. A `[`
/// opens a group that ends at the `]` which brings the count of `[` and `]` behind it to
/// nothing: the search goes on behind that group, finds nothing where the group never
/// closes, and passes a `]` that closes none. A `{` directly behind a word and a `!` opens
/// the group of a macro's call and ends no search: it is passed as a `[` is, to the `}`
/// that brings the count of `{` and `}` behind it to nothing. A `(` directly behind a word
/// and a `!` opens such a group as well and is passed to the `)` that brings the count of
/// `(` and `)` behind it to nothing, unless the search inside the group ends there at a
/// value that names the interpreter, a `=`, a literal for which `named` holds and a `;`:
/// that reading stands, so that no constant passes which it refused, and the entry of
/// that `;` is the end of the search behind the innermost such group, where a reader finds
/// the value that a compiler takes. The entry of that literal is the `(` of that group: a
/// declaration whose name stands ahead of it holds the call in its type, and one behind it
/// stands inside the call. Where no `)` closes
/// the group, and behind every other `(`, the search goes on with the next piece, since a
/// `(` is no mark of the search.
///
/// The pieces are read once, from the last to the first, and a piece that opens a group
/// takes the entry of the piece behind its group, so no group is walked for a second
/// constant. A `=` read while a `)` waits for the `(` of its group is kept where the piece
/// behind it is a literal for which `named` holds and a `;` follows that, both ahead of
/// the nearest such `)`, and the `(` of
/// a call finds the end of the search inside its group among the `=` kept. So `named` is
/// called once at the most for a piece, whatever groups stand around a value or between
/// it and the `(` of a call, and `named` and `kind` are asked about no piece behind such a
/// `)` or behind the last piece. `kind` is called once for each piece and, for a `{` and for
/// a `(` that a `)` closes, for up to two pieces ahead of it as well, and for the second
/// piece behind a `=` whose literal `named` holds for: three times the count of the
/// pieces at the most.
/// The list, the `=` kept
/// and the `]`, `}` and `)` marks that wait for the piece that opens their group are
/// charged to `room` through [`kept`]: a spent room or a refused reserve gives `None`.
pub fn valued(
    count: usize,
    mut kind: impl FnMut(usize) -> u8,
    mut named: impl FnMut(usize) -> bool,
    room: &mut usize,
) -> Option<Vec<usize>> {
    let mut stops = Vec::new();
    for _ in 0..count {
        kept(&mut stops, count, room)?;
    }
    let (mut squares, mut braces, mut rounds) = (Vec::new(), Vec::new(), Vec::new());
    // The `=` that stand ahead of a literal which names the interpreter and of a `;`, among
    // those read while a `)` waited for its `(`. The indexes descend, as the pieces are read.
    let mut values = Vec::new();
    // `next` holds the entry of the piece behind `index`, which every piece but a mark of
    // the search takes. The loop counts down by hand and reads the list only where a group
    // ends: the build script compiles this file with no optimization, and every build runs
    // the loop over each piece of a source it reads that declares a constant.
    let (mut index, mut next) = (count, count);
    while index > 0 {
        index -= 1;
        let behind = |stops: &[usize], close: usize| match close + 1 < count {
            true => stops[close + 1],
            false => count,
        };
        let piece = kind(index);
        // Whether the bracket at `index` stands directly behind a word and a `!`, as the one
        // that opens the group of a macro's call does.
        let mut called = || index >= 2 && kind(index - 1) == b'!' && kind(index - 2) == b'a';
        next = match piece {
            // The literal and the `;` asked about stand ahead of the nearest `)` that waits,
            // and so among the pieces: a `=` with fewer than two pieces ahead of that `)`
            // asks nothing.
            b'=' => {
                let inside = rounds.last().is_some_and(|close| index + 2 < *close);
                if inside && named(index + 1) && kind(index + 2) == b';' {
                    kept(&mut values, index, room)?;
                }
                index
            }
            b';' => index,
            b']' => {
                kept(&mut squares, index, room)?;
                next
            }
            b'[' => match squares.pop() {
                Some(close) => behind(&stops, close),
                None => count,
            },
            b'}' => {
                kept(&mut braces, index, room)?;
                next
            }
            b'{' => {
                let close = braces.pop();
                match (called(), close) {
                    (false, _) => index,
                    (true, Some(close)) => behind(&stops, close),
                    (true, None) => count,
                }
            }
            b')' => {
                kept(&mut rounds, index, room)?;
                next
            }
            // The group of a macro's call is passed, unless the search inside it ends there
            // at a value that names the interpreter: at a `=` kept, which was read while
            // the group's `)` waited.
            b'(' => match rounds.pop() {
                Some(close) if called() => {
                    let inside =
                        next < close && values.binary_search_by(|value| next.cmp(value)).is_ok();
                    match inside {
                        // For a reader that takes the value behind the group as well, the
                        // entry of that `;` is where the search behind the group ends, and
                        // the entry of the literal is the group's `(`. A group around this
                        // one finds the entries set and leaves them.
                        true => {
                            if stops[next + 2] == next + 2 {
                                (stops[next + 1], stops[next + 2]) = (index, behind(&stops, close));
                            }
                            next
                        }
                        false => behind(&stops, close),
                    }
                }
                _ => next,
            },
            _ => next,
        };
        stops[index] = next;
    }
    Some(stops)
}

/// `spread` puts behind `names`, which hold names under which a start names the interpreter,
/// each name that a rename of `renamed` brings one of them under, a name that it puts there
/// among them. A rename holds the name that a `use` brings and the name it brings it under. A
/// rename that brings a name spelled with a byte above 127 brings any name, since the compiler
/// may compose that spelling to another, so `spread` takes it wherever `names` holds a name.
///
/// Each rename is taken once. `spread` sorts `renamed` by the name brought, a name spelled
/// above 127 ahead of every other, and searches the sorted renames for each entry of `names`
/// in turn, the entries it adds among them. A rename that it takes loses the name it brought
/// the other under, an empty name in its place, which no word is: a name that is reached
/// again finds its renames taken. `names` gains one entry for each rename taken, so a name
/// can stand in it more than once. The entries are charged to `room` through [`kept`], and a
/// spent room or a refused reserve gives `None`. The lists serve one call: a second call on
/// renames that a first has taken from, one that gave `None` among them, takes the empty
/// names for names and can miss a rename behind a taken one.
///
/// The count returned is how many times `spread` read a rename behind the sort, to test it
/// or to take it: one read of each rename that brings a name spelled above 127 and one of
/// the first rename behind those, where one stands there, and, for each entry of `names`,
/// the reads of one binary search, one read of each rename it takes and one of the rename
/// behind them, where one stands there. With no name in `names`, `spread` returns 0 and
/// leaves `renamed` in the order given.
pub fn spread<'a>(
    names: &mut Vec<&'a [u8]>,
    renamed: &mut [(&'a [u8], &'a [u8])],
    room: &mut usize,
) -> Option<usize> {
    if names.is_empty() {
        return Some(0);
    }
    renamed.sort_unstable_by_key(|(from, _)| (from.is_ascii(), *from));
    let (mut read, mut wide) = (0, 0);
    while let Some((from, to)) = renamed.get_mut(wide) {
        read += 1;
        if from.is_ascii() {
            break;
        }
        kept(names, *to, room)?;
        *to = b"";
        wide += 1;
    }
    let mut next = 0;
    while let Some(&name) = names.get(next) {
        next += 1;
        let before = renamed[wide..].partition_point(|(from, _)| {
            read += 1;
            *from < name
        });
        let mut at = wide + before;
        while let Some((from, to)) = renamed.get_mut(at) {
            read += 1;
            if *from != name || to.is_empty() {
                break;
            }
            kept(names, *to, room)?;
            *to = b"";
            at += 1;
        }
    }
    Some(read)
}

/// `spelled` returns the bytes a string literal holds: `text` itself where the literal is raw,
/// and otherwise a copy of `text` with `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"` read as the
/// bytes they spell and a backslash at a line's end read as nothing, with the white space behind
/// it. Every other escape stands as the source spells it. The copy is no longer than `text`,
/// and `None` stands for one whose memory is refused.
fn spelled(text: &[u8], escapes: bool) -> Option<Cow<'_, [u8]>> {
    if !escapes {
        return Some(Cow::Borrowed(text));
    }
    let mut held = Vec::new();
    held.try_reserve_exact(text.len()).ok()?;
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
    Some(Cow::Owned(held))
}

/// `executes` tells whether the word behind an `exec` of `line`, a line of a script's text, is an
/// absolute path to a Python interpreter. A word ends at white space and at a shell operator:
/// `;`, `&`, `|`, `<`, `>`, `(` and `)`. The word behind an `exec` counts with the quote marks at
/// its ends aside and, where it opens with a quote mark, as the bytes up to the mark that closes
/// it as well, white space among them. In double quotes a backslash takes the byte behind it,
/// so an escaped mark closes no word; in single quotes it takes nothing. The reader looks at
/// the word behind each `exec` and takes it for no more than that, so an `exec` behind an
/// `exec` is read as one: the label of a case arm, as in `exec) exec /usr/bin/python3`, hides
/// no start.
fn executes(line: &[u8]) -> bool {
    let ends = |byte: &u8| byte.is_ascii_whitespace() || b";&|<>()".contains(byte);
    let quote = |byte: &u8| matches!(byte, b'"' | b'\'');
    let named = |path: &[u8]| path.starts_with(b"/") && program(path);
    // The offset in `rest`, a word that opens with a quote mark, of the mark that closes it,
    // or the length of `rest` where none closes it.
    let closes = |rest: &[u8]| match rest[0] {
        b'"' => closing(rest),
        mark => rest[1..]
            .iter()
            .position(|byte| *byte == mark)
            .map_or(rest.len(), |at| at + 1),
    };
    let (mut rest, mut behind) = (line, false);
    while let Some(from) = rest.iter().position(|byte| !ends(byte)) {
        rest = &rest[from..];
        let length = rest.iter().position(ends).unwrap_or(rest.len());
        let given = &rest[..length];
        if behind {
            let from = given.iter().take_while(|byte| quote(byte)).count();
            let to = given.len() - given.iter().rev().take_while(|byte| quote(byte)).count();
            let whole = quote(&rest[0]) && named(&rest[1..closes(rest)]);
            if whole || named(given.get(from..to).unwrap_or_default()) {
                return true;
            }
        }
        behind = given == b"exec";
        rest = &rest[length..];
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
/// behind it stands behind the byte ahead of that backslash, as [`spelled`] joins it in a literal
/// with escapes, and so does one behind the same bytes of a raw literal and one behind a backslash
/// and a lone carriage return, which [`spelled`] leaves apart.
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
///   such a literal, named alone or by a path. A literal is the argument also where a method
///   call stands directly behind it, a `.` being the piece behind the literal, as in
///   `Command::new("python3".to_owned())`: the call is a start whatever the method is and
///   whatever stands behind it, and a constant with a method call behind it is none. A start
///   by a constant is refused where any
///   constant or static of this source under that name holds the interpreter's name, whatever
///   path names it: module paths do not tell two constants apart. A constant's value is read
///   behind a type that a macro's call spells, a word, `!` and the group, whichever of the
///   three kinds of bracket opens it, and a value inside such a group in round brackets
///   that names the interpreter counts as the constant's, beside the value behind the
///   group. A brace of
///   another kind that
///   stands in the type outside square brackets and outside such a group, as that of a
///   const argument in `Name<{ N }>`, ends the
///   search for the value, and a start by such a constant passes. Where the search ends at
///   the `=` of a binding in the type's angle brackets, as in
///   `<dyn Iterator<Item = &'static str> as Iterator>::Item`, the value is searched a
///   second time with each group in angle brackets passed, from a `<` to the `>` that
///   closes it by the reading with the brackets and the arrow, and the value behind the
///   type is the constant's. The `=` of a binding is one directly behind a word that
///   stands directly behind a `<` or a `,`, with no literal and `;` behind it. A binding
///   whose name bears a generic list of its own, as `Gat<'a> = X`, is not taken for one,
///   and a start by such a constant passes. A name that a `use` renames
///   with `as` counts as the name it was brought from, also where the path of the `use` holds
///   a repetition of a macro's text, `$(..)` with a separator of one piece that is no
///   bracket, of `::` or none, and its mark: a rename inside it or behind it counts where the
///   source spells the name it brings, and a macro's parameter ahead of `as` brings none
///   behind the start of the first repetition of its `use`. Ahead of that start it brings
///   its word, as in a `use` with no repetition. The `as` that renames is the keyword: a
///   name `r#as` between two words of the path is a word as any other, which the keyword
///   behind it renames, as in `use r#as as TOOL;`.
///   Behind a repetition's mark, and as the first piece of a repetition, `as` renames each
///   word that may end the path there as the source spells it. The first piece of a
///   repetition reads the words that may end the path ahead of the repetition; a word, `::`,
///   a comma, a `*`, a brace and a parameter leave none of them, and a repetition that may
///   stand no time, with the mark `?` or `*`, keeps them beside what its pieces leave,
///   through repetitions that stand one behind the other or one inside another. A repetition
///   that may stand more than once with no separator puts its first piece directly behind
///   its last, so an `as` that opens one renames the words that its pieces leave as well.
///   Where a repetition that may stand no time stands ahead of that `as` inside the
///   repetition, as `$(::$m)?` in `$($(::$m)? $(as TOOL, $x)?, P)+`, the reader does not
///   take the `as` for one that opens the turn, and a start by its name passes. So it is
///   with the second of two such repetitions that each open with an `as`, as the `as` of
///   `B` in `$($(as A, $x)? $(as B, $y)?, P)+`: a start by `B` passes, and one by `A`
///   draws its line.
///   The reader expands no macro: it reads which spelled words may stand last.
///   The walk of a `use` ends at a `$(` of any other form, a separator of two other pieces
///   as `=>` among them, and a rename behind it passes unless a word `use` that is no
///   keyword stands between the two. A repetition's separator is passed
///   unread, so a name that stands as one, as `G` in `$(as TOOL, P::)G+`, is brought under
///   no name, and a start by the new name passes. The keyword `use` opens an import, and so
///   does a parameter `$use`, which a call can fill with the keyword, under its plain
///   spelling or as `$r#use`, unless `as` or one
///   `:` stands directly behind it. A name `r#use` opens none, so a cast by such a name is
///   no rename, and neither does the `use` of a precise capture bound, the word directly
///   ahead of the `<` of its list, as in `impl Sized + use<>`: no path of an import opens
///   with `<`, and the word is read where it stands as a name `r#use` is. Inside an import,
///   behind its opening and ahead of the `;` that ends it, one
///   outside every bracket opened since and no separator of a repetition, a name `r#use`
///   and a parameter `$use` are read in one of two ways. Where the walk of the import
///   ended ahead of the word, as at a `$(` of another form, the walk is taken up at the
///   word as at the keyword and reads the repetitions behind it, so a rename there counts.
///   Where the walk read the word, the pieces behind it are read a second time as a `use`
///   with no repetition is read, up to the first piece that such a `use` does not hold,
///   and there a parameter ahead of `as` brings its word and a name `r#as` is a word. Names
///   are compared by their bytes, and
///   a name spelled with a byte above 127, which the compiler may compose to another spelling,
///   counts as any name. The path may open with `::`, with a type in angle brackets, as
///   `<Runner as Tool>::PROGRAM`, or in a macro's text with `$crate`, and hold a generic list
///   behind any word: its last word names the constant. `<Command>::new` is the same start,
///   and so is one with a generic list behind `new`: the list runs to the `>` that closes it,
///   and a `>` of an arrow or inside parentheses, brackets or braces closes nothing. A
///   macro's repetition whose separator is `>`, `<` or `=>`, as in a list of `$t` whose
///   repetition is separated by `>`, is not read as one, in the list behind `new` or in a
///   generic list of the argument's path: the reader does not find where such a list ends,
///   and the list can hide a start. A repetition in the start itself is not read either,
///   around the list behind `new` or in its argument's path, and can hide one
///   as well, as in `Command::new($($module::PROGRAM)::+)`. A receiver in angle brackets
///   that holds a repetition ahead of `Command`, as `<$($module::)+Command>`, counts as a
///   path to it. A receiver that a repetition spells in no angle brackets, as in
///   `$($module::Command)::+::new("python3")`, still hides its start. Not each such form hides its
///   start: `Command::new::<($($t)>+)>("python3")` and
///   `$($module::)*Command::new("python3")` draw their lines;
/// - the value of a constant or static: a string literal that spells an absolute path whose last
///   part is the name;
/// - the opening of a string literal that spells a script's text, its first line opening with
///   `#!` and a word that does not open with `[`, in which the word behind an `exec` on a later
///   line is such an absolute path.
///
/// A comment and a char literal hold no form. A literal of the first two forms counts by the
/// bytes the source spells between its quotes, and a script's text by the bytes [`spelled`]
/// gives for it. The function reads one source by its text, so these pass it: a name whose
/// letters `python` the source spells in pieces alone, with an escape or builds at run time, a
/// name in a literal of the first two forms with an escape or a backslash at a line's end
/// inside it or directly ahead of it, as in `Command::new("python\x33")`, a constant's absolute path
/// whose first `/` the source spells with an escape, as `"\x2fusr/bin/python3"`, of which the
/// second form takes no line, a name in a script's
/// text with another escape than [`spelled`] reads inside it or directly ahead of or behind it, a
/// name that a `let`, a parameter or
/// a field holds, as in `let python = "python3"; Command::new(python)`, a constant of another
/// source that no constant of this source shares its name with, a
/// program that a function looks up on the `PATH`, the name as the argument of a call that the
/// reader takes for no `Command::new`, in `Command::new("sh").arg("-c").arg("python3")` and
/// `host_program("python3")`, a line of a
/// script's text that the shell itself joins with the next, a literal in parentheses, a
/// `Command::new` in parentheses that close ahead of its call, as in
/// `(Command::new)("python3")`, and the code of a doctest, which stands in a comment. A start by a
/// name is refused by the first form all the same where a constant or static of this source under
/// that name holds the interpreter's, whatever the name means at the start: a `let`, a parameter or
/// a constant whose own value passes. A field behind a dot is no such name. As cases
/// pin, three starts by the `new` of
/// another type pass, `Pair::<Command, u8>::new("python3")`,
/// `<Factory<Command>>::new("python3")` and `(<&Command>::new)("python3")`, and two draw their
/// lines: `Factory::<Command>::new("python3")` and, with a type in angle brackets that ends in
/// the word `Command` and is no path to it, `<&Command>::new("python3")`. Behind
/// either receiver a generic list of `new` is read by the count of `<` and `>` alone, so
/// `<&Command>::new::<fn() -> u8>("python3")` passes and `<&Command>::new::<u8>("python3")`
/// draws its line. One list is read otherwise behind the second receiver, where its
/// brackets open with `&`, `*const`, `*mut`, `dyn`, `impl` or `fn`: where both
/// readings end it at one `>` and it holds a `<` that the two close apart, the count alone
/// reached that end by a miscount, and the call draws no line, as in
/// `<fn() -> Command>::new::<{ 1 < 2 }, fn() -> u8>("python3")`, whose comparison the count
/// alone closes at the arrow. A trait object is such a type also
/// where its trait's path opens with `::`, as in `<dyn ::api::Command>`: the word `dyn` is
/// read as the keyword it is from the 2018 edition on, so in a source of the 2015 edition,
/// where a module may bear that name, a start behind `<dyn::api::Command>` passes where
/// the `new` of a trait object does: ahead of a list that the two readings end apart, as
/// one with an arrow, and ahead of one that the count alone ends by a miscount. An `exec`
/// in a comment of a script's
/// text is
/// refused as one in its code is. A path
/// to another module's constant of the same name, `Command::new(vcs::PROGRAM)` beside another
/// module's `PROGRAM = "python3"`, is refused as well though it starts nothing: its writer
/// renames one of the two constants and its uses or, where a trait fixes the name, moves the
/// constant that holds the interpreter's name, or the other one with each start that names
/// it, into another source. So is a call behind the `>` at which the count of `<` and `>` alone
/// ends a generic list behind `new`, as `Command::new::<{ a > ("python3") }>(x)` holds one
/// inside the list's braces. A start inside a macro's call is read as the pieces the source
/// holds, and the reader expands no macro. A call of a macro that rewrites its input, or a
/// macro's text whose parameter gives a bracket, can make a start out of pieces that are
/// each harmless, and the reader draws no line for it.
/// An `exec` of the bare name in a script's text, which
/// the `PATH` resolves, and an `exec` in a text with no `#!` line are no form of this function,
/// and the second form of [`invokes`] takes both where [`executed`] accepts the spelled bytes behind
/// the `exec` on a line that [`invokes`] reads: the first line of each literal that [`heads`] or
/// [`words`] takes, and each later line in whose spelling by the source [`words`] finds the name.
///
/// The pieces of the source and the lists the reader makes of them, its constants, where the
/// search for a constant's value ends from each piece, which [`valued`] records for a source
/// that declares one, with the `]`, `}` and `)` marks that wait for the piece that opens their
/// group, and records a second time, with each group in angle brackets passed, for a source
/// with a declaration whose first search ends at the `=` of a binding, its renamed
/// names, the names that hold the interpreter's, the words that may end the path of a `use`
/// with a repetition and the stack of its open repetitions, the matching of its brackets,
/// which [`matched`] makes for a source with a start, with a `$(` in a `use` that asks
/// where a group ends or with such a declaration, the piece that
/// opens each group, for a source with such a declaration or with a start that asks which
/// `<` the `>` behind its
/// receiver closes, the count up to each piece of the `<` that the two readings close
/// apart, for a source with a start behind a receiver that opens with `&`, `*const`,
/// `*mut`, `dyn`, `impl` or `fn` and is no path, ahead of a list
/// that both readings end at one `>`, the places of its
/// findings and its lines,
/// take `most` bytes at the most together, [`SCRATCH`] for a tree, once the source is cut:
/// while [`pieces`] cuts it, each of the two lists that it gives is held to `most` alone, so the
/// two can stand reserved above it together until then. The bytes counted are the room that
/// the reader asks for them ahead of each growth, so a source whose pieces and lists would fit
/// in less can pass the limit: a source whose requests pass it together has no list of
/// lines, `None`, and so has one for which the memory is refused, the memory for the copy of a
/// script's text among it. Successive repetitions of one `use` that may stand no time and
/// open with `as`, as `$( as A )?$( as B )?`, record a number of renames that grows with
/// the square of their count, since each renames the words that those ahead of it leave:
/// behind one spelled word, `n` groups of the form `$(as NAME)?` record `n * (n + 1) / 2`. A
/// source that passes the room that way, with 2,048 such groups under `SCRATCH` on a 64-bit
/// host, has no verdict.
pub fn launches(held: &[u8], most: usize) -> Option<Vec<&[u8]>> {
    // The first form and its constant spell the bare name behind a literal's quote in a source
    // that names `Command`, and every other form spells the name behind a `/`. `spells` reads
    // both with nothing between the two or with a backslash that a line feed or a carriage return
    // follows. A source that spells neither, its comments among its bytes, is read no further,
    // which spares each build the cutting of nearly every source.
    let (alone, path) = spells(held);
    let starts = || found(held, b'C', |at| held[at..].starts_with(b"Command"));
    if !(path || alone && starts()) {
        return Some(Vec::new());
    }
    let (pieces, literals) = pieces(held, most)?;
    // What the pieces and the counts beside them leave of the limit is the room of the lists
    // below.
    let slots = pieces
        .capacity()
        .checked_mul(size_of::<(usize, Piece<'_>)>())?;
    let counts = literals.capacity().checked_mul(size_of::<usize>())?;
    let mut room = most.checked_sub(slots)?.checked_sub(counts)?;
    let at = |index: usize| pieces.get(index).map(|(_, piece)| *piece);
    let mark = |index: usize, byte: u8| at(index) == Some(Piece::Mark(byte));
    let text = |index: usize| match at(index) {
        Some(Piece::Text(text, _)) => Some(text),
        _ => None,
    };
    // Whether the piece at `index` is the word `word` as the source spells it plain: behind
    // `r#` the word is a name.
    let plainly = |index: usize, word: &[u8]| {
        let plain = |(offset, piece): &(usize, Piece<'_>)| {
            *piece == Piece::Word(word) && held[*offset] == word[0]
        };
        pieces.get(index).is_some_and(plain)
    };
    // Whether the piece at `index` is the keyword `use` of an import: the word spelled plain,
    // behind no `$`, where it is a macro's parameter, and ahead of no `<`, where it opens the
    // list of a precise capture bound.
    let keyword = |index: usize| {
        plainly(index, b"use") && !(index > 0 && mark(index - 1, b'$')) && !mark(index + 1, b'<')
    };
    // Whether the piece at `index` is a parameter `$use` that a call can fill with the
    // keyword. Behind a `$` the word names the parameter whatever spells it, so `$r#use` is
    // one as well. Directly ahead of the keyword `as` it is the operand of a cast, and
    // directly ahead of one `:` a matcher names it or it stands for a name.
    let filled = |index: usize| {
        let named = mark(index + 1, b':') && !mark(index + 2, b':');
        let cast = plainly(index + 1, b"as");
        let word = at(index) == Some(Piece::Word(b"use"));
        index > 0 && mark(index - 1, b'$') && word && !cast && !named
    };
    // Whether a char literal stands behind the piece at `index` with no piece between: the
    // reader makes no piece of one, so the pieces on its two sides look as if one stood behind
    // the other.
    let lettered = |index: usize| literals.binary_search(&(index + 1)).is_ok();
    // The matching of the source's brackets, which `matched` makes at the first reader that
    // asks where a group ends: a source with no generic list behind a word of a start, no `<`
    // at the head of a part of an argument's path, no `$(` in a `use` and no declaration
    // whose first search ends at the `=` of a binding asks for none.
    let mut groups: Option<Vec<[usize; 2]>> = None;
    // Where the search for a constant's value ends from each piece, which `valued` records
    // at the first declaration: a source that declares no constant asks for none.
    let mut stops: Option<Vec<usize>> = None;
    // Where that search ends from each piece with each group in angle brackets passed, which
    // `valued` records over a second view of the pieces at the first declaration whose
    // first search ends at the `=` of a binding.
    let mut passed: Option<Vec<usize>> = None;
    // The piece that opens the group which each piece closes, by the reading with the brackets
    // and the arrow, and the count of the pieces for a piece that closes none. `opening`
    // makes it of the matching for the first reader that asks which `<` a `>` closes, and
    // charges it to the room as the other lists are.
    let mut openers: Option<Vec<usize>> = None;
    let opening = |groups: &Option<Vec<[usize; 2]>>, room: &mut usize| {
        let ends = groups.as_deref().unwrap_or_default();
        let mut list = Vec::new();
        for _ in 0..ends.len() {
            kept(&mut list, ends.len(), room)?;
        }
        for (open, [_, behind]) in ends.iter().enumerate() {
            if let Some(close) = behind.checked_sub(1) {
                list[close] = open;
            }
        }
        Some(list)
    };
    // The index behind the group that the piece at `index` opens, a `<` by the count of `<`
    // and `>` alone or, as `whole`, a `<` or a bracket with the brackets and the arrow read:
    // `Some(None)` where the group never closes.
    let group =
        |groups: &mut Option<Vec<[usize; 2]>>, room: &mut usize, index: usize, whole: bool| {
            if groups.is_none() {
                let byte = |index: usize| match at(index) {
                    Some(Piece::Mark(byte)) => byte,
                    _ => 0,
                };
                *groups = Some(matched(pieces.len(), byte, room)?);
            }
            let behind = groups.as_ref()?[index][usize::from(whole)];
            Some((behind > 0).then_some(behind))
        };
    // The index of the mark `*`, `+` or `?` that ends a repetition of a macro's text whose `)`
    // stands at `close`: the mark stands directly behind the `)`, behind a separator of one
    // piece that is no bracket, or behind `::`.
    let repeats = |close: usize| {
        let bracket = |byte: u8| matches!(byte, b'(' | b')' | b'[' | b']' | b'{' | b'}');
        let apart = match at(close + 1) {
            Some(Piece::Mark(b':')) if mark(close + 2, b':') => 3,
            Some(Piece::Mark(byte)) if bracket(byte) => 1,
            _ => 2,
        };
        let marks = |index: &usize| matches!(at(*index), Some(Piece::Mark(b'*' | b'+' | b'?')));
        [close + 1, close + apart].into_iter().find(marks)
    };
    // Each constant and static of the source with whether its value names the interpreter,
    // each name that a `use` renames with the name it brings under it, and the offset of each
    // piece that a finding stands at.
    let mut declared = Vec::new();
    let mut renamed: Vec<(&[u8], &[u8])> = Vec::new();
    let mut named = Vec::new();
    // The index behind the last `use` that was read, so that each is read once.
    let mut read = 0;
    // Whether a piece stands in an import, behind the keyword `use` and ahead of the `;` that
    // ends it, how many brackets opened since that keyword are open, and the index behind the
    // last piece that the second reading of an import has read.
    let (mut import, mut nested, mut plain) = (false, 0_usize, 0_usize);
    // The words that may end the path of a `use` with a repetition, and for each open
    // repetition what its `)` restores with the name behind an `as` that opens it, as the arm
    // of `use` holds them. Both serve every `use` of the source and are charged to the room as
    // they grow.
    let mut ends: Vec<&[u8]> = Vec::new();
    let mut entered: Vec<Entered<'_>> = Vec::new();
    for (index, (offset, piece)) in pieces.iter().enumerate() {
        match piece {
            // A `use` holds words, `::`, braces, commas and `*` up to its `;`, and in a macro's
            // text a `$`, as the one of `$crate`. Behind an `as` stands the name that the word
            // ahead of it is brought under. In a macro's text its path may hold a repetition
            // as well: `$(`, pieces that are read as the import's own, the `)` that closes the
            // `(`, a separator or none, and the mark, as `repeats` reads them. The reader
            // passes a repetition of that form and reads on, and ends the `use` at the `(` of
            // any other group: it expands nothing. The keyword opens the import, and so does a
            // parameter `$use`, which a call can fill with the keyword, unless `as` or one `:`
            // stands directly behind it. A name `r#use` opens none, and neither does the `use`
            // of a capture bound: outside an import an `as` behind
            // such a word is a cast or stands in a qualified path. Inside an import whose walk
            // ended ahead of such a word, the walk is taken up at it.
            Piece::Word(b"use") if index >= read && (import || keyword(index) || filled(index)) => {
                import = true;
                read = index + 1;
                // Whether the `use` holds a repetition, the index of the mark that ended one
                // last, the index of the `(` that opened one last, and how many braces of the
                // `use` are open at `read`.
                let (mut repeated, mut ended, mut opened) = (false, 0_usize, 0_usize);
                let mut braces = 0_usize;
                // The words that may end the import's path at `read`, as the source spells
                // them: one at the most ahead of the first repetition, held in `last`, and
                // from there the entries of `ends` from `set` on. The first piece of a
                // repetition reads the words that the repetition was entered with. A
                // repetition that may stand no time, with the mark `?` or `*`, keeps those
                // words beside the ones its pieces leave: `shared` holds where they end
                // while no piece of the repetition has cleared them, and `entered` holds the
                // `set` and the `shared` that its `)` restores. A repetition that stands once
                // or more keeps what its pieces leave, and `entered` holds `None` for it. A
                // word behind a `$` is a macro's parameter and ends the path with no name
                // that the source spells, and `::`, a comma, a `*` and a brace leave no word
                // to end it.
                let (mut last, mut set, mut shared) = (None, 0_usize, None);
                ends.clear();
                entered.clear();
                while let Some(piece) = at(read) {
                    match (piece, at(read - 1), at(read + 1)) {
                        // Inside the walk of an import the keyword `use` alone opens an import
                        // of its own, which is read from there. A name spelled `r#use` and a
                        // parameter `$use` are pieces of this import as any other name and
                        // parameter.
                        (Piece::Word(b"use"), ..) if keyword(read) => break,
                        // Behind the start of the first repetition of its `use`, a parameter
                        // ahead of `as` names no name that the source brings. A name spelled
                        // `r#as` between two words is no keyword and falls to the arm of a
                        // word.
                        (Piece::Word(b"as"), Some(Piece::Word(from)), Some(Piece::Word(to)))
                            if plainly(read, b"as") =>
                        {
                            if !(repeated && mark(read - 2, b'$')) {
                                kept(&mut renamed, (from, to), &mut room)?;
                            }
                        }
                        // Behind the mark of a repetition, and as the first piece of one, `as`
                        // renames each word that may end the path there. A name spelled
                        // `r#as` is a name there and renames nothing, and so does an `as`
                        // behind a char literal, of which the reader makes no piece: the
                        // literal is the first piece there, and the `as` casts it.
                        (Piece::Word(b"as"), _, Some(Piece::Word(to)))
                            if (read - 1 == ended || read - 1 == opened)
                                && held[pieces[read].0] == b'a'
                                && !lettered(read - 1) =>
                        {
                            for from in &ends[set..] {
                                kept(&mut renamed, (*from, to), &mut room)?;
                            }
                            // Where it opens a repetition, it opens each repetition around
                            // that one whose first piece the one inside it is, and may stand
                            // behind a turn of any of them: their `)` reads on from here. A
                            // char literal behind the `(` is that repetition's first piece.
                            let mut first = read;
                            for (_, turn) in entered.iter_mut().rev() {
                                let opens = read == opened + 1 && mark(first - 1, b'(');
                                if !opens || lettered(first - 1) {
                                    break;
                                }
                                (*turn, first) = (Some(to), first - 2);
                            }
                        }
                        (Piece::Word(word), before, _) => {
                            cleared(&mut ends, &mut set, &mut shared);
                            last = (before != Some(Piece::Mark(b'$'))).then_some(word);
                            if let Some(word) = last.filter(|_| repeated) {
                                kept(&mut ends, word, &mut room)?;
                            }
                        }
                        (Piece::Mark(b':' | b',' | b'*'), ..) => {
                            cleared(&mut ends, &mut set, &mut shared);
                            last = None;
                        }
                        (Piece::Mark(b'{'), ..) => {
                            cleared(&mut ends, &mut set, &mut shared);
                            (braces, last) = (braces + 1, None);
                        }
                        // A `}` that the `use` did not open closes the tree around it. A
                        // `use` that holds a repetition ends there; one that holds none is
                        // read on behind it.
                        (Piece::Mark(b'}'), ..) => {
                            if repeated && braces == 0 {
                                break;
                            }
                            cleared(&mut ends, &mut set, &mut shared);
                            (braces, last) = (braces.saturating_sub(1), None);
                        }
                        (Piece::Mark(b'$'), ..) => {}
                        (Piece::Mark(b'('), Some(Piece::Mark(b'$')), _) => {
                            let close = group(&mut groups, &mut room, read, true)?;
                            let close = close.map(|behind| behind - 1);
                            let close = close.filter(|close| mark(*close, b')'));
                            let Some(end) = close.and_then(repeats) else {
                                break;
                            };
                            // The first piece of a repetition reads the words that may end
                            // the path ahead of it. A repetition that may stand no time, with
                            // the mark `?` or `*`, keeps those words whatever its pieces
                            // leave, and one that stands once or more keeps what its pieces
                            // leave of them.
                            if let Some(word) = last.filter(|_| !repeated) {
                                kept(&mut ends, word, &mut room)?;
                            }
                            let restored = (!mark(end, b'+')).then_some((set, shared));
                            if restored.is_some() {
                                shared = Some(ends.len());
                            }
                            kept(&mut entered, (restored, None), &mut room)?;
                            (last, repeated, opened) = (None, true, read);
                        }
                        (Piece::Mark(b')'), ..) => {
                            let (Some((restored, turn)), Some(end)) =
                                (entered.pop(), repeats(read))
                            else {
                                break;
                            };
                            // A repetition that may stand more than once with no separator
                            // puts its first piece directly behind its last, so an `as`
                            // that opens it renames the words that its pieces leave here. A
                            // char literal between the `)` and the mark is a separator.
                            let joined = end == read + 1 && !mark(end, b'?') && !lettered(read);
                            if let Some(to) = turn.filter(|_| joined) {
                                for from in &ends[set..] {
                                    kept(&mut renamed, (*from, to), &mut room)?;
                                }
                            }
                            if let Some(restored) = restored {
                                (set, shared) = restored;
                            }
                            (ended, read) = (end, end);
                        }
                        _ => break,
                    }
                    read += 1;
                }
            }
            // The pieces behind a name `r#use` and behind a parameter `$use` inside the walk
            // of an import are read a second time, as a `use` with no repetition is read:
            // words, `::`, commas, braces, `*` and `$`, up to the first other piece. There a
            // parameter ahead of `as` brings its word, inside a repetition as outside one, and
            // a name `r#as` is a word as any other.
            // Each second reading starts behind the one before it.
            Piece::Word(b"use") if import && index >= plain => {
                plain = index + 1;
                while let Some(piece) = at(plain) {
                    match (piece, at(plain - 1), at(plain + 1)) {
                        (Piece::Word(b"as"), Some(Piece::Word(from)), Some(Piece::Word(to)))
                            if plainly(plain, b"as") =>
                        {
                            kept(&mut renamed, (from, to), &mut room)?;
                        }
                        (
                            Piece::Word(_) | Piece::Mark(b':' | b',' | b'{' | b'}' | b'*' | b'$'),
                            ..,
                        ) => {}
                        _ => break,
                    }
                    plain += 1;
                }
            }
            // An import ends at its `;`: one that stands outside every bracket opened since
            // the import's keyword and that is no separator of a repetition, between a `)`
            // and its mark. A `;` of the macro's text inside the import ends nothing: a call
            // can leave the group that holds it out.
            Piece::Mark(b'(' | b'[' | b'{') if import => nested += 1,
            Piece::Mark(b')' | b']' | b'}') if import => nested = nested.saturating_sub(1),
            Piece::Mark(b';') => {
                let marks = matches!(at(index + 1), Some(Piece::Mark(b'*' | b'+' | b'?')));
                let separates = index > 0 && mark(index - 1, b')') && marks;
                import &= nested > 0 || separates;
            }
            // `'static` names a lifetime and declares nothing. The word `mut` behind `static`
            // is the keyword where the source spells it plain: `r#mut` is the declaration's
            // name.
            Piece::Word(b"const" | b"static") if index == 0 || !mark(index - 1, b'\'') => {
                let mutable =
                    at(index + 1) == Some(Piece::Word(b"mut")) && held[pieces[index + 1].0] == b'm';
                let name = index + 1 + usize::from(mutable);
                let Some(Piece::Word(constant)) = at(name) else {
                    continue;
                };
                // A declaration has one `:` behind its name, which the `const` of a raw
                // pointer's type has not: behind the first word of a pointer to a qualified
                // type, as `*const std::primitive::str`, stand the two colons of a path, and
                // that word declares nothing. Three colons are a declaration's `:` and the
                // `::` that opens its type, as in `const P: ::module::Ty`.
                // The value stands behind the first `=` outside a bracketed type,
                // where no `;` and no `{` comes first. A `{` or a `(` directly behind a word
                // and a `!` opens the group of a macro's call, which spells a type as any other
                // does: the search goes on behind the bracket that closes the group. It finds
                // no value where no `}` closes a group in braces, and reads on inside a group
                // that no `)` closes. A value inside a call's round group that names the
                // interpreter stands as the constant's own: the reader expands no macro, and
                // a constant that it refused by that reading stays refused. `valued` records
                // where the search ends from each piece, once for every constant of the
                // source. Where that search ends at the `=` of a binding in the type's angle
                // brackets, the value is read from a second record, which `valued` makes
                // over a view of the pieces in which each `<` that the matching closes, by
                // its reading with the brackets and the arrow, and the `>` that closes it
                // stand as `[` and `]`: that search passes a type's angle brackets as it
                // passes square ones. The `=` of a binding stands directly behind a word
                // that stands directly behind a `<` or a `,`, and no literal with a `;`
                // stands behind it: a `=` with such a literal is read by the first search
                // alone, as every other declaration is, and nearly every source asks for
                // no second record.
                if !mark(name + 1, b':') || (mark(name + 2, b':') && !mark(name + 3, b':')) {
                    continue;
                }
                let kind = |index: usize| match pieces[index].1 {
                    Piece::Mark(byte) => byte,
                    Piece::Word(_) => b'a',
                    Piece::Text(..) => 0,
                };
                let interpreter = |index: usize| text(index).is_some_and(program);
                if stops.is_none() {
                    stops = Some(valued(pieces.len(), kind, interpreter, &mut room)?);
                }
                let mut ends = stops.as_ref()?;
                let first = ends[name];
                let bound = mark(first, b'=')
                    && matches!(at(first - 1), Some(Piece::Word(_)))
                    && (mark(first - 2, b'<') || mark(first - 2, b','))
                    && !(text(first + 1).is_some() && mark(first + 2, b';'));
                if bound {
                    if passed.is_none() {
                        // The matching is made here where no reader has asked for it.
                        group(&mut groups, &mut room, name, true)?;
                        if openers.is_none() {
                            openers = Some(opening(&groups, &mut room)?);
                        }
                        let (closes, opens) = (groups.as_deref()?, openers.as_deref()?);
                        let angled = |index: usize| match kind(index) {
                            b'<' if closes[index][1] > 0 => b'[',
                            b'>' if opens[index] < opens.len() => b']',
                            byte => byte,
                        };
                        passed = Some(valued(pieces.len(), angled, interpreter, &mut room)?);
                    }
                    ends = passed.as_ref()?;
                }
                let equals = ends[name];
                let value = equals + 1;
                if !mark(equals, b'=') {
                    continue;
                }
                let literal = text(value).filter(|_| mark(value + 1, b';'));
                let python = literal.is_some_and(program);
                kept(&mut declared, (constant, python), &mut room)?;
                // A value that names the interpreter inside a call's round group stands ahead
                // of the value that a compiler takes. For such a group the entry of the inner
                // value's `;` is where the search behind the group ends, and the reader
                // reads the value there as well, where the call stands in the declaration's
                // own type: the entry of the inner literal is the call's `(`, behind the
                // name. A declaration inside the call's group takes no value behind the call.
                let crossed = python && (name + 1..value).contains(&ends[value]);
                let outer = match crossed {
                    true => Some(ends[value + 1] + 1).filter(|outer| mark(outer - 1, b'=')),
                    false => None,
                };
                // `python` holds for the inner literal, so the outer one alone is judged here.
                let judged =
                    |outer: &usize| mark(outer + 1, b';') && text(*outer).is_some_and(program);
                for value in [Some(value), outer.filter(judged)].into_iter().flatten() {
                    let path = text(value).filter(|_| mark(value + 1, b';'));
                    if python && path.is_some_and(|path| path.starts_with(b"/")) {
                        kept(&mut named, pieces[value].0, &mut room)?;
                    }
                }
            }
            // A cooked literal may open with a backslash at a line's end, ahead of its `#!`.
            Piece::Text(text, escapes)
                if text.starts_with(b"#!") || (*escapes && text.starts_with(b"\\")) =>
            {
                let script_text = spelled(text, *escapes)?;
                let mut lines = script_text.split(|&byte| byte == b'\n');
                if script(lines.next().unwrap_or_default()) && lines.any(executes) {
                    kept(&mut named, *offset, &mut room)?;
                }
            }
            _ => {}
        }
    }
    // The index behind a generic list `::<..>` that opens at `index`, by the count of `<` and
    // `>` alone or, as `whole`, with the brackets and the arrow read, and `index` where none
    // opens there or the list never closes.
    let generics =
        |groups: &mut Option<Vec<[usize; 2]>>, room: &mut usize, index: usize, whole: bool| {
            let opens = mark(index, b':') && mark(index + 1, b':') && mark(index + 2, b'<');
            if !opens {
                return Some(index);
            }
            Some(group(groups, room, index + 2, whole)?.unwrap_or(index))
        };
    // The names under which a start names the interpreter: the name of each constant or static
    // whose value holds its name and each name that a `use` renames one of them to, a renamed
    // name among them. A rename only adds a name. The compiler compares two names in their
    // composed form, for which the reader holds no table, so a name spelled with a byte above
    // 127 may be any of them.
    let mut names: Vec<&[u8]> = Vec::new();
    for (name, _) in declared.iter().filter(|(_, python)| *python) {
        kept(&mut names, *name, &mut room)?;
    }
    spread(&mut names, &mut renamed, &mut room)?;
    names.sort_unstable();
    names.dedup();
    // Whether a start that names a constant by `name` names the interpreter, whatever path
    // leads to `name`: `name` is one of the names, or a byte above 127 in it or in one of them
    // leaves open whether it is.
    let wide = names.iter().any(|name| !name.is_ascii());
    let resolved = |name: &[u8]| {
        names.binary_search(&name).is_ok() || !names.is_empty() && (wide || !name.is_ascii())
    };
    // The index of the last word of the qualified path that opens at `from`: `::` or none,
    // then words and groups in angle brackets with `::` between them, the last of them a word.
    // In a macro's text `$crate` opens the path as `crate` does.
    // A group runs to the `>` that closes its `<`: a `>` inside parentheses, brackets or
    // braces closes nothing, and neither does the `>` of an arrow. `Some(None)` stands for a
    // path that ends in no word.
    let last = |groups: &mut Option<Vec<[usize; 2]>>, room: &mut usize, from: usize| {
        let colons = |index: usize| mark(index, b':') && mark(index + 1, b':');
        let rooted = mark(from, b'$') && at(from + 1) == Some(Piece::Word(b"crate"));
        let mut piece = from + usize::from(rooted) + 2 * usize::from(colons(from));
        loop {
            let word = matches!(at(piece), Some(Piece::Word(_)));
            let behind = if mark(piece, b'<') {
                group(groups, room, piece, true)?
            } else {
                word.then_some(piece + 1)
            };
            let Some(behind) = behind else {
                return Some(None);
            };
            if !colons(behind) {
                return Some(word.then_some(piece));
            }
            piece = behind + 2;
        }
    };
    // For each piece, how many `<` up to it the two readings of the matching close apart. It
    // is made of the matching for the first start that asks whether the count of `<` and `>`
    // alone reads a list as the other reading does, and charged to the room as the other
    // lists are.
    let mut apart: Option<Vec<usize>> = None;
    // Whether the piece at `end` is the mark of a repetition `$(..)` that opens behind the
    // `<` at `open`: its `)` stands directly ahead of the mark, or ahead of a separator
    // that `repeats` reads. `list` holds the piece that opens each group.
    let turns = |list: &[usize], open: usize, end: usize| {
        (1..=3).any(|back| {
            let Some(close) = end.checked_sub(back).filter(|close| mark(*close, b')')) else {
                return false;
            };
            let opens = list[close];
            repeats(close) == Some(end)
                && open + 1 < opens
                && opens < close
                && mark(opens - 1, b'$')
        })
    };
    // Whether the pieces between the `<` at `open` and the word at `index` spell a path that
    // ends in that word: words and groups in angle brackets with `::` between them, the `$`
    // of a parameter ahead of a word and a generic list directly behind one among them, and
    // `::` or nothing ahead of the first. `list` holds the piece that opens each group. A
    // reference, a pointer and a type behind `dyn` or `impl` spell no such path, also where a
    // path that opens with `::` stands behind that word, as in `<dyn ::api::Command>`: the
    // word `dyn` or `impl`, spelled plain and behind no `$`, is no word of a path. In a
    // source of the 2015 edition `dyn` may name a module, and is read as the keyword all
    // the same. Where the
    // walk meets the mark of a repetition, the pieces count as such a path: the reader
    // expands no macro, and a call can spell a path through the repetition.
    let path = |list: &[usize], open: usize, index: usize| {
        let mut part = index;
        loop {
            part -= usize::from(mark(part - 1, b'$'));
            if part - 1 == open {
                return true;
            }
            if !(mark(part - 1, b':') && mark(part - 2, b':')) {
                return turns(list, open, part - 1);
            }
            part -= 2;
            if part - 1 == open {
                return true;
            }
            let mut ahead = part - 1;
            if mark(ahead, b'>') {
                ahead = list[ahead];
                if !(open < ahead && ahead < part) {
                    return false;
                }
                ahead -= usize::from(matches!(at(ahead - 1), Some(Piece::Word(_))));
            } else if !matches!(at(ahead), Some(Piece::Word(_))) {
                return turns(list, open, ahead);
            } else if !mark(ahead - 1, b'$') && (plainly(ahead, b"dyn") || plainly(ahead, b"impl"))
            {
                return false;
            }
            part = ahead;
        }
    };
    for index in 0..pieces.len() {
        if at(index) != Some(Piece::Word(b"Command")) {
            continue;
        }
        // `<Command>::new` is the plain form with its type in angle brackets, and a generic
        // list may stand between `new` and the call's parenthesis. The list ends where the
        // count of `<` and `>` alone ends it and where the count that reads the brackets and
        // the arrow ends it, which is behind a `>` of an arrow or inside braces that the first
        // takes for its end: a start behind either end is a finding. The second reading is
        // taken where it ends the list at another piece than the first, and only where
        // `Command` is the receiver: behind a `>`, the `<` that opens the group which that
        // `>` closes stands behind no `::`, whatever the path between the two holds, as in
        // `<std::process::Command>::new` and `<<Runner as Tool>::Command>::new`, where the
        // `<` of `Factory::<Command>::new` opens the list of another type. What stands
        // between the two is a path that ends in `Command`: a reference to it, as in
        // `<&Command>::new`, names another type, whose `new` is not the start. The reader asks
        // what the brackets hold wherever `Command` stands in them ahead of a list, whichever
        // `>` the two readings end that list at. Where both end it at one `>`, behind
        // brackets that open behind no `::` and hold no path to `Command`, the count alone
        // stands where it reads the list as the other reading does. A list that holds a `<`
        // which the two readings close apart reaches its own end by a miscount: in
        // `<fn() -> Command>::new::<{ 1 < 2 }, fn() -> u8>("python3")` the count alone closes
        // the comparison's `<` at the arrow's `>`. The call behind such a list draws no line
        // where the brackets open with `&`, with `*` and a plain `const` or `mut`, or with a
        // plain `dyn`, `impl` or `fn`: they hold a reference, a pointer, a trait object or a
        // function pointer, whose `new` is another type's. Brackets in which the reader
        // reads no path and no such opening keep the line: a macro's call can spell a path
        // in them, as in `<$d m::Command>`, where `$d` stands for the `$` of a macro that
        // the text defines, and as in `$($x)<* ::process::Command>`, where the `<`
        // separates the turns of a repetition and the `*` is its mark. Behind a type
        // argument the count alone is
        // read in every list: `Factory::<Command>` may be an alias of its argument.
        let colons = index + 1 + usize::from(mark(index + 1, b'>'));
        let opens = mark(colons, b':')
            && mark(colons + 1, b':')
            && at(colons + 2) == Some(Piece::Word(b"new"));
        if !opens {
            continue;
        }
        let plain = generics(&mut groups, &mut room, colons + 3, false)?;
        let mut whole = generics(&mut groups, &mut room, colons + 3, true)?;
        let listed = whole != plain || plain != colons + 3;
        if listed && colons != index + 1 {
            if openers.is_none() {
                openers = Some(opening(&groups, &mut room)?);
            }
            let list = openers.as_deref().unwrap_or_default();
            let open = list.get(index + 1).copied().filter(|&open| {
                open < pieces.len() && !(open >= 2 && mark(open - 1, b':') && mark(open - 2, b':'))
            });
            if !open.is_some_and(|open| path(list, open, index)) {
                let other = open.is_some_and(|open| {
                    let named = |at: usize, word: &[u8]| plainly(at, word);
                    let pointer = named(open + 2, b"const") || named(open + 2, b"mut");
                    let pointed = mark(open + 1, b'&') || (mark(open + 1, b'*') && pointer);
                    let first = |word: &[u8]| named(open + 1, word);
                    pointed || first(b"dyn") || first(b"impl") || first(b"fn")
                });
                if other && whole == plain {
                    if apart.is_none() {
                        let ends = groups.as_deref().unwrap_or_default();
                        let (mut counts, mut count) = (Vec::new(), 0_usize);
                        for (opener, [alone, bracketed]) in ends.iter().enumerate() {
                            count += usize::from(mark(opener, b'<') && alone != bracketed);
                            kept(&mut counts, count, &mut room)?;
                        }
                        apart = Some(counts);
                    }
                    let counts = apart.as_deref().unwrap_or_default();
                    if counts[whole - 1] > counts[colons + 5] {
                        continue;
                    }
                }
                whole = plain;
            }
        }
        for open in [Some(plain), (whole != plain).then_some(whole)] {
            let Some(mut given) = open.filter(|open| mark(*open, b'(')) else {
                continue;
            };
            given += 1;
            while mark(given, b'&') {
                given += 1;
            }
            let whole = last(&mut groups, &mut room, given)?;
            // A path may lead to a constant, as `Self::NAME` and `Runner::<u8>::NAME` do: its
            // last word names the constant, whatever words stand ahead of it. This walk takes
            // each `>` for the end of a list, an arrow's among them, and so may end at an
            // earlier word than the whole path's last: a start by either word is a finding.
            while let Some(Piece::Word(_)) = at(given) {
                let behind = generics(&mut groups, &mut room, given + 1, false)?;
                if !(mark(behind, b':') && mark(behind + 1, b':')) {
                    break;
                }
                given = behind + 2;
            }
            for given in [Some(given), whole].into_iter().flatten() {
                let started = match at(given) {
                    Some(Piece::Word(constant)) => resolved(constant),
                    _ => text(given).is_some_and(program),
                };
                // A comma may stand behind the one argument, as rustfmt writes a call it
                // breaks.
                let closes = given + 1 + usize::from(mark(given + 1, b','));
                // A literal stays the argument where a method call stands directly behind it,
                // as `.to_owned()`: the call is a start whatever the method is and whatever
                // stands behind it.
                let called = text(given).is_some() && mark(given + 1, b'.');
                if started && (called || mark(closes, b')')) {
                    kept(&mut named, pieces[given].0, &mut room)?;
                }
            }
        }
    }
    // The offsets in the source's order, each once, and the line of each, each line once. The
    // offsets ascend, so the walk back from one ends at the end of the line taken last and
    // the walk forward begins at the offset: no byte is walked twice either way.
    named.sort_unstable();
    named.dedup();
    let (mut lines, mut end) = (Vec::new(), None);
    for offset in named {
        if end.is_some_and(|end| offset < end) {
            continue;
        }
        let floor = end.unwrap_or(0);
        let before = held[floor..offset].iter().rposition(|&byte| byte == b'\n');
        let from = before.map_or(floor, |feed| floor + feed + 1);
        let length = held[offset..].iter().position(|&byte| byte == b'\n');
        let to = offset + length.unwrap_or(held.len() - offset);
        kept(&mut lines, &held[from..to], &mut room)?;
        end = Some(to);
    }
    Some(lines)
}

/// The most bytes that the pieces of one Rust source and the lists read from them take
/// together in each of its two readings, [`launches`] and [`invokes`], once the source is cut:
/// until then each of the two lists that [`pieces`] gives is held to it alone. Counted apart
/// from those, it is the most that the list of a shell text's lines takes in [`forms`].
pub const SCRATCH: usize = 1 << 27;

/// Why [`bounded`] gives no findings, [`faults_within`] no lines and [`listed`] no rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spent {
    /// The findings or the fault lines take more than the room given, or the allocator refuses
    /// the place of a finding among an entry's findings, the copy of its path or of its line,
    /// or the place of a fault line of a range's comparison in its list.
    Room,
    /// The pieces of a Rust source and the lists read from them take more than [`SCRATCH`]
    /// bytes, or the list of a shell text's lines that [`forms`] makes does, or the memory for
    /// either is refused.
    Scratch,
    /// The rows of a port list and the lists made of them take more than the room given,
    /// [`LISTED`] bytes for a tree, or their memory is refused.
    Listed,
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

/// `executed` returns the executable's word of a call where it names a Python interpreter by
/// [`program`]. `behind` holds the bytes behind the call's `exec` or `env`, and `assigns` tells
/// that the call is `env`. The word stands behind one space or tab or more and runs to the end
/// of `behind` or to its first byte that [`ends`] takes. A word that opens with `-` is an
/// option and none. Behind `env` a word that holds `=` is an assignment and none; behind `exec`
/// the word is the executable whatever `=` it holds, as the path `build=debug/bin/python3` is.
fn executed(behind: &[u8], assigns: bool) -> Option<&[u8]> {
    let blank = |byte: &&u8| matches!(byte, b' ' | b'\t');
    let gap = behind.iter().take_while(blank).count();
    // With no space or tab behind the call the bytes behind it are no word of it, and a long
    // word that holds many calls is read once and not once for each.
    if gap == 0 {
        return None;
    }
    let word = behind[gap..].split(ends).next().unwrap_or_default();
    // An option opens with `-`, and an operand of `env` that holds `=` is an assignment:
    // neither is the executable.
    let assigned = assigns && word.contains(&b'=');
    (!word.starts_with(b"-") && !assigned && program(word)).then_some(word)
}

/// `runs` tells whether `text`, the bytes a string literal spells, holds `exec` or `env` with
/// the executable's word behind it that [`executed`] takes.
fn runs(text: &[u8]) -> bool {
    found(text, b'e', |at| {
        let rest = &text[at..];
        let word = match (rest.strip_prefix(b"exec"), rest.strip_prefix(b"env")) {
            (Some(behind), _) => executed(behind, false),
            (None, Some(behind)) => executed(behind, true),
            (None, None) => None,
        };
        word.is_some()
    })
}

/// `carries` tells whether `line`, a line of a text without its line feed, ends in a backslash,
/// a carriage return aside. In a literal with escapes the bytes of the next line then stand on
/// the same line of the text the literal spells.
fn carries(line: &[u8]) -> bool {
    line.strip_suffix(b"\r").unwrap_or(line).ends_with(b"\\")
}

/// `carried` returns the count of the bytes of `text` in which a literal with escapes spells
/// one line of its text, as [`spelled`] reads them: up to the first line feed of the text,
/// which the source spells as a line feed that no backslash takes or as the escape `\n`, with
/// that line feed or that escape, or to the end of `text`. So of `"#!/bin/sh\n\`,
/// `    exec python3 \"$@\"\n\` and `    echo done\n"` on three lines of a source the second
/// line of the text is the bytes from the backslash that ends the first of the three to the
/// escape on the second. A backslash at a line's end takes the
/// line feed and the white space behind it, lines of white space alone among it, so the line
/// goes on behind them; a backslash ahead of a carriage return that no line feed follows takes
/// nothing. Where `first` holds, the line is the first line of the text that the literal
/// spells, and `text` may run past the literal's end: the count then ends ahead of that line
/// feed, ahead of the first escape of a line feed and ahead of the first quote that no
/// backslash takes, which closes the literal.
fn carried(text: &[u8], first: bool) -> usize {
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        match (byte, text.get(at + 1)) {
            (b'\n', _) => return at + usize::from(!first),
            (b'"', _) | (b'\\', Some(b'n')) if first => return at,
            (b'\\', Some(b'n')) => return at + 2,
            (b'\\', Some(&feed @ (b'\n' | b'\r')))
                if feed == b'\n' || text.get(at + 2) == Some(&b'\n') =>
            {
                let blank = |byte: &&u8| byte.is_ascii_whitespace();
                at += 1 + text[at + 1..].iter().take_while(blank).count();
            }
            (b'\\', Some(b'r' | b't' | b'0' | b'\\' | b'\'' | b'"')) => at += 2,
            _ => at += 1,
        }
    }
    at
}

/// `opening` returns the bytes in which the source spells the first line of `text`, the text of
/// a string literal or the bytes of a source from a literal's first byte on. In a literal with
/// escapes, as `escapes` tells, they are the bytes that [`carried`] counts for a first line:
/// the line ends ahead of the first escape of a line feed,
/// of the first quote that no backslash takes, which closes the literal, and of the first line
/// feed that no backslash takes. A backslash at a line's end takes the line feed and the white
/// space behind it, lines of white space alone among it, and the first line goes on behind
/// them. In a raw literal the bytes are the first line of `text` with its line feed and with
/// each line that a backslash at a line's end would carry it on to: the line behind such a
/// backslash and, ahead of that line, each line of white space alone.
fn opening(text: &[u8], escapes: bool) -> &[u8] {
    if escapes {
        return &text[..carried(text, true)];
    }
    let (mut end, mut carried) = (0, false);
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        end += line.len();
        let whole = line.strip_suffix(b"\n");
        let blank = carried && whole.is_some_and(|line| line.trim_ascii().is_empty());
        carried = blank || whole.is_some_and(carries);
        if !carried {
            break;
        }
    }
    &text[..end]
}

/// `heads` tells whether `text`, the text of a string literal in which a backslash escapes as
/// `escapes` tells, opens with `#!` and holds `python` in any ASCII case in the bytes that spell
/// its first line, by [`opening`].
fn heads(text: &[u8], escapes: bool) -> bool {
    text.starts_with(b"#!") && lettered(opening(text, escapes))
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
/// it, or on a line before it that a backslash at its end carries on, with or without lines of
/// white space alone between the two, which such a backslash takes as well. No line feed stands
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
        let mut before = lines.next();
        while before.is_some_and(|line| line.trim_ascii().is_empty()) {
            before = lines.next();
        }
        match before {
            Some(before) if carries(before) => line = before,
            _ => return false,
        }
    }
}

/// `invokes` returns each line of the Rust source `held` that starts a Python interpreter by a
/// form of a string literal's text or of the source's code, in the source's order and once
/// each, without its line feed. A literal's text is the bytes [`spelled`] gives for the
/// literal, and it holds one of two forms:
///
/// - its first line, which ends at the text's first line feed, is a script's and names the
///   interpreter, by the test of a file's first line: `#!`, a word that does not open with `[`,
///   and `python` in any ASCII case. A text that opens with a Rust attribute holds none, as a
///   file that opens with one is no script;
/// - `exec` or `env`, one space or tab or more, and the executable's word, which is the name
///   [`starts`] reads, `python` alone or with a version, and nothing more, alone or as the last
///   part of a path. The word ends at the text's end, at a space, a tab, a line feed and a
///   carriage return, and at `<`, `>`, `|`, `&`, `;`, `(`, `)`, a quote mark and a backtick. A
///   word that opens with `-` is an option and no executable. Behind `env` a word that holds
///   `=` is an assignment and no executable; behind `exec` the word is the executable whatever
///   `=` it holds. The form reads `exec` and `env` at any byte of the text,
///   also at the end of a longer word, as in `pyenv python3`.
///
/// The second form is read in the code of the source as well, as in the tokens of a macro's
/// call: a word of the code that ends in `exec` or `env`, one space or tab or more behind it
/// in the source's bytes, and the executable's word by the same test, [`executed`], read in
/// those bytes. The name of such a word is a piece of the source, so a name that stands in a
/// comment is none.
///
/// A comment and a char literal hold no form. A form of `exec` or `env` stands on the line of
/// the source that holds it, and two forms on one line are one line of the list. A form of the
/// code stands on its line. A literal's text is read one line at a time, by [`carried`]: a
/// line ends at a line feed of the text, which the escape `\n` spells as well, and a line that
/// a backslash at a line's end carries on is one line. So of `"#!/bin/sh\n\`,
/// `    exec python3 \"$@\"\n\` and `    echo done\n"` on three lines of a source the second
/// alone is a line of the list. A form of a line of the
/// text that stands on one line of the source stands on that line. A form of a line of the
/// text that a backslash carries over more lines of the source than one stands on each of
/// those lines that holds a byte of that line which the literal spells, whichever of them
/// holds the form's own bytes: a row of the port list then stands for one line of the source
/// alone, and a start added or rewritten on any of them is a line with no row. A line of the
/// source that holds white space alone, which the backslash takes with the line feed, or only
/// the backslash that carries the text on, holds no such byte. The first form stands on
/// the line on which its literal opens, where its `#!` stands. So does each start by the second
/// form on a later line of a script's text that [`executes`] takes, the test by which [`launches`]
/// takes the line on which the literal opens: the `exec` of an absolute path and every other start
/// of that line of the text stand on the literal's line alone. Where [`launches`] takes that line
/// as well, the two readings give the one start one finding. Where [`spells`] stops it ahead of the
/// source, as for a name behind two backslashes that each end a line, the line is a line of this
/// function alone. A
/// literal is read for a form only where its text holds the letters as the source spells them,
/// by [`heads`] for the first form and by [`words`] for the second, so the verdict on a literal
/// is that of its own bytes. The function reads one source by its text, so these pass it: a
/// name behind an option of `env` or of `exec`, behind an assignment of `env` or behind a quote
/// mark, a
/// file that the text calls by its name with neither `exec` nor `env` ahead of it, a name
/// whose letters `python` the source spells in pieces alone, with another escape than
/// [`spelled`] reads or builds at run
/// time, and a name with such an escape inside it or directly ahead of or behind it in the word
/// behind an `exec` or an `env`, as in `"exec python\x33"`. The first form asks for the letters
/// alone, so it takes `"#!/usr/bin/python\x33"`.
///
/// The pieces of the source, the counts that [`pieces`] gives beside them and the two lists the
/// reader makes of the pieces, the places of its findings and its lines, take `most` bytes at
/// the most together once the source is cut, as [`launches`] counts them: a source whose
/// requests pass that limit together has no list of lines, `None`, and so has one for which the
/// memory is refused, the memory for the copy of a literal's text among it.
pub fn invokes(held: &[u8], most: usize) -> Option<Vec<&[u8]>> {
    // A source whose bytes pass neither test holds no literal that passes one, which spares
    // each build the cutting of nearly every source. The bytes ahead of `clear` spell a first
    // line that holds no letters, and the search goes on behind them: a literal that opens
    // behind that line on the same source line is read by its own first line.
    let mut clear = 0;
    let opens = |at: usize| {
        let quoted = at >= clear && at > 0 && held[at - 1] == b'"';
        if !(quoted && held[at..].starts_with(b"#!")) {
            return false;
        }
        // The quote of a raw literal stands behind its `r` or behind its `#` marks.
        let escapes = !(at > 1 && matches!(held[at - 2], b'r' | b'#'));
        let line = opening(&held[at..], escapes);
        clear = at + line.len();
        lettered(line)
    };
    if !(words(held) || found(held, b'#', opens)) {
        return Some(Vec::new());
    }
    // The pieces stand in the source's order. What the pieces and the counts beside them leave
    // of the limit is the room of the two lists below, as in `launches`.
    let (pieces, literals) = pieces(held, most)?;
    let slots = pieces
        .capacity()
        .checked_mul(size_of::<(usize, Piece<'_>)>())?;
    let counts = literals.capacity().checked_mul(size_of::<usize>())?;
    let mut room = most.checked_sub(slots)?.checked_sub(counts)?;
    // The offset in the source of the first byte of `part`, a part of the source's bytes.
    let place = |part: &[u8]| part.as_ptr().addr() - held.as_ptr().addr();
    // The offset at which the line of the byte at `at` opens. The pieces stand in the source's
    // order and so do the lines of a literal's text, so `at` stands at or behind each offset
    // asked for before it, and the search reads no byte twice.
    let (mut read, mut start) = (0, 0);
    let mut lined = |at: usize| {
        let feed = held[read..at].iter().rposition(|&byte| byte == b'\n');
        start = feed.map_or(start, |feed| read + feed + 1);
        read = at;
        start
    };
    // The lines of the forms, each by the offset at which it opens. A form that stays on the
    // line on which its literal opens can follow one on a later line of that literal, so the
    // offsets are put in order behind the walk.
    let mut opened: Vec<usize> = Vec::new();
    let mut formed = |opened: &mut Vec<usize>, at: usize| match opened.last() == Some(&at) {
        true => Some(()),
        false => kept(opened, at, &mut room),
    };
    for (offset, piece) in &pieces {
        match *piece {
            Piece::Text(text, escapes) => {
                let (headed, worded) = (heads(text, escapes), words(text));
                if !(headed || worded) {
                    continue;
                }
                let (from, open) = (place(text), lined(*offset));
                // Whether the text is a script's, by its first line, and the offset in the
                // text of the line that is read.
                let (mut scripted, mut at) = (false, 0);
                while at < text.len() {
                    let rest = &text[at..];
                    let length = if escapes {
                        carried(rest, false)
                    } else {
                        let feed = rest.iter().position(|&byte| byte == b'\n');
                        feed.map_or(rest.len(), |feed| feed + 1)
                    };
                    let line = &rest[..length];
                    if at == 0 || words(line) {
                        let spelled = spelled(line, escapes)?;
                        let mut lines = spelled.split(|&byte| byte == b'\n');
                        if at == 0 {
                            let head = lines.next().unwrap_or_default();
                            scripted = script(head);
                            if headed && names(head) {
                                formed(&mut opened, open)?;
                            }
                        }
                        if runs(&spelled) {
                            // A later line of a script's text that `executes` takes stands on
                            // the line on which the literal opens, where `launches` puts such a
                            // line where it takes one, with every start of that line of the text.
                            if scripted && lines.any(executes) {
                                formed(&mut opened, open)?;
                            } else {
                                // Every other form stands on each line of the source that
                                // holds a byte of this line of the text which the literal
                                // spells. Behind the first, a line of the source opens in
                                // the white space that the backslash ahead of it takes, and
                                // a line that holds nothing more, or only the backslash
                                // that carries the text on, holds no such byte.
                                let mut on = from + at;
                                for part in line.split_inclusive(|&byte| byte == b'\n') {
                                    let left = match on > from + at {
                                        true => part.trim_ascii_start(),
                                        false => part,
                                    };
                                    if !matches!(left, b"" | b"\\\n" | b"\\\r\n") {
                                        formed(&mut opened, lined(on))?;
                                    }
                                    on += part.len();
                                }
                            }
                        }
                    }
                    at += length;
                }
            }
            // The word that calls and the bytes behind it stand in the source as they are
            // read. A name that is no piece of the source stands in a comment.
            Piece::Word(word) => {
                let assigns = word.ends_with(b"env");
                let behind = &held[place(word) + word.len()..];
                let called = (assigns || word.ends_with(b"exec")).then_some(behind);
                let executable = called.and_then(|behind| executed(behind, assigns));
                let named = executable.is_some_and(|word| {
                    let name = word.rsplit(|&byte| byte == b'/').next();
                    let at = |offset: &(usize, Piece<'_>)| offset.0;
                    name.is_some_and(|name| pieces.binary_search_by_key(&place(name), at).is_ok())
                });
                if named {
                    formed(&mut opened, lined(*offset))?;
                }
            }
            Piece::Mark(_) => {}
        }
    }
    opened.sort_unstable();
    opened.dedup();
    let mut lines = Vec::new();
    for from in opened {
        let length = held[from..].iter().position(|&byte| byte == b'\n');
        let line = &held[from..from + length.unwrap_or(held.len() - from)];
        kept(&mut lines, line, &mut room)?;
    }
    Some(lines)
}

/// `forms` returns each line of the entry at `path` with the bytes `held` that [`invokes`]
/// takes, where the entry is a Rust source outside the rule's own two directories, and no line
/// for any other entry but a shell text in a file whose name ends in `.rs`, which
/// it tells by the file's first line and reads line by line as well: of such a file
/// it returns the lines that [`starts`] takes with those that [`invokes`] takes outside the
/// rule's own two directories, each once and in the file's order. It reads the source as
/// [`bounded`] does, behind an interpreter line
/// where one opens it. The lines are the source's starting lines with the precedence of the
/// class on a program's name set aside: a line that [`launches`] takes as well stands among
/// them, where [`bounded`] gives it as a finding of that class alone, and a line that
/// [`launches`] alone takes does not.
///
/// [`bounded`] asks it of each Rust source for the starting lines, and leaves out each line
/// that [`launches`] takes as well, which it knows by the address at which the line opens: a
/// line that `forms` returns is a whole line of `held`, at its place there.
///
/// The range check asks it as well, through `started_of` of `tree.rs`, of a file of a commit's
/// first parent in which the read found a line of the class, at the path of a row that the
/// commit's list gains. A line that both readings take then counts as a line the parent holds,
/// so its row enters where the commit takes the cause of the class's finding away and keeps the
/// line.
/// A shell text can hold a line of the class, on a line that the shell reads as a comment or
/// on one that [`starts`] takes, and each line that [`starts`] takes of it counts whether the
/// class takes it or not.
///
/// `None` stands for a source whose pieces or lists [`invokes`] does not hold within
/// [`SCRATCH`] bytes, and for a shell text whose list of lines takes more than that or is
/// refused its memory.
pub fn forms<'a>(path: &[u8], held: &'a [u8]) -> Option<Vec<&'a [u8]>> {
    let first = held.split(|&byte| byte == b'\n').next().unwrap_or_default();
    let (text, own) = (
        source(path) && shell(path, first),
        OWN.iter().any(|own| path.starts_with(own)),
    );
    if !source(path) || own && !text {
        return Some(Vec::new());
    }
    let behind = if interpreted(held) {
        &held[first.len()..]
    } else {
        held
    };
    let invoked = match own {
        true => Vec::new(),
        false => invokes(behind, SCRATCH)?,
    };
    if !text {
        return Some(invoked);
    }
    // Both lists stand in the file's order, and a line of `invokes` opens where a line of the
    // file opens, so one walk of the file's lines gives each line of either once.
    let (mut lines, mut room) = (Vec::new(), SCRATCH);
    let mut invoked = invoked.into_iter().peekable();
    for line in held.split(|&byte| byte == b'\n') {
        let formed = invoked.next_if(|taken| taken.as_ptr() == line.as_ptr());
        if formed.is_some() || starts(line) {
            kept(&mut lines, line, &mut room)?;
        }
    }
    Some(lines)
}

/// `copied` returns a copy of `bytes`, and [`Spent::Room`] where the allocator refuses the
/// copy's reservation.
pub fn copied(bytes: &[u8]) -> Result<Vec<u8>, Spent> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| Spent::Room)?;
    copy.extend_from_slice(bytes);
    Ok(copy)
}

/// `findings` reads the entry at `path`. `held` is the bytes of a regular file and `None` for a
/// link, a submodule and every other entry, which the rule reads by its path alone. It charges
/// the findings to no room and gives the cause where [`bounded`] gives one: a Rust source whose
/// pieces or lists it does not hold, and a shell text whose list of lines it does not hold,
/// have no list of findings, and no empty one.
pub fn findings(path: &[u8], held: Option<&[u8]>) -> Result<Vec<Finding>, Spent> {
    let mut room = u64::MAX;
    bounded(path, held, &mut room)
}

/// [`bounded`] charges [`ALLOCATION`] bytes for the allocator's record of one buffer.
/// [`bounded`] charges twice [`ALLOCATION`] per finding because `Finding::Starts` owns two buffers.
const ALLOCATION: usize = 32;

/// `interpreted` tells whether the Rust source `held` opens with an interpreter line as the
/// compiler tells one: behind a byte order mark or none the source opens with `#!`, and the
/// first byte behind that `#!` which is neither Rust's white space nor part of a comment that
/// is no doc comment is no `[`, which would open an inner attribute. The compiler reads past
/// the line's end for that byte, and so does this function. A line comment is a doc comment
/// where it opens with `//!`, or with `///` and no fourth `/`; a block comment is one where it
/// opens with `/*!`, or with `/**` and neither a third `*` nor a `/` behind it. A block comment
/// holds the comments nested in it, and one that never closes runs to the source's end.
fn interpreted(held: &[u8]) -> bool {
    let mark = 3 * usize::from(held.starts_with(b"\xef\xbb\xbf"));
    let Some(mut rest) = held[mark..].strip_prefix(b"#!") else {
        return false;
    };
    loop {
        rest = match rest {
            [b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r', behind @ ..] => behind,
            [b'/', b'/', b'!', ..] | [b'/', b'*', b'!', ..] => return true,
            [b'/', b'/', b'/', behind @ ..] if behind.first() != Some(&b'/') => return true,
            [b'/', b'*', b'*', behind @ ..] if !matches!(behind.first(), Some(b'*' | b'/')) => {
                return true;
            }
            [b'/', b'/', ..] => {
                let end = rest.iter().position(|&byte| byte == b'\n');
                &rest[end.unwrap_or(rest.len())..]
            }
            [b'/', b'*', ..] => {
                let (mut depth, mut end) = (1_usize, 2);
                while depth > 0 && end < rest.len() {
                    let (opens, closes) = (
                        rest[end..].starts_with(b"/*"),
                        rest[end..].starts_with(b"*/"),
                    );
                    depth = depth + usize::from(opens) - usize::from(closes);
                    end += if opens || closes { 2 } else { 1 };
                }
                &rest[end..]
            }
            _ if blank(rest) > 0 => &rest[blank(rest)..],
            _ => return rest.first() != Some(&b'['),
        };
    }
}

/// `bounded` returns the findings of the entry at `path` and charges each finding to `room`.
/// When `held` is `None`, only `Finding::Named` and `Finding::Shell` can match.
/// A charge is the size of a `Finding`, twice [`ALLOCATION`], and the bytes the finding copies.
/// The copied bytes are the path and, for `Finding::Starts` and `Finding::Launches`, the
/// matching line.
/// `bounded` returns [`Spent::Room`] at the first finding whose charge exceeds `room`, and at
/// the first finding for whose place among the findings, or for whose copy of the path or of
/// the line, the allocator refuses the reservation: a finding takes its place and its copies
/// ahead of its charge. It returns
/// [`Spent::Scratch`] for a Rust source whose pieces or lists [`launches`] or [`invokes`] does
/// not hold, and for a shell text whose list of lines [`forms`] does not hold. Of a Rust
/// source that opens with an interpreter line, by [`interpreted`], both read the bytes behind
/// that line, and the check of a file's first line reads the line.
/// A file whose name ends in `.rs` and whose first line is a shell's, by [`shell`], is a shell
/// text: [`starts`] reads it line by line, and the two read it as they read a Rust source. A
/// line that several of the three take is one finding: of the class of [`launches`] where that
/// takes the line, and else a starting line. A comment line of the shell that holds a form of
/// [`launches`] is a finding by that, and so is one that holds a form of [`invokes`] outside
/// the rule's own two directories, in which [`forms`] does not ask [`invokes`].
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
    // The shell finding takes its place among the findings behind a reservation that can
    // fail, ahead of its charge.
    let shelled =
        |mut found: Vec<Finding>, first: &[u8], room: &mut u64| -> Result<Vec<Finding>, Spent> {
            let places = usize::from(shell(path, first));
            found.try_reserve(places).map_err(|_| Spent::Room)?;
            found.extend(shells(path, first, room)?);
            Ok(found)
        };
    // A finding of a path takes its place among the findings and its copy of the path behind
    // reservations that can fail, and its charge comes last.
    let mut pathed =
        |found: &mut Vec<Finding>, class: fn(Vec<u8>) -> Finding| -> Result<(), Spent> {
            found.try_reserve(1).map_err(|_| Spent::Room)?;
            let place = copied(path)?;
            charged(path.len())?;
            found.push(class(place));
            Ok(())
        };
    let named = |ending: &&str| {
        let from = path.len().saturating_sub(ending.len());
        path[from..].eq_ignore_ascii_case(ending.as_bytes())
    };
    if ENDINGS.iter().any(named) {
        pathed(&mut found, Finding::Named)?;
    }
    let Some(held) = held else {
        return shelled(found, b"", room);
    };
    let mut lines = held.split(|&byte| byte == b'\n');
    let first = lines.next().unwrap_or_default();
    if names(first) {
        pathed(&mut found, Finding::Interpreter)?;
    }
    // A line of a file read whole can be as long as the file, so the finding's place and its
    // two copies stand behind reservations that can fail as well, and its charge comes last.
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
    // start nothing, so a Rust source is read by its own two readings alone. A file whose name
    // ends in `.rs` and whose first line is a shell's is a shell text: the two readings cut it
    // by Rust's comments and quotes, where a `/*`, a `//` or a quote mark of a shell line hides
    // what follows, so [`forms`] reads it line by line as well, as a file of any other name
    // with that first line is read. The compiler reads no token of an interpreter line, so such
    // a file can be a Rust source too, in which the line scan takes an attribute's line for a
    // comment: the two readings read it as they read each Rust source. The cost is a comment
    // line of the shell that holds a form of either reading, which is a finding.
    if source(path) {
        // The compiler reads no token of an interpreter line that opens a source, where a
        // quote or the opening of a comment would take the code below it, so [`launches`] is
        // handed the bytes behind that line, as [`forms`] hands them to [`invokes`]. The lines
        // of both stay lines of the source.
        let behind = if interpreted(held) {
            &held[first.len()..]
        } else {
            held
        };
        let launched = launches(behind, SCRATCH).ok_or(Spent::Scratch)?;
        for line in &launched {
            lined(&mut found, line, Finding::Launches)?;
        }
        // A line that names an interpreter as a program to start is a finding of that class
        // and no starting line, whichever other reading takes it, so no row of the port list
        // spares it. Both lists stand in the source's order.
        let classed = |line: &[u8]| {
            let place = |taken: &&[u8]| taken.as_ptr();
            launched.binary_search_by_key(&line.as_ptr(), place).is_ok()
        };
        for line in forms(path, held).ok_or(Spent::Scratch)? {
            if !classed(line) {
                lined(&mut found, line, Finding::Starts)?;
            }
        }
    } else if scanned(path, first) {
        let mut scalars = workflow(path).then(Scalars::default);
        for line in std::iter::once(first).chain(lines) {
            // The walk over a workflow's scalars takes each line, whatever `starts` says of it.
            let fed = scalars.as_mut().is_some_and(|scalars| scalars.fed(line));
            if fed || starts(line) {
                lined(&mut found, line, Finding::Starts)?;
            }
        }
    }
    shelled(found, first, room)
}

/// `shells` returns the `Finding::Shell` of the entry at `path` where [`shell`] takes it, by
/// its path or by `first`, a regular file's first line, and charges it to `room` as [`bounded`]
/// charges a finding. It gives [`Spent::Room`] where `room` does not hold the charge and, ahead
/// of the charge, where the allocator refuses the finding's place or the copy of its path, and
/// each leaves `room` as it was. It is all that the range check compares of an entry of a
/// commit's first parent: it reads no line behind the first and no Rust source.
pub fn shells(path: &[u8], first: &[u8], room: &mut u64) -> Result<Vec<Finding>, Spent> {
    if !shell(path, first) {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    found.try_reserve_exact(1).map_err(|_| Spent::Room)?;
    let place = copied(path)?;
    taken(path.len() + size_of::<Finding>() + 2 * ALLOCATION, room)?;
    found.push(Finding::Shell(place));
    Ok(found)
}

/// The most bytes of a path and of a line that a fault or a refusal shows, counted as
/// [`preview`] writes them. The tool escapes a whole refusal once more ahead of standard
/// error, which writes a character such as U+00A0 as its escape, so a refusal's path can take
/// up to three times as many bytes there.
pub const SHOWN: usize = 4096;

/// `preview` writes the start of `bytes` as one line of UTF-8, each byte sequence outside it as
/// U+FFFD and each control character as its escape: as many characters as
/// keep the text within `most` bytes, and behind a cut the count of the bytes it leaves out. It
/// holds no copy of `bytes`. A fault writes its path and its line through it, and so does a
/// refusal that names a path of the tree.
pub fn preview(bytes: &[u8], most: usize) -> String {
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

/// What one fault line is charged beside its bytes: the size of a `String` and [`ALLOCATION`]
/// for the allocator's record of its buffer.
pub const LINE: usize = size_of::<String>() + ALLOCATION;

/// `taken` takes `bytes` from `room`, the room of a tree's findings or of the fault lines that
/// one run holds, and gives [`Spent::Room`] where the room holds fewer.
pub fn taken(bytes: usize, room: &mut u64) -> Result<(), Spent> {
    let left = u64::try_from(bytes)
        .ok()
        .and_then(|bytes| room.checked_sub(bytes));
    *room = left.ok_or(Spent::Room)?;
    Ok(())
}

/// `faults` returns one line for each fault of the tree whose entries gave `found`, in the order
/// of the paths' bytes. `left` is the port list, [`super::left::LEFT`] for a tree of the
/// repository: a starting line passes where the list holds a row of its path and its bytes that
/// no other line of the file has taken, and each row that no line takes is a fault. A fault shows
/// its path and its line within [`SHOWN`] bytes each. `faults` charges the lines and the count of
/// the list's rows to no room, and gives [`Spent::Listed`] where the memory for that count is
/// refused: such a tree has no verdict, and no empty list stands for it.
pub fn faults(found: &[Finding], left: &[(&str, &str)]) -> Result<Vec<String>, Spent> {
    let (mut spare, mut room) = (usize::MAX, u64::MAX);
    faults_within(found, left, SHOWN, &mut spare, &mut room)
}

/// The most bytes that the lists read from port lists take for one tree the rule judges: the
/// rows of the tree's own list, the view and the count that its verdict makes of them and, under
/// a range, the rows of its first parent's list and the count made of them.
pub const LISTED: usize = 1 << 27;

/// `counted` returns each key of `keys` once, the keys ascending, with the count of the times it
/// stands among them. The list grows through [`kept`], which charges its slots to `spare` ahead
/// of each growth, and is sorted in place: a spent room or a refused reserve gives `None`.
pub fn counted<K: Ord>(
    keys: impl Iterator<Item = K>,
    spare: &mut usize,
) -> Option<Vec<(K, usize)>> {
    let mut counts = Vec::new();
    for key in keys {
        kept(&mut counts, (key, 1), spare)?;
    }
    counts.sort_unstable();
    counts.dedup_by(|next, first| {
        let same = next.0 == first.0;
        first.1 += usize::from(same);
        same
    });
    Some(counts)
}

/// `spared` takes one from the count that `counts`, a list of [`counted`], holds for `key`, and
/// tells whether that count held one.
pub fn spared<K: Ord>(counts: &mut [(K, usize)], key: &K) -> bool {
    let held = counts.binary_search_by(|(known, _)| known.cmp(key));
    held.is_ok_and(|at| {
        let free = counts[at].1 > 0;
        counts[at].1 -= usize::from(free);
        free
    })
}

/// `faults_within` is [`faults`] with `most` as the bytes of a path and of a line that a fault
/// shows, with `spare` as the room of the lists read from port lists and with `room` as the room
/// of the fault lines that the run holds. A longer path or
/// line is cut while it is written, with the count of the bytes left out behind it. Each line is
/// charged to `room` as it is written, its bytes and [`LINE`], and [`Spent::Room`] stands for the
/// lines of a tree that the room does not hold. The count of the rows of `left` is a list of
/// [`counted`], charged to `spare`, and [`Spent::Listed`] stands for a count that it does not
/// hold. The text of one fault, with its line cut at `most`, and then its path, cut at `most`
/// as well, are built ahead of their charge, so `most` bounds the part of a line or of a path
/// that is built uncharged at one time, beside the fault's fixed words and the count of the
/// bytes left out. It bounds no other memory: the list of the faults grows with their count.
/// The function takes `most` as its caller gives it, with no ceiling of its own.
pub fn faults_within(
    found: &[Finding],
    left: &[(&str, &str)],
    most: usize,
    spare: &mut usize,
    room: &mut u64,
) -> Result<Vec<String>, Spent> {
    let shown_line = |line: &[u8]| preview(line, most);
    let keys = left
        .iter()
        .map(|(path, line)| (path.as_bytes(), line.as_bytes()));
    let mut rows = counted(keys, spare).ok_or(Spent::Listed)?;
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
                match spared(&mut rows, &(path.as_slice(), line.as_slice())) {
                    true => continue,
                    false => (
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
        taken(fault.len() + LINE, room)?;
        lines.push((path.as_slice(), fault));
    }
    for ((path, line), free) in rows {
        for _ in 0..free {
            let fault = format!(
                "the port list names a line the file does not hold; remove its row from the \
                 list: {}",
                shown_line(line)
            );
            taken(fault.len() + LINE, room)?;
            lines.push((path, fault));
        }
    }
    lines.sort();
    // A line takes the place of the fault it is written from, so the room holds both.
    let written = |(path, fault): (&[u8], String)| {
        let path = preview(path, most);
        taken(path.len() + 2, room)?;
        Ok(format!("{path}: {fault}"))
    };
    lines.into_iter().map(written).collect()
}

/// The text that opens the port list in its source file.
const OPENS: &str = "pub const LEFT: &[(&str, &str)] = &[";

/// `stored` puts a copy of the row of `path` and `line` behind `rows` through [`kept`]. Each of
/// the row's two buffers is charged to `spare` with its bytes and [`ALLOCATION`] and reserved
/// ahead of the copy: a spent room or a refused reserve gives `None`.
fn stored(
    rows: &mut Vec<(String, String)>,
    path: &str,
    line: &str,
    spare: &mut usize,
) -> Option<()> {
    *spare = spare.checked_sub(path.len() + line.len() + 2 * ALLOCATION)?;
    let copied = |text: &str| {
        let mut held = String::new();
        held.try_reserve_exact(text.len()).ok()?;
        held.push_str(text);
        Some(held)
    };
    kept(rows, (copied(path)?, copied(line)?), spare)
}

/// `listed` reads the rows of the port list from `source`, the text of its source file: after
/// the one [`OPENS`], which opens a line, each row is `(`, the path between double quotes, a comma, the line
/// between `r#"` and `"#`, an optional comma and `)`, with white space between the pieces.
/// Commas separate rows. The final comma is optional. `];` ends the list. The parser accepts
/// only whitespace after `];`. It returns `None` for a
/// text of any other form, a path that holds a backslash or a line feed and a line that holds
/// a line feed among them. The rows are charged to `spare`, the room of the lists read from port
/// lists: each row's slot as [`kept`] asks for it and its two buffers as [`stored`] charges
/// them. [`Spent::Listed`] stands for the rows of a list that the room does not hold, and no
/// part of the list beside it.
pub fn listed(source: &str, spare: &mut usize) -> Option<Result<Vec<(String, String)>, Spent>> {
    let (ahead, mut rest) = source.split_once(OPENS)?;
    // The constant opens a line, so a comment that holds the same words opens no list.
    if rest.contains(OPENS) || !(ahead.is_empty() || ahead.ends_with('\n')) {
        return None;
    }
    let mut rows = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(behind) = rest.strip_prefix("];") {
            return behind.trim().is_empty().then_some(Ok(rows));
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
        if stored(&mut rows, path, line, spare).is_none() {
            return Some(Err(Spent::Listed));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Finding, Spent, bounded, forms, shells};
    use crate::heap::limited;

    /// `forms` gives, for a shell text in a file whose name ends in `.rs`, the lines that the
    /// line scan takes with the lines that the reading of a Rust source's forms takes, each
    /// once and in the file's order, and no line that the class on a program's name alone takes.
    /// `bounded` asks it for the starting lines of each Rust source, and the range check for
    /// those of a first parent's file. The lines are written by hand
    /// from the file: the attribute's line holds a start of the class alone, the second a form
    /// of a literal's text that the line scan does not take, the third the bare name, which no
    /// form takes, and the fourth both. A reading that gives no line for a shell text drops
    /// the three, one of the forms alone drops the third, and one that adds both lists gives
    /// the fourth twice. In one of the rule's own two directories, where no form is read, a
    /// shell text of the first three of those lines gives the third alone, the line of the
    /// line scan: a reading that asks the forms there gives the second as well. The fourth
    /// line behind a first line that is no shell's stands in a Rust source, and is the one
    /// line of the reading there. In the last text one line stands twice with the same bytes,
    /// in a block comment and in the code, and opens with `#`, so the second alone is a line of
    /// the reading of the forms. The line that `forms` returns opens at the second's place, by
    /// which `bounded` knows it as a line of the class. A reading that matches a line by its
    /// bytes gives the first.
    #[test]
    fn the_reading_of_a_first_parent_s_source_gives_the_lines_of_a_shell_text_once_each() {
        let classed: &[u8] =
            br##"#[cfg(unix)] fn run() { std::process::Command::new("python3"); }"##;
        let formed: &[u8] = br##"#[cfg(unix)] fn plant() { write("exec\tpython3 tool"); }"##;
        let (named, line): (&[u8], &[u8]) = (b"python3 tools/demo", b"exec python3 tool");
        let path = b"tools/exec.rs";
        let text = [&b"#!/bin/sh"[..], classed, formed, named, line, b""].join(&b"\n"[..]);
        assert_eq!(forms(path, &text), Some(vec![formed, named, line]));
        let own = b"crates/kestrike-tools/tests/no_python/shapes.rs";
        let text = [&b"#!/bin/sh"[..], classed, formed, named, b""].join(&b"\n"[..]);
        assert_eq!(forms(own, &text), Some(vec![named]));
        let held = |first: &[u8]| [first, b"\n", line, b"\n"].concat();
        assert_eq!(forms(path, &held(b"#!/bin/sh")), Some(vec![line]));
        assert_eq!(forms(path, &held(b"#!/usr/bin/env run")), Some(vec![line]));
        let both = br##"#[cfg(unix)] fn run() { Command::new("python3").arg("exec python3"); }"##;
        let text = [&b"#!/bin/sh\n/*"[..], both, b"*/", both].join(&b"\n"[..]);
        let second = text[text.len() - both.len()..].as_ptr();
        let opens = |lines: Vec<&[u8]>| lines.iter().map(|line| line.as_ptr()).collect();
        assert_eq!(forms(path, &text).map(opens), Some(vec![second]));
    }

    /// The place of an entry's shell finding among its findings, and the copy of the path of a
    /// finding of a path, stand behind reservations that can fail. A shell file of 128 lines
    /// that each start an interpreter gives 128 findings of a line, which fill the 128 places
    /// of the list, so the shell finding asks for the list's growth to 256 places. The limit
    /// refuses a request above the bytes of 128 places, so it refuses that growth alone: each
    /// copy of the path and of a line is shorter, and the file of 127 such lines gives its 128
    /// findings under the same limit. The entry ends with the cause of a spent room, and the
    /// room holds the charges of the 128 findings of a line and none for the shell finding: a
    /// charge is the size of a finding, 32 bytes for the allocator's record of each of its two
    /// buffers, and the bytes it copies. A path longer than the limit ends an entry whose name
    /// is a Python file's, one whose name is a shell file's, and one whose first line names an
    /// interpreter, the same way, with no charge, and a shell file's path as long as the limit
    /// is its finding. The range check asks `shells` alone for a shell finding, and a limit of
    /// one byte less than a finding refuses the finding's place there, with no charge. A reading
    /// that extends the list by the shell finding, or copies such a path, with no reservation
    /// ends the test executable at the refused request.
    #[test]
    fn a_refused_place_of_a_shell_finding_and_a_refused_copy_of_a_path_are_a_spent_room() {
        let limit = 128 * size_of::<Finding>();
        let read = |path: &[u8], held: Option<&[u8]>| {
            let mut room = u64::MAX;
            let found = limited(limit, || bounded(path, held, &mut room));
            (found.map(|found| found.len()), u64::MAX - room)
        };
        let (path, line) = (b"tools/run.sh", b"python3 tool");
        let lines = |count: usize| [line.as_slice(), b"\n"].concat().repeat(count);
        let record = size_of::<Finding>() + 2 * 32;
        let charge = (record + path.len() + line.len()) as u64;
        let shell = (record + path.len()) as u64;
        assert_eq!(
            read(path, Some(&lines(127))),
            (Ok(128), 127 * charge + shell)
        );
        assert_eq!(
            read(path, Some(&lines(128))),
            (Err(Spent::Room), 128 * charge)
        );
        let long = [vec![b'a'; limit], b".py".to_vec()].concat();
        assert_eq!(read(&long, None), (Err(Spent::Room), 0));
        let script = b"#!/usr/bin/python3\n";
        assert_eq!(
            read(&long[..limit + 1], Some(script)),
            (Err(Spent::Room), 0)
        );
        let long = [vec![b'a'; limit], b".sh".to_vec()].concat();
        assert_eq!(read(&long, None), (Err(Spent::Room), 0));
        assert_eq!(read(&long[3..], None), (Ok(1), (record + limit) as u64));
        let mut room = u64::MAX;
        let refused = limited(size_of::<Finding>() - 1, || shells(path, b"", &mut room));
        assert_eq!((refused, room), (Err(Spent::Room), u64::MAX));
    }

    /// The copy of a finding's line stands behind a reservation that can fail, and a line
    /// whose copy the memory grants is a finding whatever its length. The file is one starting
    /// line of 4,104 bytes. Under a limit of one byte less than the line the copy is the one
    /// request of the thread that the limit refuses: the entry ends with the cause of a spent
    /// room, and the room holds what it held. With no limit the same entry gives the line, and
    /// the room holds its charge: the size of a finding, 32 bytes for the allocator's record
    /// of each of its two buffers, and the bytes of the path and of the line. A reading that
    /// copies the line by an allocation that aborts ends the test executable at the refused
    /// request.
    #[test]
    fn a_refused_copy_of_a_line_is_a_spent_room_and_a_granted_one_is_the_line_s_finding() {
        let path = b"scripts/run";
        let line = [b"python3 ".as_slice(), &[b'x'; 4096]].concat();
        let mut room = u64::MAX;
        let refused = limited(line.len() - 1, || bounded(path, Some(&line), &mut room));
        assert_eq!((refused, room), (Err(Spent::Room), u64::MAX));
        let granted = bounded(path, Some(&line), &mut room);
        let charge = (size_of::<Finding>() + 2 * 32 + path.len() + line.len()) as u64;
        assert_eq!(
            (granted, u64::MAX - room),
            (Ok(vec![Finding::Starts(path.to_vec(), line)]), charge)
        );
    }

    /// The list of a shell text's starting lines stands behind reservations that can fail, and
    /// a shell text whose list the memory refuses has no findings: the entry ends with the
    /// cause of a source that the rule does not hold, and no line of it passes. Below its first
    /// line the file opens a block comment that never closes, so the two readings of a Rust
    /// source cut no code of it, and each line below is one that the line scan takes. `forms`
    /// asks for 32 slots of a line and then for as many more as its list holds, so the 65th
    /// line asks for the list's growth to 128 slots, the one request above the limit of one
    /// byte less. Under the same limit the file of 31 such lines gives its 32 findings, the
    /// shell finding among them, whose 32 places are a smaller request. A reading that takes a
    /// refused list for an empty one gives the shell finding alone for the 65 lines. One that
    /// puts each line among the findings as it reads it, or that keeps the lines ahead of the
    /// refused request, ends with the cause of a spent room, at the 64 places that the 33rd
    /// finding asks for.
    #[test]
    fn a_refused_list_of_a_shell_text_s_lines_is_a_source_the_rule_does_not_hold() {
        let path = b"tools/run.rs";
        let text =
            |lines: usize| [&b"#!/bin/sh\n/*\n"[..], &b"python3 tool\n".repeat(lines)].concat();
        let read = |held: &[u8]| {
            let found = || bounded(path, Some(held), &mut { u64::MAX });
            limited(128 * size_of::<&[u8]>() - 1, found).map(|found| found.len())
        };
        assert_eq!(read(&text(31)), Ok(32));
        assert_eq!(read(&text(65)), Err(Spent::Scratch));
    }
}
