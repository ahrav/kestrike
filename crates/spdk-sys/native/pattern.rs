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

/// A compiled state; a `usize` is an index into [`Pattern`]'s `states`. State 0 is `Match`.
/// `linked` pushes the states of a branch from its last node to its first, so each state's
/// target stands below it, except the `Any` of a `.*`, whose target is the `Split` pushed
/// directly above it.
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
            let text = one_line(text);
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
        let (mut live, mut next, mut pending) = (
            std::vec::Vec::new(),
            std::vec::Vec::new(),
            std::vec::Vec::new(),
        );
        // `seen[state]` holds the last step that reached `state`: step 1 is the start, and step
        // `i + 2` is the character at index `i`, so each step tests only the states it reaches.
        let mut seen = std::vec![0; self.states.len()];
        self.reach(self.start, 1, &mut seen, &mut pending, &mut live);
        for (step, c) in (2..).zip(name.chars()) {
            next.clear();
            for &state in &live {
                match self.states[state] {
                    State::Char(want, to) if want == c => {
                        self.reach(to, step, &mut seen, &mut pending, &mut next);
                    }
                    State::Any(to) if c != '\n' => {
                        self.reach(to, step, &mut seen, &mut pending, &mut next);
                    }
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

    /// Adds to `live` each state other than a split that `from` reaches through splits and that
    /// `step` has not reached yet. `pending` is empty on entry and on return.
    fn reach(
        &self,
        from: usize,
        step: usize,
        seen: &mut [usize],
        pending: &mut std::vec::Vec<usize>,
        live: &mut std::vec::Vec<usize>,
    ) {
        pending.push(from);
        while let Some(state) = pending.pop() {
            if std::mem::replace(&mut seen[state], step) != step {
                match &self.states[state] {
                    State::Split(targets) => pending.extend(targets),
                    _ => live.push(state),
                }
            }
        }
    }
}

/// Pushes the states of `branches`, each ending at state `next`, and returns the index of the
/// `Split` that starts them.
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

/// Returns the byte length of the longest prefix of `text` that holds ASCII letters, digits, `_`
/// and characters above `0x7f` for which `is_space` is false.
pub fn name_len(text: &str) -> usize {
    let mut len = word_len(text);
    while outside(&text[len..]) {
        let joined = text[len..].chars().next().map_or(0, char::len_utf8);
        len += joined + word_len(&text[len + joined..]);
    }
    len
}

/// Returns the 0-based line index of `part` in `text`; `part` must be a slice of `text`.
pub fn line_of(text: &str, part: &str) -> usize {
    let at = part.as_ptr().addr() - text.as_ptr().addr();
    text[..at].matches('\n').count()
}

pub fn continued(file: &std::ffi::OsStr, index: usize) -> std::string::String {
    let (file, line) = (one_line(&shown(file)), index + 1);
    std::format!("{file}: line {line}: a name or a number continues outside ASCII")
}

/// Writes each line feed of `text` as `\n` and each carriage return as `\r`, so a message that
/// shows an argument stays on one line.
pub fn one_line(text: &str) -> std::string::String {
    text.replace('\n', "\\n").replace('\r', "\\r")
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

/// Returns the read's error if reading `source` fails, [`over`] of `limit` if `source` holds more
/// than `limit` bytes, and the result of [`decoded`] on its bytes otherwise. Each error is the
/// reason alone, for a line that names the source.
pub fn read_text(
    source: impl std::io::Read,
    limit: u64,
) -> Result<std::string::String, std::string::String> {
    let mut bytes = std::vec::Vec::new();
    let mut bounded = std::io::Read::take(source, limit.saturating_add(1));
    std::io::Read::read_to_end(&mut bounded, &mut bytes)
        .map_err(|error| std::string::ToString::to_string(&error))?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > limit) {
        return Err(over(limit));
    }
    decoded(bytes)
}

/// The reason a source of more than `limit` bytes has no text.
pub fn over(limit: u64) -> std::string::String {
    std::format!("it holds more than {limit} bytes")
}

/// Returns an error if `bytes` holds invalid UTF-8, and converts each `\r\n` and each remaining
/// `\r` to `\n`. Doubling the read buffer can leave spare capacity, and `String::from_utf8`
/// keeps that capacity, so `decoded` first asks the allocator to reduce `bytes.capacity()` to
/// `bytes.len()`; `String::from_utf8` then validates the bytes in the allocation `bytes`
/// owns. If the text contains no `\r`, `decoded` returns it in that allocation. Each of the two
/// conversions of a text with a `\r` allocates a text of its own.
pub fn decoded(mut bytes: std::vec::Vec<u8>) -> Result<std::string::String, std::string::String> {
    bytes.shrink_to_fit();
    let text = std::string::String::from_utf8(bytes).map_err(|error| {
        let valid = error.utf8_error().valid_up_to();
        std::format!("its bytes from offset {valid} on are not UTF-8")
    })?;
    if !text.contains('\r') {
        return Ok(text);
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Returns the result of [`read_text`] on `file`, or the error of [`closed`], which runs on
/// `file` whether the read failed or not.
pub fn read_closed(
    mut file: std::fs::File,
    limit: u64,
) -> Result<std::string::String, std::string::String> {
    let text = read_text(&mut file, limit);
    closed(file)
        .map_err(|error| std::string::ToString::to_string(&error))
        .and(text)
}

/// Creates or truncates `path`, runs `write` on a buffered writer of the file, flushes the buffer
/// and closes the file with [`closed`]. `written` returns the first error, and drops the buffered
/// bytes unwritten after it.
pub fn written(
    path: &std::path::Path,
    write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    if let Err(error) = write(&mut out) {
        drop(out.into_parts());
        return Err(error);
    }
    let file = out.into_inner().map_err(|error| {
        let (error, out) = error.into_parts();
        drop(out.into_parts());
        error
    })?;
    closed(file)
}

/// `closed` calls `close` once and returns any error it reports. Linux releases the descriptor
/// even when `close` reports `EINTR`.
pub fn closed(file: std::fs::File) -> std::io::Result<()> {
    unsafe extern "C" {
        fn close(fd: std::ffi::c_int) -> std::ffi::c_int;
    }
    let fd = std::os::fd::IntoRawFd::into_raw_fd(file);
    // SAFETY: `into_raw_fd` gave up ownership of the open descriptor `fd`, so no `File` or
    // other owner closes it again, and `close` runs on it once.
    if unsafe { close(fd) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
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
