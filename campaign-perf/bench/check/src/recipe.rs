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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The count of headings [`SECTION`] where the recipe holds none or several.
    Section(usize),
    /// The count of measure build lines where the section holds none or several.
    Lines(usize),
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
                "line {line}: the measure build line runs another command than `cargo build {}`",
                ARGUMENTS.join(" ")
            ),
        }
    }
}

pub(crate) fn measure_build(text: &str) -> Result<(), Refusal> {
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
        if fenced && let Some(exact) = measure_line(&logical) {
            found.push((opening + 1, exact));
        }
    }
    match found.as_slice() {
        [(_, true)] => Ok(()),
        [(line, false)] => Err(Refusal::Words(*line)),
        _ => Err(Refusal::Lines(found.len())),
    }
}

/// `measure_line` returns `None` for a line with no `cargo build` or no word that names `kestrike-measure` behind it. Otherwise it returns whether Cargo gets [`ARGUMENTS`] alone.
fn measure_line(logical: &str) -> Option<bool> {
    let words: Vec<&str> = logical.split_ascii_whitespace().collect();
    let at = words
        .windows(2)
        .position(|pair| pair == ["cargo", "build"])?;
    let (ahead, behind) = (&words[..at], &words[at + 2..]);
    let named = behind.iter().any(|word| word.contains("kestrike-measure"));
    named.then(|| {
        let command = behind.split(|word| *word == "|").next().unwrap_or_default();
        let redirect = |word: &&str| word.contains('>');
        let end = command.iter().position(redirect).unwrap_or(command.len());
        let (arguments, redirects) = command.split_at(end);
        matches!(ahead, [] | [_])
            && ahead.iter().all(|word| capture(word))
            && arguments == ARGUMENTS
            && redirects.iter().all(redirect)
    })
}

/// The recipe keeps the build's output as `name="$({ cargo build ...`.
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
