//! The cases read `.github/workflows/claude-code-review.yml` and render it for one pull request. `read`
//! decodes a file as UTF-8 and normalizes `\r\n` and `\r` to `\n`; `lines` recognizes the same line
//! breaks as `str.splitlines()`. A lookup panics if the workflow lacks the requested line or flag.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::classes::{SPACE, compiled};
use kestrike_tools::text::{Text, is_space, newlines, strip_str, words};
use regex::Regex;

pub const REPO: &str = "ahrav/kestrike";
pub const NUMBER: &str = "574";
pub const HEAD_SHA: &str = "414eae0afb864a912c79455ca4c85341214c507e";
pub const HEAD_SHA_EXPR: &str = "${{ github.event.pull_request.head.sha }}";
pub const BASE_SHA: &str = "bd835fdb85c6521a5a1558c7209c5fe6360d8575";
pub const BASE_SHA_EXPR: &str = "${{ github.event.pull_request.base.sha }}";
pub const STABLE: &str = "1.99.0";
pub const RUNNER_TEMP: &str = "/home/runner/work/_temp";
pub const ACTION: &str = "anthropics/claude-code-action@";

/// `root` is the repository's top directory with every link on its path followed.
pub fn root() -> PathBuf {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kestrike_tools::paths::resolve(&top).expect("the repository's top directory resolves")
}

