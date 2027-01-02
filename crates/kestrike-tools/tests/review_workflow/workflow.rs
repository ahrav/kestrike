//! The cases read `.github/workflows/claude-code-review.yml` and render it for one pull request. `read`
//! decodes a file as UTF-8 and normalizes `\r\n` and `\r` to `\n`; `lines` recognizes the same line
//! breaks as `str.splitlines()`. A lookup panics if the workflow lacks the requested line or flag.
//!
//! [`Workflow`] permits only spaces and line feeds as white space, so its lines and their indentation
//! are the ones a YAML parser reads, and no control character but the line feed, since YAML reads no file
//! that holds a zero byte. The readers find the job, its keys, its steps and the review action's inputs
//! by whole lines at the indentation the committed workflow gives them.
//! [`Workflow::job`] checks the frame against [`FRAME`] before returning the lines under `review:`.
//! The frame holds every line ahead of `jobs:` that is neither blank nor a comment, so the keys under
//! `on:`, the `types:` list and the `concurrency:` entries must match the committed lines after
//! trailing spaces are trimmed.
//! The readers support the block style of the committed workflow: a key and its value on one line,
//! or a `|` or `>-` scalar under its key line.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::classes::{SPACE, compiled};
use kestrike_tools::text::{Text, is_space, newlines, strip_str, words};
use regex::Regex;

pub const REPO: &str = "ahrav/kestrike";
pub const NUMBER: &str = "574";
pub const HEAD_SHA: &str = "414eae0afb864a912c79455ca4c85341214c507e";
pub const HEAD_SHA_EXPR: &str = "${{ github.event.pull_request.head.sha }}";
#[cfg(target_os = "linux")]
pub const BASE_REF: &str = "main";
pub const BASE_REF_EXPR: &str = "${{ github.event.pull_request.base.ref }}";
pub const STABLE: &str = "1.99.0";
pub const RUNNER_TEMP: &str = "/home/runner/work/_temp";
pub const ACTION: &str = "anthropics/claude-code-action@";

/// The flags of the review action's arguments, in the order of the block that passes them.
pub const FLAGS: [&str; 8] = [
    "--model",
    "--fallback-model",
    "--effort",
    "--allowedTools",
    "--json-schema",
    "--disallowedTools",
    "--add-dir",
    "--settings",
];

const PLAIN: &str = "[A-Za-z0-9._-]+";
const FALLBACK_MODEL: &str = "--model claude-opus-5-5";

