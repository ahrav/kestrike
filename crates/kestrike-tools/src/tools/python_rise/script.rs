//! [`faults`] judges one changed file that is no `.py` file by what [`kind`] reads of it at the
//! commit and at the commit's first parent.

/// What the rule reads of one file at one commit. The default is a path that holds no file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    /// The path ends in `.sh`, or the first line is a script's and a piece of it, cut at white
    /// space, `/`, `=` and quote marks, ends in `sh`.
    pub shell: bool,
    /// The first line is a script's and contains `python` in any ASCII case.
    pub python: bool,
    /// The count of lines that [`starts`] takes, in a file whose path ends in `.sh`, whose path
    /// stands under `.github/` and ends in `.yml` or `.yaml`, or whose first line is a
    /// script's; 0 in every other file.
    pub starts: u64,
}

/// `script` returns the bytes after `#!` of the first line `first` where a word follows `#!`
/// and does not begin with `[`, as a Rust attribute does.
fn script(first: &[u8]) -> Option<&[u8]> {
    let rest = first.strip_prefix(b"#!")?;
    let word = rest.trim_ascii_start();
    (!word.is_empty() && !word.starts_with(b"[")).then_some(rest)
}

/// `starts` tells whether `line` starts a Python interpreter by the tool's one pattern: the line
/// is no comment, its first byte that is no space or tab being other than `#`, and it holds
/// `python`, alone or followed by digits and dots, as a whole word. A word ends at the line's
/// end and at each byte other than an ASCII letter, a digit, `_` and `-`. To its left a `.`
/// continues it as well, and a `-` continues it only behind a letter, a digit or `_`, so
/// `setup-python` holds no such word and `${PYTHON:-python3}` holds one.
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
        let end = rest.iter().take_while(version).count();
        let joined = match &line[..at] {
            [.., before, b'-'] => name(before),
            [.., before] => name(before) || *before == b'.',
            [] => false,
        };
        let goes_on = |byte: &u8| name(byte) || *byte == b'-';
        !joined && !rest.get(end).is_some_and(goes_on)
    })
}

/// `kind` reads the file at `path` whose bytes are `held`, or `None` for an entry that is no
/// regular file, which it reads by its path alone.
pub fn kind(path: &[u8], held: Option<&[u8]>) -> Kind {
    let mut lines = held.unwrap_or_default().split(|&byte| byte == b'\n');
    let first = lines.next().unwrap_or_default();
    let script = script(first);
    let workflow =
        path.starts_with(b".github/") && (path.ends_with(b".yml") || path.ends_with(b".yaml"));
    let counted = path.ends_with(b".sh") || workflow || script.is_some();
    let count = std::iter::once(first)
        .chain(lines)
        .filter(|line| counted && starts(line));
    let cut = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'=' | b'\'' | b'"');
    let shell = |line: &[u8]| line.split(cut).any(|piece| piece.ends_with(b"sh"));
    let letters = |held: &[u8]| held.eq_ignore_ascii_case(b"python");
    Kind {
        shell: path.ends_with(b".sh") || script.is_some_and(shell),
        python: script.is_some_and(|line| line.windows(6).any(letters)),
        starts: u64::try_from(count.count()).unwrap_or(u64::MAX),
    }
}

/// The fault of a first line that newly names a Python interpreter.
pub const NAMES_PYTHON: &str = "the commit gives the file a first line that names a Python \
                                interpreter, which no exception admits";

/// `faults` returns each fault of a file that is `new` at the commit and `old` at the commit's
/// first parent: [`NAMES_PYTHON`] for a first line that newly names a Python interpreter, and
/// for a path that is not `named`, a file that is newly a shell file and a higher count of
/// lines that start a Python interpreter.
pub fn faults(new: Kind, old: Kind, named: bool) -> Vec<String> {
    let mut found = Vec::new();
    if new.python && !old.python {
        found.push(NAMES_PYTHON.to_owned());
    }
    if new.shell && !old.shell && !named {
        found.push("the commit adds a shell file".to_owned());
    }
    if new.starts > old.starts && !named {
        found.push(format!(
            "the commit raises the lines that start a Python interpreter from {} to {}",
            old.starts, new.starts
        ));
    }
    found
}
