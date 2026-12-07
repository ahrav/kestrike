//! [`faults`] judges one changed file that is no `.py` file by what [`kind`] reads of it at the
//! commit and at the commit's first parent.

/// The names by which a first line names a shell.
const SHELLS: [&[u8]; 10] = [
    b"sh", b"bash", b"dash", b"ash", b"zsh", b"ksh", b"mksh", b"csh", b"tcsh", b"fish",
];

/// What the rule reads of one file at one commit. The default is a path that holds no file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    /// The path ends in `.sh`, or the first line opens with `#!` and starts a shell.
    pub shell: bool,
    /// The first line starts with `#!` and contains `python` in any ASCII case, except when the
    /// first word after `#!` begins with `[`.
    pub python: bool,
    /// The count of lines that [`starts`] takes, in a file whose path ends in `.sh`, whose path
    /// stands under `.github/` and ends in `.yml` or `.yaml`, or whose first line opens with
    /// `#!` and starts a program; 0 in every other file.
    pub starts: u64,
}

/// `python` tells whether the first line `first` starts with `#!` and contains `python` in any
/// ASCII case. It searches all bytes after `#!`, the first word included, and rejects a first
/// word beginning with `[`, as a Rust attribute has.
fn python(first: &[u8]) -> bool {
    let letters = |held: &[u8]| held.eq_ignore_ascii_case(b"python");
    let rest = first.strip_prefix(b"#!").unwrap_or_default();
    !rest.trim_ascii_start().starts_with(b"[") && rest.windows(6).any(letters)
}

/// `interpreter` returns the name of the program that the first line `first` starts: the last
/// component of the first word behind `#!`, and behind `env` that of the first later word that
/// is no option, no option's operand and no assignment. The options `-u`, `-C`, `-P`, `--unset`
/// and `--chdir` consume the next word. `interpreter` reads text joined to `-S` or to
/// `--split-string=` as a word of its own, so `-Spython3` names `python3` and `-SFOO=bar` is an
/// assignment. From that option on it strips one pair of matching quotes around a word, so
/// `-S 'bash'` names `bash`. A first line with no word behind `#!`, or whose first word opens
/// with `[` as a Rust attribute does, starts no program.
fn interpreter(first: &[u8]) -> Option<&[u8]> {
    let words = first.strip_prefix(b"#!")?.split(u8::is_ascii_whitespace);
    let mut words = words.filter(|word| !word.is_empty()).peekable();
    if words.peek()?.starts_with(b"[") {
        return None;
    }
    fn last(word: &[u8]) -> Option<&[u8]> {
        word.rsplit(|&byte| byte == b'/').next()
    }
    let program = words.next().and_then(last)?;
    if program != b"env" {
        return Some(program);
    }
    let mut split = false;
    let mut words = words.filter_map(|word| {
        let text = match word {
            [b'-', b'S', text @ ..] => Some(text),
            _ => word.strip_prefix(b"--split-string="),
        };
        split |= text.is_some();
        let word = match text.unwrap_or(word) {
            [b'\'', inner @ .., b'\''] | [b'"', inner @ .., b'"'] if split => inner,
            word => word,
        };
        (!word.is_empty()).then_some(word)
    });
    while let Some(word) = words.next() {
        match word {
            b"-u" | b"-C" | b"-P" | b"--unset" | b"--chdir" => drop(words.next()),
            _ if word.starts_with(b"-") || word.contains(&b'=') => {}
            _ => return last(word),
        }
    }
    None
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
    let name = interpreter(first);
    let workflow =
        path.starts_with(b".github/") && (path.ends_with(b".yml") || path.ends_with(b".yaml"));
    let counted = path.ends_with(b".sh") || workflow || name.is_some();
    let count = std::iter::once(first)
        .chain(lines)
        .filter(|line| counted && starts(line));
    Kind {
        shell: path.ends_with(b".sh") || name.is_some_and(|name| SHELLS.contains(&name)),
        python: python(first),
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