/// The frame of the committed workflow: every line ahead of `jobs:` that is neither blank nor a
/// comment, then `jobs:` itself and the lines beneath it that [`Workflow::frame`] selects: the job's
/// key lines, each step's first line and key lines, and the entries of each step's `env` and `with`.
/// The six-space lines outside the frame are the text of the job's condition and the entries of its
/// `permissions` and `env`, which [`Workflow::condition`] and [`Workflow::job_mapping`] read.
pub const FRAME: [&str; 86] = [
    "name: claude-code-review",
    "on:",
    "  pull_request_target:",
    "    types: [opened, synchronize, ready_for_review, reopened, converted_to_draft, closed, edited]",
    "permissions: {}",
    "concurrency:",
    "  group: claude-code-review-${{ github.event.pull_request.number }}${{ github.event.action == 'edited' && github.event.changes.base == null && '-noop' || '' }}",
    "  cancel-in-progress: true",
    "jobs:",
    "  review:",
    "    if: >-",
    "    runs-on: ubuntu-24.04",
    "    environment: claude-review",
    "    timeout-minutes: 30",
    "    permissions:",
    "    env:",
    "    steps:",
    "      - name: Exact name of the base branch",
    "        env:",
    "          BASE_BRANCH: ${{ github.event.pull_request.base.ref }}",
    "          DEFAULT_BRANCH: ${{ github.event.repository.default_branch }}",
    "        run: |",
    "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
    "        with:",
    "          ref: ${{ github.event.pull_request.head.sha }}",
    "          fetch-depth: 1",
    "          persist-credentials: false",
    "      - name: Pinned rustfmt",
    "        run: rustup toolchain install \"$STABLE\" --profile minimal --component rustfmt",
    "      - name: Diff of the reviewed commits",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "          BASE_REF: ${{ github.event.pull_request.base.ref }}",
    "          HEAD_SHA: ${{ github.event.pull_request.head.sha }}",
    "        run: |",
    "      - name: Existing review comments",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "          PR_NUMBER: ${{ github.event.pull_request.number }}",
    "        run: |",
    "      - name: Rust format check",
    "        run: |",
    "        env:",
    "          GITHUB_SHA_HEAD: ${{ github.event.pull_request.head.sha }}",
    "      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10",
    "        id: review",
    "        continue-on-error: true",
    "        with:",
    "          claude_code_oauth_token: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}",
    "          github_token: ${{ secrets.GITHUB_TOKEN }}",
    "          allowed_bots: kestrike-swarm",
    "          classify_inline_comments: \"false\"",
    "          prompt: |",
    "          claude_args: |",
    "      - name: Class of a failed model call",
    "        id: class",
    "        if: steps.review.outcome == 'failure'",
    "        continue-on-error: true",
    "        env:",
    "          EXECUTION_FILE: ${{ steps.review.outputs.execution_file }}",
    "        run: |",
    "      - name: Review comments behind the first run",
    "        if: steps.class.outputs.rate_limited == 'true'",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "          PR_NUMBER: ${{ github.event.pull_request.number }}",
    "        run: |",
    "      - uses: anthropics/claude-code-action@92108e372b32161ccd627db3f850fe4b36e58a10",
    "        id: fallback",
    "        if: steps.class.outputs.rate_limited == 'true'",
    "        with:",
    "          claude_code_oauth_token: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}",
    "          github_token: ${{ secrets.GITHUB_TOKEN }}",
    "          allowed_bots: kestrike-swarm",
    "          classify_inline_comments: \"false\"",
    "          prompt: |",
    "          claude_args: |",
    "      - name: Failed review without a second run",
    "        if: steps.review.outcome == 'failure' && steps.fallback.outcome == 'skipped'",
    "        run: |",
    "      - name: Post review summary",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "          STRUCTURED_OUTPUT: ${{ steps.review.outcome == 'success' && steps.review.outputs.structured_output || steps.fallback.outputs.structured_output }}",
    "          PR_NUMBER: ${{ github.event.pull_request.number }}",
    "        run: |",
];

/// `root` is the repository's top directory with every link on its path followed.
pub fn root() -> PathBuf {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    kestrike_tools::paths::resolve(&top).expect("the repository's top directory resolves")
}

