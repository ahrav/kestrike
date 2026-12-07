/// The most bytes [`read_text`] takes from one source.
pub const LIMIT: u64 = 256 << 20;

/// The count of nested groups at which [`Pattern::compile`] refuses a pattern: the first depth at
/// which `re.compile` under Python 3.9's default recursion limit of 1,000 frames ends in a
/// `RecursionError`.
const GROUPS: usize = 496;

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
    branches: std::vec::Vec<std::vec::Vec<Node>>,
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
                '(' if depth >= GROUPS => {
                    return Err(refused(&std::format!("groups that nest {GROUPS} deep"), at));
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
        Ok(Pattern { branches })
    }

    pub fn full_match(&self, name: &str) -> bool {
        let text: std::vec::Vec<char> = name.chars().collect();
        let mut starts = std::vec![false; text.len() + 1];
        starts[0] = true;
        branches_end(&self.branches, &text, &starts)[text.len()]
    }
}

/// Marks each position of `text` where one of `branches` ends, from a start that `at` marks.
fn branches_end(
    branches: &[std::vec::Vec<Node>],
    text: &[char],
    at: &[bool],
) -> std::vec::Vec<bool> {
    let mut ends = std::vec![false; at.len()];
    for branch in branches {
        let mut reached = at.to_vec();
        for node in branch {
            reached = node_end(node, text, &reached);
        }
        for (end, reached) in ends.iter_mut().zip(reached) {
            *end |= reached;
        }
    }
    ends
}

fn node_end(node: &Node, text: &[char], at: &[bool]) -> std::vec::Vec<bool> {
    let mut next = std::vec![false; at.len()];
    match node {
        Node::Char(c) => {
            for (i, &ch) in text.iter().enumerate() {
                next[i + 1] = at[i] && ch == *c;
            }
        }
        Node::Any => {
            for (i, &ch) in text.iter().enumerate() {
                next[i + 1] = at[i] && ch != '\n';
            }
        }
        Node::AnyRun => {
            let mut running = false;
            for (i, slot) in next.iter_mut().enumerate() {
                running |= at[i];
                *slot = running;
                if text.get(i) == Some(&'\n') {
                    running = false;
                }
            }
        }
        Node::Group(branches) => next = branches_end(branches, text, at),
    }
    next
}

pub fn word_len(text: &str) -> usize {
    text.bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count()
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
    source
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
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

/// Creates or truncates `path`, writes `bytes`, then calls `sync_all` if the file is regular and
/// returns its error as the write's; the file closes afterward on drop.
pub fn written(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    std::io::Write::write_all(&mut file, bytes)?;
    if file.metadata()?.is_file() {
        file.sync_all()?;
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
