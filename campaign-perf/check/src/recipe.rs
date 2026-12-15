//! [`SECTION`] identifies the recipe section containing the measure build line.

pub(crate) const SECTION: &str = "## A later build of the kind";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub(crate) name: String,
    pub(crate) value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The count of headings [`SECTION`] where the recipe holds none or several.
    Section(usize),
    /// The count of measure build lines where the section holds none or several.
    Lines(usize),
    /// If an assignment value is empty or contains a character outside `[A-Za-z0-9.,:/+_-]`,
    /// `Value` carries the 1-based recipe line number where the measure build line begins.
    Value(usize),
    /// The 1-based recipe line where the measure build line begins, when its Cargo arguments differ
    /// from [`ARGUMENTS`].
    Arguments(usize),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Section(count) => {
                write!(f, "holds the heading {SECTION:?} {count} times, not once")
            }
            Self::Lines(count) => write!(
                f,
                "holds {count} measure build lines in its section {SECTION:?}, not one"
            ),
            Self::Value(line) => write!(
                f,
                "line {line}: the measure build line assigns an empty value or one with a character outside A-Z a-z 0-9 . , : / + _ -"
            ),
            Self::Arguments(line) => write!(
                f,
                "line {line}: the measure build line runs other arguments than `cargo test [-v] {}`",
                ARGUMENTS.join(" ")
            ),
        }
    }
}

/// Returns the assignments of the section's one measure build line, in their order on the line.
pub(crate) fn measure_assignments(text: &str) -> Result<Vec<Assignment>, Refusal> {
    let lines: Vec<&str> = text.lines().collect();
    let headings: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at] == SECTION)
        .collect();
    let [heading] = headings.as_slice() else {
        return Err(Refusal::Section(headings.len()));
    };
    let end = (heading + 1..lines.len())
        .find(|&at| lines[at].starts_with("## "))
        .unwrap_or(lines.len());
    let mut found = Vec::new();
    let mut fenced = false;
    let mut at = heading + 1;
    while at < end {
        let opening = at;
        if lines[at].trim_start().starts_with("```") {
            fenced = !fenced;
            at += 1;
            continue;
        }
        let mut logical = String::new();
        while let Some(body) = lines[at]
            .strip_suffix('\\')
            .filter(|_| fenced && at + 1 < end && !lines[at + 1].trim_start().starts_with("```"))
        {
            logical.push_str(body);
            at += 1;
        }
        logical.push_str(lines[at]);
        at += 1;
        if fenced && let Some((assignments, exact)) = measure_line(&logical) {
            let owned: Vec<String> = assignments.into_iter().map(str::to_owned).collect();
            found.push((opening + 1, owned, exact));
        }
    }
    match found.as_slice() {
        [(line, _, false)] => Err(Refusal::Arguments(*line)),
        [(line, assignments, true)] => assignments
            .iter()
            .map(|token| assignment(token).ok_or(Refusal::Value(*line)))
            .collect(),
        _ => Err(Refusal::Lines(found.len())),
    }
}

const ARGUMENTS: [&str; 6] = [
    "--locked",
    "-p",
    "kestrike",
    "--lib",
    "--release",
    "--no-run",
];

/// Returns the assignment tokens of `logical` where it is a measure build line, and whether its Cargo
/// arguments are [`ARGUMENTS`] exactly.
fn measure_line(logical: &str) -> Option<(Vec<&str>, bool)> {
    let command = logical.trim_start();
    let (command, captured) = match capture(command) {
        Some(rest) => (rest, true),
        None => (command, false),
    };
    let tokens: Vec<&str> = command.split_ascii_whitespace().collect();
    let count = tokens.iter().take_while(|token| named(token)).count();
    let (assignments, rest) = tokens.split_at(count);
    let bare = |token: &str| token.trim_end_matches(['"', ')']).to_owned();
    let rest_bare: Vec<String> = rest.iter().map(|token| bare(token)).collect();
    let measured = !assignments.is_empty()
        && rest_bare.starts_with(&["cargo".to_owned(), "test".to_owned()])
        && rest_bare.windows(2).any(|pair| pair == ["-p", "kestrike"])
        && ["--lib", "--release", "--no-run"]
            .iter()
            .all(|argument| rest_bare.iter().any(|token| token == argument));
    measured.then(|| (assignments.to_vec(), exact(&rest[2..], captured)))
}

fn exact(arguments: &[&str], captured: bool) -> bool {
    let mut arguments = arguments.to_vec();
    if captured {
        let Some(last) = arguments.pop().and_then(|last| last.strip_suffix(")\"")) else {
            return false;
        };
        if !last.is_empty() {
            arguments.push(last);
        }
    }
    if let [.., redirect, pipe, name] = arguments.as_slice()
        && *redirect == "2>&1"
        && *pipe == "|"
        && identifier(name)
    {
        arguments.truncate(arguments.len() - 3);
    }
    arguments.strip_prefix(&["-v"]).unwrap_or(&arguments) == ARGUMENTS
}

/// Strips a leading capture `name="$(`, the form the recipe gives a command whose output it keeps.
fn capture(command: &str) -> Option<&str> {
    let (name, rest) = command.split_once("=\"$(")?;
    identifier(name).then_some(rest)
}

fn named(token: &str) -> bool {
    token
        .split_once('=')
        .is_some_and(|(name, _)| identifier(name))
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn assignment(token: &str) -> Option<Assignment> {
    let (name, value) = token.split_once('=')?;
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b".,:/+_-".contains(&byte);
    (identifier(name) && !value.is_empty() && value.bytes().all(plain)).then(|| Assignment {
        name: name.to_owned(),
        value: value.to_owned(),
    })
}