/// `regular` returns the bytes of the regular file at `path`. It follows no link at that path, so a
/// file that a run or a checkout put elsewhere behind a link is no file here.
///
/// # Errors
///
/// No entry stands at `path`, a link does, with a target or without, or another entry that is no
/// regular file, or a read fails.
pub fn regular(path: &Path) -> io::Result<Vec<u8>> {
    let mut open = fs::OpenOptions::new();
    // A FIFO at the path would hold an open that waits for its writer.
    open.read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let mut file = open.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `regular_below` returns the bytes of the file at `path` as [`regular`] does, once no component of
/// `path` behind `root` is a link. Git records a linked directory as a link and no file below it, so
/// a file that stands behind one is none of the tree at `root`. `root` is a directory whose own path
/// the caller has resolved. The walk looks at each component once, ahead of the open, and the open
/// follows no link at the last one.
///
/// # Errors
///
/// A component of `path` behind `root` is a link, which the error names by its path, or has no
/// entry, `path` does not stand under `root`, or [`regular`] fails.
pub fn regular_below(root: &Path, path: &Path) -> io::Result<Vec<u8>> {
    let below = path.strip_prefix(root).map_err(io::Error::other)?;
    let mut at = root.to_path_buf();
    for name in below {
        at.push(name);
        if fs::symlink_metadata(&at)?.is_symlink() {
            let linked = format!("{} is a link", at.display());
            return Err(io::Error::other(linked));
        }
    }
    regular(path)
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

/// `Bare` keeps the entire value after the flag and space. `Single` and `Double` strip the matching
/// outer quotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quote {
    Bare,
    Single,
    Double,
}

struct Argument {
    flag: String,
    quote: Quote,
    value: String,
}

static ARGUMENT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(--[A-Za-z][A-Za-z-]*) ([^ ].*)\z"));

impl Argument {
    /// `of` expects an unindented line containing a flag, one space, and a value. A quoted value
    /// preserves its contents, including interior quotes.
    ///
    /// # Panics
    ///
    /// `of` panics if the line fails to match `ARGUMENT` or if a quoted value lacks a separate
    /// matching closing quote at the line's end.
    fn of(line: &str) -> Self {
        let read = ARGUMENT.captures(line);
        let read = read.unwrap_or_else(|| {
            panic!("the line {line:?} of the arguments is no flag, one space and a value")
        });
        let written = &read[2];
        let quote = match written.as_bytes()[0] {
            b'"' => Quote::Double,
            b'\'' => Quote::Single,
            _ => Quote::Bare,
        };
        let value = if quote == Quote::Bare {
            written
        } else {
            assert!(
                written.len() > 1 && written.as_bytes()[0] == written.as_bytes()[written.len() - 1],
                "the quoted value of the line {line:?} of the arguments ends ahead of the line's end"
            );
            &written[1..written.len() - 1]
        };
        Self {
            flag: read[1].to_owned(),
            quote,
            value: value.to_owned(),
        }
    }
}

/// The lines of the review action's arguments: each flag of [`FLAGS`] once, in that order.
pub struct Arguments(Vec<Argument>);

impl Arguments {
    /// `value` returns how the block writes the value of `flag`, and the value with its quotes cut.
    ///
    /// # Panics
    ///
    /// `flag` is none of [`FLAGS`].
    pub fn value(&self, flag: &str) -> (Quote, &str) {
        let found = self.0.iter().find(|argument| argument.flag == flag);
        let found = found.unwrap_or_else(|| panic!("the arguments pass no {flag}"));
        (found.quote, &found.value)
    }

    /// # Panics
    ///
    /// The list stands bare or in single quotes, or starts with `-`. A bare list ends at its first
    /// space for the action, and the rest of the line is further arguments. The action reads a word
    /// that starts with `--` as a flag of its own.
    pub fn rules(&self, flag: &str) -> Vec<String> {
        let (quote, list) = self.value(flag);
        assert!(
            quote == Quote::Double && !list.starts_with('-'),
            "the list of {flag} stands in double quotes and starts with no `-`: {list}"
        );
        split_rules(&render(list))
    }
}

/// A `Workflow` holds one workflow text: the committed file through [`Self::read`], which normalizes
/// its line ends, or a changed text through [`Self::of`]. `text` and `lines` hold the text with its
/// expressions unrendered; `prompt` holds the prompt block with [`render`]'s expressions written in.
pub struct Workflow {
    pub text: String,
    pub lines: Vec<String>,
    pub prompt: String,
}

impl Workflow {
    /// # Panics
    ///
    /// [`Self::under`] panics on the repository's top directory.
    pub fn read() -> Self {
        Self::under(&root())
    }

    /// `under` reads the workflow of the tree at `root`, at the one path where the code host looks for it.
    ///
    /// # Panics
    ///
    /// The workflow cannot be read as [`regular_below`] reads it, is no UTF-8, or [`Self::of`] panics on
    /// its text.
    pub fn under(root: &Path) -> Self {
        let path = root.join(".github/workflows/claude-code-review.yml");
        let bytes = regular_below(root, &path);
        let bytes = bytes.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let text = String::from_utf8(bytes);
        Self::of(newlines(
            text.unwrap_or_else(|error| panic!("{}: {error}", path.display())),
        ))
    }

    /// # Panics
    ///
    /// `text` holds a control character or white space other than a space or a line feed, or no line
    /// `prompt: |`, or [`scalar`] panics on the block under the first such line.
    pub fn of(text: String) -> Self {
        let odd = text
            .chars()
            .find(|&c| (is_space(u32::from(c)) || c.is_control()) && c != ' ' && c != '\n');
        assert!(
            odd.is_none(),
            "the workflow holds {odd:?}, a control character or white space other than a space and a \
             line feed"
        );
        let lines = lines(&text);
        let prompt = render(&block_after(&lines, "prompt: |"));
        Self {
            text,
            lines,
            prompt,
        }
    }

    /// `prompt_blocks` returns the scalar line ranges for the review and fallback prompts, in that
    /// order.
    ///
    /// # Panics
    ///
    /// The count of lines that are `          prompt: |`, trailing white space ignored, differs
    /// from two, or [`scalar`] panics on either block.
    pub fn prompt_blocks(&self) -> [std::ops::Range<usize>; 2] {
        let header = |at: &usize| rstrip(&self.lines[*at]) == "          prompt: |";
        let headers: Vec<usize> = (0..self.lines.len()).filter(header).collect();
        let [review, fallback] = headers[..] else {
            panic!("{} lines are `          prompt: |`", headers.len());
        };
        [scalar(&self.lines, review), scalar(&self.lines, fallback)]
    }

    /// `frame` skips blank lines and comments and trims trailing spaces. It returns every other line
    /// ahead of `jobs:`, at any indentation: the keys under `on:` with their values and the entries
    /// of `concurrency:` stand there. From `jobs:` on it returns unindented lines and lines indented
    /// one to nine spaces. A six-space line under the job's `permissions:` or `env:` line, or under
    /// its `if: >-` line while that line's scalar is open, enters the frame only if it starts with
    /// `      - `. [`Self::condition`] reads the condition; [`Self::job_mapping`] reads the mapping
    /// entries.
    ///
    /// From `jobs:` on, a line of the frame that ends `: |` or `: >-` opens a block scalar, which
    /// holds the lines that [`scalar`] gives for it: a blank line stays in the scalar, and the first
    /// nonblank line shallower than the scalar's content ends it, a comment as any other line, so a
    /// line behind such a comment stands outside the scalar. A line indented ten spaces or more
    /// enters the frame unless it stands in such a scalar: an entry of a step's `env` or `with`, or
    /// a line that YAML joins to the plain value of the key above it.
    ///
    /// # Panics
    ///
    /// `frame` panics unless exactly one line is `jobs:`, and where [`scalar`] panics on a block that a
    /// line of the frame opens, as on a blank line ahead of the block's first content that is indented
    /// deeper than it. The comparison with [`FRAME`] is [`Self::job`]'s.
    pub fn frame(&self) -> Vec<&str> {
        let jobs = only(&self.lines, "jobs:");
        let mut job_key = "";
        let mut open = 0..0;
        let mut frame = Vec::new();
        for (at, line) in self.lines.iter().enumerate() {
            if passed_over(line) {
                continue;
            }
            let depth = indent(line);
            let line = rstrip(line);
            let inside = open.contains(&at);
            let read = match job_key {
                "    if: >-" => inside,
                "    permissions:" | "    env:" => true,
                _ => false,
            };
            let framed = match depth {
                0 => true,
                _ if at < jobs => true,
                6 => line.starts_with("      - ") || !read,
                depth => depth <= 9 || !inside,
            };
            if framed {
                frame.push(line);
            }
            if framed && (line.ends_with(": |") || line.ends_with(": >-")) {
                open = scalar(&self.lines, at);
            }
            if depth <= 4 {
                job_key = line;
            }
        }
        frame
    }

    /// `job` returns the lines of the job `review`: those under the one line `  review:` of the
    /// mapping under the one line `jobs:`, up to the end of the job's mapping. A further top-level
    /// key, trigger, event of `types:`, entry of `concurrency:`, job, job key, step or step key adds
    /// a line to the frame or changes one, and a selected line in another spelling or at another
    /// indentation changes one.
    ///
    /// # Panics
    ///
    /// `job` panics if [`Self::frame`] differs from [`FRAME`] or [`scalar`] panics on a block of it.
    pub fn job(&self) -> &[String] {
        assert_eq!(
            self.frame(),
            FRAME,
            "the workflow's lines ahead of `jobs:`, its job's keys and its steps with their keys are \
             the committed ones, each line as written"
        );
        let jobs = only(&self.lines, "jobs:") + 1;
        let jobs = &self.lines[jobs..mapping_end(&self.lines, jobs, 0)];
        let job = only(jobs, "  review:") + 1;
        &jobs[job..mapping_end(jobs, job, 2)]
    }

    /// `condition` returns the job's condition with each run of white space as one space: the lines
    /// of the [`scalar`] under the job's line `    if: >-`. It judges no expression.
    ///
    /// # Panics
    ///
    /// `condition` panics where [`Self::job`] panics, unless exactly one line of the job is `    if: >-`,
    /// and where [`scalar`] panics on the block under it.
    pub fn condition(&self) -> String {
        let job = self.job();
        let folded = &job[scalar(job, only(job, "    if: >-"))];
        spaced(&folded.join(" "))
    }

    /// `steps` returns the lines of each step of the job, in order. A step runs from a line that
    /// starts with `      - ` under the job's one line `    steps:` up to the next such line or the
    /// end of that sequence, the comment lines between two steps included.
    ///
    /// # Panics
    ///
    /// A line of the sequence that is neither blank nor a comment starts no step and is indented by
    /// fewer than eight spaces.
    fn steps(&self) -> Vec<&[String]> {
        let job = self.job();
        let first = only(job, "    steps:") + 1;
        let steps = &job[first..mapping_end(job, first, 4)];
        let starts = |line: &String| line.starts_with("      - ");
        let stray = steps
            .iter()
            .find(|line| !starts(line) && !passed_over(line) && indent(line) < 8);
        assert!(
            stray.is_none(),
            "the line {stray:?} under `    steps:` starts no step and stands outside a step's keys"
        );
        let mut starting: Vec<usize> = (0..steps.len()).filter(|&at| starts(&steps[at])).collect();
        starting.push(steps.len());
        starting
            .windows(2)
            .map(|step| &steps[step[0]..step[1]])
            .collect()
    }

    /// # Panics
    ///
    /// The count of steps whose first line starts with `      - uses: <uses_prefix>` differs from one.
    pub fn step(&self, uses_prefix: &str) -> String {
        let first = format!("      - uses: {uses_prefix}");
        let [step] = self.counted(&first, |line| line.starts_with(&first));
        step
    }

    /// `actions` returns the two steps that use the review action, in the job's order.
    ///
    /// # Panics
    ///
    /// `actions` panics unless exactly two steps have a first line starting with
    /// `      - uses: <ACTION>`.
    pub fn actions(&self) -> [String; 2] {
        let first = format!("      - uses: {ACTION}");
        self.counted(&first, |line| line.starts_with(&first))
    }

    /// # Panics
    ///
    /// `step_named` panics unless exactly one step's first line equals `      - name: <name>` after
    /// `rstrip`.
    pub fn step_named(&self, name: &str) -> String {
        let first = format!("      - name: {name}");
        let [step] = self.counted(&first, |line| rstrip(line) == first);
        step
    }

    /// `step_source` returns the step that [`Self::step_named`] finds as [`Self::source`] gives it.
    ///
    /// # Panics
    ///
    /// `step_source` panics where [`Self::step_named`] does.
    #[cfg(target_os = "linux")]
    pub fn step_source(&self, name: &str) -> String {
        let first = format!("      - name: {name}");
        let [step] = self.found(&first, |line| rstrip(line) == first);
        self.source(step)
    }

    /// `source` returns `lines`, a run of [`Self::lines`], as the workflow's text holds it: each line with
    /// its line feed, which the text's last line can lack.
    #[cfg(target_os = "linux")]
    pub fn source(&self, lines: &[String]) -> String {
        let ended = lines.iter().flat_map(|line| [line.as_str(), "\n"]);
        let mut source: String = ended.collect();
        let last = lines.as_ptr_range().end == self.lines.as_ptr_range().end;
        if last && !self.text.ends_with('\n') {
            source.pop();
        }
        source
    }

    /// `counted` returns the text of each step that [`Self::found`] selects, its lines joined with `\n`.
    ///
    /// # Panics
    ///
    /// `counted` panics where [`Self::found`] does.
    fn counted<const N: usize>(&self, first: &str, is: impl Fn(&str) -> bool) -> [String; N] {
        self.found(first, is).map(|step| step.join("\n"))
    }

    /// `found` returns the `N` steps whose first line `is` selects, in the job's order.
    ///
    /// # Panics
    ///
    /// `found` panics unless `is` selects exactly `N` steps.
    fn found<const N: usize>(&self, first: &str, is: impl Fn(&str) -> bool) -> [&[String]; N] {
        let steps = self.steps().into_iter();
        let found: Vec<&[String]> = steps.filter(|step| is(&step[0])).collect();
        found.try_into().unwrap_or_else(|found: Vec<_>| {
            panic!("{} steps of the job start with {first:?}", found.len())
        })
    }

    fn action_with(&self) -> [Vec<String>; 2] {
        let action = format!("uses: {ACTION}");
        assert_eq!(self.text.matches(&action).count(), 2, "{action}");
        self.actions().map(|step| {
            let step = lines(&step);
            let start = step.iter().position(|line| line == "        with:");
            let start = start.expect("the action's step holds `        with:`") + 1;
            step[start..mapping_end(&step, start, 8)].to_vec()
        })
    }

    /// `action_inputs` returns the key lines in the `with:` mapping for the review action: the lines
    /// indented by exactly ten spaces whose next code point is neither white space nor `#`.
    ///
    /// # Panics
    ///
    /// `action_inputs` panics when the two action steps' key lines differ in content or order.
    pub fn action_inputs(&self) -> Vec<String> {
        let key = compiled(&format!(r"\A {{10}}[^#{SPACE}]"));
        let keys = |inputs: Vec<String>| -> Vec<String> {
            let inputs = inputs.into_iter();
            inputs.filter(|line| key.is_match(line)).collect()
        };
        let [review, fallback] = self.action_with().map(keys);
        assert_eq!(
            fallback, review,
            "the second action step's inputs hold the key lines of the first's"
        );
        review
    }

    /// `input_keys` returns the key of each line of [`Self::action_inputs`] in lower case, with a pair
    /// of quotes around it cut. GitHub matches an input's name without regard to case.
    ///
    /// # Panics
    ///
    /// `input_keys` panics unless the ten-space indent precedes a key of ASCII letters, digits, `-` or
    /// `_`, bare or in one pair of quotes, followed by a colon.
    pub fn input_keys(&self) -> Vec<String> {
        let inputs = self.action_inputs();
        inputs
            .iter()
            .map(|line| {
                let key = INPUT_KEY.captures(line).unwrap_or_else(|| {
                    panic!("the line {line:?} of the action's inputs starts with no plain key")
                });
                let key = key.get(1).or(key.get(2)).or(key.get(3));
                let key = key.expect("one of the three forms matched");
                key.as_str().to_ascii_lowercase()
            })
            .collect()
    }

    /// `arguments` reads the block under the line `          claude_args: |` of the review action's
    /// `with:` mapping: each nonblank line of that line's [`scalar`], with its indentation cut. The
    /// action reads the block as one text of shell words, and a word outside the block's eight lines
    /// can add to a list or replace a value.
    ///
    /// # Panics
    ///
    /// `arguments` requires exactly two occurrences of `claude_args` in the workflow text and exactly
    /// one `          claude_args: |` header, trailing white space ignored, in each action step's
    /// `with:` mapping. It also panics when [`scalar`] panics on either block, when [`Argument::of`]
    /// panics on a review line or when the parsed flags differ from [`FLAGS`]. `arguments` panics when
    /// the fallback step's lines differ from the review step's lines with `--fallback-model` removed
    /// and [`FALLBACK_MODEL`] as the model line.
    pub fn arguments(&self) -> Arguments {
        let named = self.text.matches("claude_args").count();
        assert_eq!(
            named, 2,
            "the workflow holds the text `claude_args` {named} times"
        );
        let [review, fallback] = self.action_with().map(|inputs| {
            let header = only(&inputs, "          claude_args: |");
            let block = inputs[scalar(&inputs, header)].iter();
            let block = block.map(|line| lstrip(line).to_owned());
            block.filter(|line| !line.is_empty()).collect::<Vec<_>>()
        });
        let arguments: Vec<Argument> = review.iter().map(|line| Argument::of(line)).collect();
        let flags: Vec<&str> = arguments
            .iter()
            .map(|argument| argument.flag.as_str())
            .collect();
        assert_eq!(
            flags, FLAGS,
            "the arguments pass each flag the cases hold once, in the order of the committed block"
        );
        let repeated = review.iter().map(String::as_str);
        let repeated = repeated.filter(|line| !line.starts_with("--fallback-model "));
        let repeated = repeated.map(|line| {
            if line.starts_with("--model ") {
                FALLBACK_MODEL
            } else {
                line
            }
        });
        assert_eq!(
            fallback,
            repeated.collect::<Vec<_>>(),
            "the second action step passes the first's arguments, less `--fallback-model` and with \
             `{FALLBACK_MODEL}`"
        );
        Arguments(arguments)
    }

    pub fn rules(&self) -> Vec<String> {
        self.arguments().rules("--allowedTools")
    }

    pub fn denied(&self) -> Vec<String> {
        self.arguments().rules("--disallowedTools")
    }

    /// `job_env` keeps a value in double quotes with its quotes. A double-quoted word of ASCII letters,
    /// digits, `.`, `_` and `-` holds no escape, so the text between the quotes is the value YAML reads.
    pub fn job_env(&self) -> HashMap<String, String> {
        self.job_mapping("env:", &format!(r#"{PLAIN}|"{PLAIN}""#))
    }

    /// # Panics
    ///
    /// `job_permissions` panics if the `permissions:` mapping violates [`Self::job_mapping`]'s
    /// requirements for `PLAIN` values or a level differs from `read`, `write`, and `none`.
    pub fn job_permissions(&self) -> HashMap<String, String> {
        let grants = self.job_mapping("permissions:", PLAIN);
        for (scope, level) in &grants {
            assert!(
                ["read", "write", "none"].contains(&level.as_str()),
                "the line `{scope}: {level}` under `    permissions:` grants a level other than `read`, \
                 `write` and `none`"
            );
        }
        grants
    }

    /// `job_mapping` reads the mapping under the job's one line `    <header>`, trailing spaces
    /// ignored: the lines up to the mapping's end, less the blank and comment lines at their end. Each
    /// line is the indentation of the first one, a key of ASCII letters, digits, `-` and `_`, a colon,
    /// one space and a text that `value` matches whole.
    ///
    /// # Panics
    ///
    /// A line with its trailing white space stripped is `<header>` itself, a mapping at the workflow's
    /// top level; the job holds the header line other than once; the mapping holds no line; a line has
    /// another form, as a quote outside `value`, a comment, a flow mapping or a missing value have; or
    /// a key stands twice.
    fn job_mapping(&self, header: &str, value: &str) -> HashMap<String, String> {
        let stripped: Vec<&str> = self.lines.iter().map(|line| rstrip(line)).collect();
        assert!(!stripped.contains(&header), "workflow-level {header}");
        let job = self.job();
        let nested = format!("    {header}");
        let start = only(job, &nested) + 1;
        let end = (start..mapping_end(job, start, 4)).rfind(|&at| !passed_over(&job[at]));
        let end = end.unwrap_or_else(|| panic!("no entry stands under {nested:?}")) + 1;
        let entry = compiled(&format!(r"\A( +)([A-Za-z0-9_-]+): ({value})\z"));
        let depth = indent(&job[start]);
        let mut grants = HashMap::new();
        for line in &job[start..end] {
            let read = entry.captures(line).filter(|read| read[1].len() == depth);
            let read = read.unwrap_or_else(|| {
                panic!(
                    "the line {line:?} under {nested:?} is no key, colon, space and plain value at the \
                     mapping's indentation"
                )
            });
            let earlier = grants.insert(read[2].to_owned(), read[3].to_owned());
            assert!(
                earlier.is_none(),
                "the line {line:?} under {nested:?} names its key a second time"
            );
        }
        grants
    }
}

static INPUT_KEY: LazyLock<Regex> = LazyLock::new(|| {
    compiled(r#"\A {10}(?:"([A-Za-z0-9_-]+)"|'([A-Za-z0-9_-]+)'|([A-Za-z0-9_-]+)) *:(?: |\z)"#)
});

pub fn only(lines: &[String], wanted: &str) -> usize {
    let found: Vec<usize> = (0..lines.len())
        .filter(|&at| rstrip(&lines[at]) == wanted)
        .collect();
    assert_eq!(found.len(), 1, "{} lines are {wanted:?}", found.len());
    found[0]
}

/// Outside block scalars, YAML parsers skip blank lines and lines whose first non-whitespace character
/// is `#`.
fn passed_over(line: &str) -> bool {
    let text = lstrip(line);
    text.is_empty() || text.starts_with('#')
}

/// `mapping_end` returns the index of the line that ends a mapping whose key is indented by `depth`
/// spaces: the first line at or behind `start` that [`passed_over`] rejects and that is indented by
/// `depth` spaces or fewer, or the count of `lines`.
fn mapping_end(lines: &[String], start: usize, depth: usize) -> usize {
    (start..lines.len())
        .find(|&at| !passed_over(&lines[at]) && indent(&lines[at]) <= depth)
        .unwrap_or(lines.len())
}

/// `content_depth` returns the count of spaces ahead of the first line of `lines` that holds more than
/// white space, and `None` where no line does. YAML indents by spaces alone, so a tab ends the count.
/// [`scalar`] and the cut of a step's body read a block's depth from it.
pub fn content_depth(lines: &[String]) -> Option<usize> {
    let first = lines.iter().find(|line| !lstrip(line).is_empty())?;
    Some(first.len() - first.trim_start_matches(' ').len())
}

/// `scalar` returns the indices of the lines of the block scalar under the key line
/// `lines[header]`, a line that ends `: |` or `: >-`, trailing white space ignored. The scalar's
/// content depth is the [`content_depth`] of the lines behind the header where one holds content, and at
/// least one space more than the header's indentation. The scalar holds each line behind the header up
/// to the first
/// nonblank line indented by fewer spaces than that depth, a comment as any other line, or up to the
/// end of `lines`; a blank line ends no scalar. Where the first nonblank line behind the header is
/// indented no deeper than the header, the scalar holds the blank lines ahead of it and no content.
///
/// # Panics
///
/// A blank line ahead of the scalar's first nonblank line holds more spaces than the content depth,
/// an error in YAML (YAML 1.2.2, section 8.1.1.1).
pub fn scalar(lines: &[String], header: usize) -> std::ops::Range<usize> {
    let start = header + 1;
    let filled = |at: &usize| !lstrip(&lines[*at]).is_empty();
    let least = indent(&lines[header]) + 1;
    let depth = content_depth(&lines[start..]).map_or(least, |depth| depth.max(least));
    let end = (start..lines.len()).find(|at| filled(at) && indent(&lines[*at]) < depth);
    let end = end.unwrap_or(lines.len());
    let content = (start..end).find(filled).unwrap_or(start);
    assert!(
        lines[start..content]
            .iter()
            .all(|line| indent(line) <= depth),
        "a blank line ahead of the first nonblank line under {:?} holds more than {depth} spaces",
        lines[header]
    );
    start..end
}

/// `block_after` returns the block under the first line whose stripped text is `header`: each line
/// of that line's [`scalar`], stripped, joined with `\n`.
///
/// # Panics
///
/// No line's stripped text is `header`, or [`scalar`] panics on the block.
fn block_after(lines: &[String], header: &str) -> String {
    let start = lines.iter().position(|line| strip_str(line) == header);
    let start = start.unwrap_or_else(|| panic!("no line is {header:?}"));
    let body: Vec<&str> = lines[scalar(lines, start)]
        .iter()
        .map(|line| strip_str(line))
        .collect();
    body.join("\n")
}
