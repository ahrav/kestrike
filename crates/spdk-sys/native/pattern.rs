/// The most bytes [`read_text`] takes from one source.
pub const LIMIT: u64 = 256 << 20;

/// The most nested groups [`Pattern::compile`] reads. `re.compile` under Python 3.9's default
/// recursion limit of 1,000 frames ends in a `RecursionError` at 495 or 496 nested groups, by
/// the pattern's shape, so 128 keeps every compiled pattern below that depth.
const GROUPS: usize = 128;

enum Node {
    Char(char),
    /// `.`: any character but a line feed.
    Any,
    /// `.*`: a run of characters without a line feed.
    AnyRun,
    Group(std::vec::Vec<std::vec::Vec<Node>>),
}

/// A pattern of literals, `.` alone and under `*`, `|` and groups, with an optional leading `^`
/// and trailing `$`. Every match spans the whole name, regardless of the anchors.
pub struct Pattern {
    states: std::vec::Vec<State>,
    start: usize,
}

enum State {
    Char(char, usize),
    Any(usize),
    Split(std::vec::Vec<usize>),
    Match,
}

impl Pattern {
    /// On error, returns the reason and the character offset where reading stopped.
    pub fn compile(text: &str) -> Result<Pattern, std::string::String> {
        let chars: std::vec::Vec<char> = text.chars().collect();
        let start = usize::from(chars.first() == Some(&'^'));
        let mut end = chars.len();
        if end > start && chars[end - 1] == '$' {
            end -= 1;
        }
        let refused = |what: &str, at: usize| {
            std::format!("cannot read the pattern {text}: {what} at character {at}")
        };
        // The open groups, outermost first; a group's last branch is the one that grows.
        let mut open = std::vec![std::vec![std::vec::Vec::new()]];
        for (at, &c) in chars.iter().enumerate().take(end).skip(start) {
            let depth = open.len();
            let group = open.last_mut().expect("the outermost group stays open");
            let branch = group.last_mut().expect("a group holds a branch");
            match c {
                // `depth` counts the outermost branches as 1, so `depth - 1` groups are open.
                '(' if depth > GROUPS => {
                    let what = std::format!("groups that nest deeper than {GROUPS}");
                    return Err(refused(&what, at));
                }
                '(' => open.push(std::vec![std::vec::Vec::new()]),
                ')' if depth > 1 => {
                    let closed = open.pop().expect("an inner group is open");
                    let outer = open.last_mut().expect("the outermost group stays open");
                    let branch = outer.last_mut().expect("a group holds a branch");
                    branch.push(Node::Group(closed));
                }
                ')' => return Err(refused("a ')' that closes no group", at)),
                '|' => group.push(std::vec::Vec::new()),
                '.' => branch.push(Node::Any),
                '*' if matches!(branch.last(), Some(Node::Any)) => {
                    branch.pop();
                    branch.push(Node::AnyRun);
                }
                '*' => return Err(refused("a '*' behind another construct than '.'", at)),
                '+' | '?' | '{' | '}' | '[' | ']' | '\\' | '^' | '$' => {
                    return Err(refused(&std::format!("'{c}'"), at));
                }
                _ => branch.push(Node::Char(c)),
            }
        }
        if open.len() > 1 {
            return Err(refused("a group that is not closed", end));
        }
        let branches = open.pop().expect("the outermost group stays open");
        let mut states = std::vec![State::Match];
        let start = linked(&branches, 0, &mut states);
        Ok(Pattern { states, start })
    }

    pub fn full_match(&self, name: &str) -> bool {
        let (mut live, mut next) = (std::vec::Vec::new(), std::vec::Vec::new());
        let mut seen = std::vec![false; self.states.len()];
        self.reach(self.start, &mut seen, &mut live);
        for c in name.chars() {
            seen.fill(false);
            next.clear();
            for &state in &live {
                match self.states[state] {
                    State::Char(want, to) if want == c => self.reach(to, &mut seen, &mut next),
                    State::Any(to) if c != '\n' => self.reach(to, &mut seen, &mut next),
                    _ => {}
                }
            }
            std::mem::swap(&mut live, &mut next);
            if live.is_empty() {
                return false;
            }
        }
        live.iter()
            .any(|&state| matches!(self.states[state], State::Match))
    }

