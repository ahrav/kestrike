//! [`SECTION`] identifies the recipe section containing the measure build line.

pub(crate) const SECTION: &str = "## A later build of the kind";

pub(crate) const ARGUMENTS: [&str; 10] = [
    "-v",
    "--locked",
    "--release",
    "-p",
    "kestrike",
    "--features",
    "measure",
    "--bin",
    "kestrike-measure",
    "--message-format=json-render-diagnostics",
];

pub(crate) fn command() -> String {
    format!("cargo build {}", ARGUMENTS.join(" "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The count of headings [`SECTION`] where the recipe holds none or several.
    Section(usize),
    /// The count of measure build lines where the section holds none or several.
    Lines(usize),
    /// The 1-based recipe line where the one measure build line begins, when its words differ from the known ones.
    Words(usize),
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
            Self::Words(line) => write!(
                f,
                "line {line}: the measure build line runs another command than `{}`",
                command()
            ),
        }
    }
}

/// The words behind [`ARGUMENTS`] in the capture that keeps the built executable's path. A change of these words in the recipe needs the same change here.
const TAIL: [&str; 9] = [
    "2>&1",
    "1>&3",
    "|",
    "units",
    ">&2;",
    "}",
    "3>&1",
    "|",
    "emitted)\"",
];

/// `measure_build` compares the text of the section's fenced lines. `Ok` shows that one line has the known words.
pub(crate) fn measure_build(text: &str) -> Result<(), Refusal> {
    let lines: Vec<&str> = text.lines().collect();
    let fence = |at: usize| lines[at].trim_start().starts_with("```");
    let comment = |at: usize| lines[at].trim_start().starts_with('#');
    let mut inside = false;
    let mut headings = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if fence(at) {
            inside = !inside;
        } else if !inside && line.starts_with("## ") {
            headings.push(at);
        }
    }
    let sections: Vec<usize> = (headings.iter().copied())
        .filter(|&at| lines[at] == SECTION)
        .collect();
    let [heading] = sections.as_slice() else {
        return Err(Refusal::Section(sections.len()));
    };
    let end = headings.iter().copied().find(|at| at > heading);
    let end = end.unwrap_or(lines.len());
    let mut found = Vec::new();
    let mut fenced = false;
    let mut at = heading + 1;
    while at < end {
        let opening = at;
        if fence(at) {
            fenced = !fenced;
            at += 1;
            continue;
        }
        let mut logical = String::new();
        while let Some(body) = lines[at]
            .strip_suffix('\\')
            .filter(|_| fenced && !comment(at) && at + 1 < end && !fence(at + 1))
        {
            logical.push_str(body);
            at += 1;
        }
        logical.push_str(lines[at]);
        at += 1;
        let words: Vec<&str> = logical.split_ascii_whitespace().collect();
        if fenced && measures(&words) {
            found.push((opening + 1, exact(&words)));
        }
    }
    match found.as_slice() {
        [(_, true)] => Ok(()),
        [(line, false)] => Err(Refusal::Words(*line)),
        _ => Err(Refusal::Lines(found.len())),
    }
}

/// `measures` finds a literal `cargo`, also quoted, behind `$(` or at the end of a path, with a later word that names the binary or the feature `measure`.
fn measures(words: &[&str]) -> bool {
    let literal = |word: &str| word.trim_matches(['"', '\'']).to_owned();
    let cargo = |word: &&str| {
        word.rsplit("$(")
            .next()
            .is_some_and(|word| literal(word).rsplit('/').next() == Some("cargo"))
    };
    let measure = |word: &&str| {
        let word = literal(word);
        let features = word.strip_prefix("-F").unwrap_or(&word);
        let mut names = features.split(['=', ',', '/', '"', '\'']);
        word.contains("kestrike-measure") || names.any(|name| name == "measure")
    };
    let at = words.iter().position(cargo);
    at.is_some_and(|at| words[at + 1..].iter().any(measure))
}

fn exact(words: &[&str]) -> bool {
    let (words, tail) = match words {
        [opening, words @ ..] if capture(opening) => (words, &TAIL[..]),
        words => (words, &[][..]),
    };
    let arguments = words.strip_prefix(&["cargo", "build"]);
    arguments.and_then(|words| words.strip_prefix(&ARGUMENTS)) == Some(tail)
}

/// `capture` accepts the opening word `name="$({` with a shell identifier as `name`.
fn capture(word: &str) -> bool {
    word.strip_suffix("=\"$({").is_some_and(identifier)
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}