/// # Panics
///
/// The file cannot be read or holds bytes outside UTF-8.
pub fn read(path: &Path) -> String {
    let text = fs::read_to_string(path);
    newlines(text.unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

pub fn lines(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(|line| line.to_str().expect("a line of a str is a str").to_owned())
        .collect()
}

pub fn lstrip(line: &str) -> &str {
    line.trim_start_matches(|c: char| is_space(u32::from(c)))
}

pub fn rstrip(line: &str) -> &str {
    line.trim_end_matches(|c: char| is_space(u32::from(c)))
}

pub fn indent(line: &str) -> usize {
    line.chars().count() - lstrip(line).chars().count()
}

pub fn spaced(text: &str) -> String {
    words(text).collect::<Vec<_>>().join(" ")
}

pub fn render(text: &str) -> String {
    text.replace("${{ github.repository }}", REPO)
        .replace("${{ github.event.pull_request.number }}", NUMBER)
        .replace(HEAD_SHA_EXPR, HEAD_SHA)
        .replace(BASE_SHA_EXPR, BASE_SHA)
        .replace("${{ env.STABLE }}", STABLE)
        .replace("${{ runner.temp }}", RUNNER_TEMP)
        .replace("${{ github.event.action }}", "synchronize")
}

/// `split_rules` cuts an `--allowedTools` or `--disallowedTools` value at each comma that stands outside
/// parentheses, strips each rule and drops the empty ones. While the depth is negative, a comma stays in
/// the current rule.
pub fn split_rules(value: &str) -> Vec<String> {
    let (mut rules, mut depth, mut current) = (Vec::new(), 0_i64, String::new());
    for char in value.chars() {
        if char == ',' && depth == 0 {
            rules.push(strip_str(&current).to_owned());
            current.clear();
            continue;
        }
        depth += match char {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        current.push(char);
    }
    rules.push(strip_str(&current).to_owned());
    rules.retain(|rule| !rule.is_empty());
    rules
}

/// Each case reads the workflow once. `text` and `lines` hold the file with its line ends normalized and
/// its expressions unrendered; `prompt`, `rules` and `denied` hold the prompt block and the two tool
/// lists with [`render`]'s expressions written in.
pub struct Workflow {
    pub text: String,
    pub lines: Vec<String>,
    pub prompt: String,
    pub rules: Vec<String>,
    pub denied: Vec<String>,
}

impl Workflow {
    /// # Panics
    ///
    /// The workflow cannot be read, holds no line `prompt: |`, or passes no `--allowedTools` or
    /// `--disallowedTools` value.
    pub fn read() -> Self {
        let text = read(&root().join(".github/workflows/claude-code-review.yml"));
        let lines = lines(&text);
        let prompt = render(&block_after(&lines, "prompt: |"));
        let rules = split_rules(&render(&flag_value(&text, "--allowedTools", &ALLOWED)));
        let denied = split_rules(&render(&flag_value(&text, "--disallowedTools", &DENIED)));
        Self {
            text,
            lines,
            prompt,
            rules,
            denied,
        }
    }

    /// `block_after`, `step` and `step_named` return unrendered text.
    pub fn block_after(&self, header: &str) -> String {
        block_after(&self.lines, header)
    }

    pub fn step(&self, uses_prefix: &str) -> String {
        let needle = format!("uses: {uses_prefix}");
        let start = self.lines.iter().position(|line| line.contains(&needle));
        self.step_from(start.unwrap_or_else(|| panic!("no line holds {needle:?}")))
    }

    pub fn step_named(&self, name: &str) -> String {
        let header = format!("- name: {name}");
        let start = self.lines.iter().position(|line| strip_str(line) == header);
        self.step_from(start.unwrap_or_else(|| panic!("no line is {header:?}")))
    }

    fn step_from(&self, start: usize) -> String {
        let end = (start + 1..self.lines.len())
            .find(|&at| lstrip(&self.lines[at]).starts_with("- "))
            .unwrap_or(self.lines.len());
        self.lines[start..end].join("\n")
    }

    /// `action_inputs` returns the key lines in the `with:` mapping for the review action: the lines
    /// indented by exactly ten spaces whose next code point is neither white space nor `#`.
    ///
    /// # Panics
    ///
    /// The workflow names the action other than once, or the action's step holds no line `        with:`.
    pub fn action_inputs(&self) -> Vec<String> {
        let action = format!("uses: {ACTION}");
        assert_eq!(self.text.matches(&action).count(), 1, "{action}");
        let step = lines(&self.step(ACTION));
        let start = step.iter().position(|line| line == "        with:");
        let start = start.expect("the action's step holds `        with:`");
        let end = (start + 1..step.len())
            .find(|&at| !strip_str(&step[at]).is_empty() && indent(&step[at]) <= 8)
            .unwrap_or(step.len());
        let key = compiled(&format!(r"\A {{10}}[^#{SPACE}]"));
        step[start + 1..end]
            .iter()
            .filter(|line| key.is_match(line))
            .cloned()
            .collect()
    }

    pub fn job_env(&self) -> HashMap<String, String> {
        self.job_mapping("env:")
    }

    pub fn job_permissions(&self) -> HashMap<String, String> {
        self.job_mapping("permissions:")
    }

    /// `job_mapping` reads the mapping at the first line `    <header>` behind `  review:`, trailing white
    /// space ignored: each line indented deeper than that header, cut at its first `:`, up to the first
    /// line that is not. Each key and level is the stripped text on its side of that `:`, quotes and
    /// comments included. A key read twice keeps its last value.
    ///
    /// # Panics
    ///
    /// A line with its trailing white space stripped is `<header>` itself, a mapping at the workflow's top
    /// level; or the workflow holds no line `  review:` or no header line behind it.
    fn job_mapping(&self, header: &str) -> HashMap<String, String> {
        let stripped: Vec<&str> = self.lines.iter().map(|line| rstrip(line)).collect();
        assert!(!stripped.contains(&header), "workflow-level {header}");
        let job = self.lines.iter().position(|line| line == "  review:");
        let job = job.expect("the workflow holds the line `  review:`");
        let nested = format!("    {header}");
        let start = (job + 1..self.lines.len())
            .find(|&at| rstrip(&self.lines[at]) == nested)
            .unwrap_or_else(|| panic!("no line of the job is {nested:?}"));
        let depth = indent(&self.lines[start]);
        let mut grants = HashMap::new();
        for line in &self.lines[start + 1..] {
            if indent(line) <= depth {
                break;
            }
            let (scope, level) = strip_str(line)
                .split_once(':')
                .unwrap_or((strip_str(line), ""));
            grants.insert(strip_str(scope).to_owned(), strip_str(level).to_owned());
        }
        grants
    }
}

static ALLOWED: LazyLock<Regex> = LazyLock::new(|| flag("--allowedTools"));
static DENIED: LazyLock<Regex> = LazyLock::new(|| flag("--disallowedTools"));

fn flag(flag: &str) -> Regex {
    compiled(&format!(r#"{} "([^"]*)""#, regex::escape(flag)))
}

/// `flag_value` returns the quoted value of the first match of `pattern` anywhere in `text`, a comment
/// line included.
///
/// # Panics
///
/// `text` holds no `<flag> "<value>"`.
fn flag_value(text: &str, flag: &str, pattern: &Regex) -> String {
    let found = pattern.captures(text);
    let found = found.unwrap_or_else(|| panic!("workflow does not pass {flag}"));
    found[1].to_owned()
}

/// `block_after` returns the block under the first line whose stripped text is `header`: each line behind
/// it, stripped, up to the first nonblank line indented no deeper than the header, joined with `\n`.
///
/// # Panics
///
/// No line's stripped text is `header`.
fn block_after(lines: &[String], header: &str) -> String {
    let start = lines.iter().position(|line| strip_str(line) == header);
    let start = start.unwrap_or_else(|| panic!("no line is {header:?}"));
    let depth = indent(&lines[start]);
    let mut body = Vec::new();
    for line in &lines[start + 1..] {
        if !strip_str(line).is_empty() && indent(line) <= depth {
            break;
        }
        body.push(strip_str(line));
    }
    body.join("\n")
}