    fn reach(&self, from: usize, seen: &mut [bool], live: &mut std::vec::Vec<usize>) {
        let mut pending = std::vec![from];
        while let Some(state) = pending.pop() {
            if !std::mem::replace(&mut seen[state], true) {
                match &self.states[state] {
                    State::Split(targets) => pending.extend(targets),
                    _ => live.push(state),
                }
            }
        }
    }
}

fn linked(
    branches: &[std::vec::Vec<Node>],
    next: usize,
    states: &mut std::vec::Vec<State>,
) -> usize {
    let mut starts = std::vec::Vec::new();
    for branch in branches {
        let mut at = next;
        for node in branch.iter().rev() {
            let state = match node {
                Node::Char(c) => State::Char(*c, at),
                Node::Any => State::Any(at),
                Node::AnyRun => {
                    states.push(State::Any(states.len() + 1));
                    State::Split(std::vec![states.len() - 1, at])
                }
                Node::Group(inner) => {
                    at = linked(inner, at, states);
                    continue;
                }
            };
            states.push(state);
            at = states.len() - 1;
        }
        starts.push(at);
    }
    states.push(State::Split(starts));
    states.len() - 1
}

pub fn word_len(text: &str) -> usize {
    text.bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count()
}

pub fn outside(text: &str) -> bool {
    text.starts_with(|c: char| !c.is_ascii() && !is_space(c))
}

pub fn continued(file: &std::ffi::OsStr, index: usize) -> std::string::String {
    let (file, line) = (shown(file), index + 1);
    std::format!("{file}: line {line}: a name or a number continues outside ASCII")
}

/// Returns true for the 29 characters Python's `str.isspace` classifies as white space.
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | '\x1c'..=' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// Returns an error if `source` exceeds `limit` bytes or holds invalid UTF-8, and converts each
/// `\r\n` and each remaining `\r` to `\n`. The error is the reason alone, for a line that names
/// the source.
pub fn read_text(
    source: impl std::io::Read,
    limit: u64,
) -> Result<std::string::String, std::string::String> {
    let mut bytes = std::vec::Vec::new();
    let mut bounded = std::io::Read::take(source, limit.saturating_add(1));
    std::io::Read::read_to_end(&mut bounded, &mut bytes)
        .map_err(|error| std::string::ToString::to_string(&error))?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > limit) {
        return Err(std::format!("it holds more than {limit} bytes"));
    }
    let text = std::string::String::from_utf8(bytes).map_err(|error| {
        let valid = error.utf8_error().valid_up_to();
        std::format!("its bytes from offset {valid} on are not UTF-8")
    })?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Creates or truncates `path` and runs `write` on a buffered writer of the file, then flushes
/// the buffer and calls `sync_all` if the file is regular. `written` propagates the first error,
/// except a `sync_all` error of the kinds `InvalidInput` and `Unsupported`, which a file
/// without a sync operation returns. Dropping the file closes it on both success and error.
pub fn written(
    path: &std::path::Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    write(&mut out)?;
    let file = out
        .into_inner()
        .map_err(std::io::IntoInnerError::into_error)?;
    if file.metadata()?.is_file() {
        let no_sync = [
            std::io::ErrorKind::InvalidInput,
            std::io::ErrorKind::Unsupported,
        ];
        match file.sync_all() {
            Err(error) if !no_sync.contains(&error.kind()) => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Keeps valid UTF-8 and formats each invalid byte as `\udcXX` in lowercase hex, the form Python
/// under a UTF-8 locale gives such a byte of an argument on its standard error.
pub fn shown(arg: &std::ffi::OsStr) -> std::string::String {
    use std::os::unix::ffi::OsStrExt;
    let mut text = std::string::String::new();
    for chunk in arg.as_bytes().utf8_chunks() {
        text.push_str(chunk.valid());
        for byte in chunk.invalid() {
            text.push_str(&std::format!("\\udc{byte:02x}"));
        }
    }
    text
}
