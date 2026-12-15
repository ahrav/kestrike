#![doc = include_str!("tlc.md")]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::lanes::{self, Artifact, Check, Contract, Environ, Plan, Probe, Stream};
use crate::{Judged, Outcome, Verdict, ledger, phase, refuse, tools, tree};

pub const DECLARED: &str = "tlc/expected.json";

pub const SELECTORS: [&str; 3] = ["--model", "--config", "--invariant"];

pub const COMPLETED: &str = "Model checking completed. No error has been found.";

pub const OUT_OF_MEMORY: &str = "Error: Java ran out of memory.";

const INITIAL_OUT_OF_MEMORY: &str =
    "Error: Out Of Memory. There are probably too many initial states.";

const OUT_OF_MEMORY_ERROR: &str = "java.lang.OutOfMemoryError";

const TRACE: &str = "Error: The behavior up to this point is:";

pub const MANIFEST: &str = "META-INF/MANIFEST.MF";

const IMPLEMENTATION_VERSION: &str = "Implementation-Version";

const SAFETY_VIOLATION: i32 = 12;

const DEADLOCK: i32 = 11;

/// `KEYWORDS` mirrors `ModelConfig.ALL_KEYWORDS` in the pinned TLA+ tools jar.
const KEYWORDS: [&str; 22] = [
    "CONSTANT",
    "CONSTANTS",
    "CONSTRAINT",
    "CONSTRAINTS",
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "INVARIANT",
    "INVARIANTS",
    "INIT",
    "NEXT",
    "VIEW",
    "SYMMETRY",
    "SPECIFICATION",
    "PROPERTY",
    "PROPERTIES",
    "ALIAS",
    "POSTCONDITION",
    "POSTCONDITIONS",
    "_PERIODIC",
    "_RL_REWARD",
    "_POSSIBLE",
    "CHECK_DEADLOCK",
];

/// `configuration` refuses each section of `PRUNING`, since each one bounds, reduces or
/// reshapes the states TLC explores, or switches TLC's deadlock check.
const PRUNING: [&str; 7] = [
    "CONSTRAINT",
    "CONSTRAINTS",
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "VIEW",
    "SYMMETRY",
    "CHECK_DEADLOCK",
];

/// `configuration` refuses each section of `CHECKS`, since TLC runs each one as a check beside
/// the row's conjunct.
const CHECKS: [&str; 4] = ["POSTCONDITION", "POSTCONDITIONS", "_POSSIBLE", "_PERIODIC"];

/// The model and the conjunct of one TLC row, both checked against the declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selectors {
    model: String,
    invariant: String,
}

fn model_name<'a>(path: &'a str, suffix: &str) -> Option<&'a str> {
    let name = path.strip_prefix("tla/")?.strip_suffix(suffix)?;
    let mut chars = name.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.all(|c| c.is_ascii_alphanumeric())).then_some(name)
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn operator(name: &str) -> bool {
    name.bytes().all(word)
        && name.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !["WF_", "SF_"].iter().any(|prefix| name.starts_with(prefix))
        && !KEYWORDS.contains(&name)
        && !["TRUE", "FALSE"].contains(&name)
}

impl Selectors {
    pub fn parse(
        selected: &BTreeMap<String, String>,
        declaration: &Value,
        declared: &str,
    ) -> Judged<Selectors> {
        let model = lanes::selected(selected, "--model");
        let config = lanes::selected(selected, "--config");
        let invariant = lanes::selected(selected, "--invariant");
        let name = model_name(model, "MC.tla")
            .ok_or_else(|| refuse(format!("--model {model} is not tla/<Model>MC.tla")))?;
        let configured = model_name(config, ".cfg")
            .ok_or_else(|| refuse(format!("--config {config} is not tla/<Model>.cfg")))?;
        if configured != name {
            return Err(refuse(format!(
                "--model {model} and --config {config} name two models"
            )));
        }
        let key = format!("{name}.tla");
        let conjuncts = declaration
            .get("models")
            .and_then(|models| models.get(&key))
            .and_then(Value::as_array)
            .ok_or_else(|| refuse(format!("{declared} lists no conjuncts of {key}")))?;
        if !conjuncts
            .iter()
            .any(|listed| listed.as_str() == Some(invariant))
        {
            return Err(refuse(format!(
                "{invariant} is no Safety conjunct of {key} in {declared}"
            )));
        }
        if !operator(invariant) {
            return Err(refuse(format!(
                "{invariant} of {declared} is no TLA+ operator name"
            )));
        }
        if ["TypeOK", "Safety"].contains(&invariant) {
            return Err(refuse(format!(
                "{invariant} of {declared} is no single conjunct: the judge checks TypeOK \
                 beside it, and Safety is their conjunction"
            )));
        }
        Ok(Selectors {
            model: name.to_owned(),
            invariant: invariant.to_owned(),
        })
    }

    pub fn invariant(&self) -> &str {
        &self.invariant
    }

    /// `checked()` returns TLC's `-config` path relative to `tla/`. Distinct conjuncts produce
    /// distinct `-config` arguments.
    pub fn checked(&self) -> String {
        format!("{}.{}.judge.cfg", self.model, self.invariant)
    }

    pub fn module(&self) -> String {
        format!("{}MC", self.model)
    }

    /// `prepare` derives `tla/<Model>.<NAME>.judge.cfg` from the copy's `tla/<Model>.cfg`. It
    /// requires `tla/` to be a directory that holds regular files alone, and it rejects entries
    /// whose names end in `.class` or `.jar`.
    pub fn prepare(&self, tree: &Path) -> Judged<()> {
        let dir = tree.join("tla");
        let fail = |error: std::io::Error| refuse(format!("{}: {error}", dir.display()));
        if !fs::symlink_metadata(&dir).map_err(fail)?.is_dir() {
            return Err(refuse("the copy's tla is no directory"));
        }
        for entry in fs::read_dir(&dir).map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let kind = entry.file_type().map_err(fail)?;
            let name = entry.file_name();
            let named = name.to_string_lossy();
            let java = named.ends_with(".class") || named.ends_with(".jar");
            if java || !kind.is_file() {
                return Err(refuse(format!(
                    "the copy's tla/{named} is a directory, a link, a Java class or jar, or no \
                     regular file"
                )));
            }
        }
        let text = ledger::text(&dir.join(format!("{}.cfg", self.model)))?;
        phase::write(
            &dir.join(self.checked()),
            &configuration(&text, &self.invariant)?,
        )
    }

    pub fn sany(&self, java: &str, jar: &str) -> Judged<Vec<String>> {
        let module = format!("{}.tla", self.module());
        let (java, jar) = (program(java)?, class_path(jar)?);
        Ok(lanes::words(&[java, "-cp", jar, "tla2sany.SANY", &module]))
    }

    pub fn tlc(&self, java: &str, jar: &str) -> Judged<Vec<String>> {
        let (checked, module) = (self.checked(), format!("{}.tla", self.module()));
        let (java, jar) = (program(java)?, class_path(jar)?);
        Ok(lanes::words(&[
            java,
            "-Xmx4g",
            "-XX:+UseParallelGC",
            "-cp",
            jar,
            "tlc2.TLC",
            "-workers",
            "1",
            "-fp",
            "0",
            "-seed",
            "1",
            "-config",
            &checked,
            &module,
        ]))
    }
}

pub fn plan(
    selected: &BTreeMap<String, String>,
    root: &Path,
    contract: &Contract,
    env: &Environ,
) -> Judged<Plan> {
    let at = contract.file(DECLARED);
    let bytes = ledger::read(&root.join(&at))?;
    let declaration = ledger::parse(&bytes, Path::new(&at))?;
    let selectors = Selectors::parse(selected, &declaration, &at)?;
    let declared = declaration
        .get("jar")
        .and_then(|jar| jar.get("sha256"))
        .and_then(Value::as_str)
        .filter(|sha| {
            sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or_else(|| refuse(format!("{at} declares no jar.sha256")))?;
    let java = tools::tool(env, "JUDGE_JAVA", "java", true)?;
    let jar = tools::tool(env, "JUDGE_TLA_TOOLS_JAR", "tla2tools.jar", false)?;
    let probes = vec![
        Probe {
            name: "java-version",
            tool: "java",
            argv: vec![java.clone(), "-version".to_owned()],
            stream: Stream::Err,
            version: java_version,
            artifact: None,
        },
        Probe {
            name: "jar-manifest",
            tool: "tla2tools",
            argv: extract(&java, &jar)?,
            stream: Stream::File(MANIFEST),
            version: manifest_version,
            artifact: Some(Artifact {
                path: jar.clone(),
                sha256: declared.to_owned(),
            }),
        },
    ];
    let mut read = vec![(at, tree::sha256(&bytes))];
    for source in [
        format!("tla/{}.tla", selectors.module()),
        format!("tla/{}.cfg", selectors.model),
    ] {
        let digest = tree::sha256(&ledger::read(&root.join(&source))?);
        read.push((source, digest));
    }
    Ok(Plan {
        env: Vec::new(),
        read,
        probes,
        installs: Vec::new(),
        located: true,
        binding: None,
        build: Some(selectors.sany(&java, &jar)?),
        run: selectors.tlc(&java, &jar)?,
        dir: "tla",
        check: Check::Tlc(selectors),
    })
}

pub fn class_path(jar: &str) -> Judged<&str> {
    let path = Path::new(jar);
    let wildcard = path.file_name().is_none_or(|name| name == "*");
    if !path.is_absolute() || jar.contains(':') || wildcard {
        return Err(refuse(format!(
            "{jar} is no single absolute Java class path entry"
        )));
    }
    Ok(jar)
}

pub fn program(path: &str) -> Judged<&str> {
    if path.is_empty() || path.starts_with('@') || (path.contains('/') && !path.starts_with('/')) {
        return Err(refuse(format!(
            "{path:?} is no tool path: a bare name or an absolute path"
        )));
    }
    Ok(path)
}

struct Token<'a> {
    line: usize,
    column: usize,
    text: &'a str,
}

pub const LINES: usize = 1 << 16;

pub const TOKENS: usize = 1 << 16;

fn tokens<'a>(lines: &[&'a str]) -> Judged<Vec<Token<'a>>> {
    let mut found = Vec::new();
    for (line, text) in lines.iter().enumerate() {
        let bytes = text.as_bytes();
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let start = at;
            if byte.is_ascii_whitespace() {
                at += 1;
                continue;
            }
            if bytes[at..].starts_with(b"/\\") || bytes[at..].starts_with(b"\\/") {
                at += 2;
                if found.len() == TOKENS {
                    return Err(refuse(format!(
                        "the configuration holds more than {TOKENS} tokens"
                    )));
                }
                found.push(Token {
                    line,
                    column: start,
                    text: &text[start..at],
                });
                continue;
            }
            if bytes[at..].starts_with(b"\\*") {
                break;
            }
            if byte == b'"' {
                at += 1;
                loop {
                    match bytes.get(at) {
                        Some(b'"') => break,
                        Some(b'\\') => at += 2,
                        Some(_) => at += 1,
                        None => {
                            return Err(refuse(format!(
                                "the configuration's line {} holds an unclosed string",
                                line + 1
                            )));
                        }
                    }
                }
                at += 1;
            } else if word(byte) {
                let split = [b"WF_", b"SF_"]
                    .iter()
                    .any(|prefix| bytes[at..].starts_with(*prefix));
                if split {
                    at += 3;
                } else {
                    while bytes.get(at).copied().is_some_and(word) {
                        at += 1;
                    }
                }
            } else {
                let width = text[at..].chars().next().map_or(1, char::len_utf8);
                let next = bytes.get(at + width).copied();
                let operator = byte == b'\\' && next.is_some_and(|b| b.is_ascii_alphanumeric());
                let subscript = next == Some(b'_')
                    && (byte == b']' || byte == b'>' || text[at..].starts_with('\u{27e9}'));
                if operator || subscript {
                    return Err(refuse(format!(
                        "the configuration's line {} holds a token that TLC splits inside a word",
                        line + 1
                    )));
                }
                at += width;
            }
            if found.len() == TOKENS {
                return Err(refuse(format!(
                    "the configuration holds more than {TOKENS} tokens"
                )));
            }
            found.push(Token {
                line,
                column: start,
                text: &text[start..at],
            });
        }
    }
    Ok(found)
}

fn configuration(text: &str, invariant: &str) -> Judged<String> {
    if !operator(invariant) {
        return Err(refuse(format!("{invariant} is no TLA+ operator name")));
    }
    if text.contains("(*") {
        return Err(refuse("the configuration holds a (* block comment"));
    }
    if text
        .match_indices('\r')
        .any(|(at, _)| !text[at + 1..].starts_with('\n'))
    {
        return Err(refuse(
            "the configuration holds a carriage return outside a CRLF line end",
        ));
    }
    let lines: Vec<&str> = text.lines().take(LINES + 1).collect();
    if lines.len() > LINES {
        return Err(refuse(format!(
            "the configuration holds more than {LINES} lines"
        )));
    }
    let tokens = tokens(&lines)?;
    let mut heads: Vec<Option<&str>> = vec![None; lines.len()];
    let mut valued = vec![false; lines.len()];
    let mut busy = vec![false; lines.len()];
    for (at, token) in tokens.iter().enumerate() {
        busy[token.line] = true;
        let checked = ["TypeOK", invariant].contains(&token.text);
        let binds = tokens
            .get(at + 1)
            .is_some_and(|next| ["=", "<", "("].contains(&next.text));
        if checked && binds {
            return Err(refuse(format!(
                "the configuration binds {}, which the judge checks",
                token.text
            )));
        }
        let Some(keyword) = KEYWORDS.iter().copied().find(|key| *key == token.text) else {
            let operand = operator(token.text) || token.text == "TypeOK";
            valued[token.line] |= operand && heads[token.line].is_some();
            continue;
        };
        if token.column != 0 {
            return Err(refuse(format!(
                "the configuration's line {} holds the section keyword {keyword} outside its \
                 first column",
                token.line + 1
            )));
        }
        if PRUNING.contains(&keyword) {
            return Err(refuse(format!(
                "the configuration holds a {keyword} section, which changes the search TLC runs"
            )));
        }
        if CHECKS.contains(&keyword) {
            return Err(refuse(format!(
                "the configuration holds a {keyword} section, a check beside the row's conjunct"
            )));
        }
        heads[token.line] = Some(keyword);
    }
    for (at, head) in heads.iter().enumerate() {
        let Some(keyword @ ("INVARIANT" | "INVARIANTS" | "PROPERTY" | "PROPERTIES")) = *head else {
            continue;
        };
        if !valued[at] {
            return Err(refuse(format!(
                "the configuration's {keyword} header on line {} holds no value",
                at + 1
            )));
        }
        let next = (at + 1..lines.len()).find(|&later| busy[later]);
        if next.is_some_and(|later| heads[later].is_none()) {
            return Err(refuse(format!(
                "the configuration's {keyword} section on line {} continues past its line",
                at + 1
            )));
        }
    }
    let invariants = heads
        .iter()
        .filter(|head| matches!(head, Some("INVARIANT" | "INVARIANTS")))
        .count();
    if invariants != 1 {
        return Err(refuse(format!(
            "the configuration holds {invariants} INVARIANT or INVARIANTS sections"
        )));
    }
    let mut rewritten = String::new();
    for (at, line) in lines.iter().enumerate() {
        match heads[at] {
            Some("INVARIANT" | "INVARIANTS") => {
                rewritten.push_str(&format!("INVARIANTS TypeOK {invariant}\n"));
            }
            Some("PROPERTY" | "PROPERTIES") => {}
            _ => {
                rewritten.push_str(line);
                rewritten.push('\n');
            }
        }
    }
    Ok(rewritten)
}

/// `extract` returns arguments for a JDK `jar` invocation that writes `META-INF/MANIFEST.MF`
/// relative to the process's working directory.
pub fn extract(java: &str, jar: &str) -> Judged<Vec<String>> {
    let (java, jar) = (program(java)?, class_path(jar)?);
    Ok(lanes::words(&[
        java,
        "-m",
        "jdk.jartool/sun.tools.jar.Main",
        "--extract",
        "--file",
        jar,
        MANIFEST,
    ]))
}

fn manifest_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(|piece| {
        let piece = piece.strip_suffix('\r').unwrap_or(piece);
        piece.split('\r')
    })
}

fn implementation_version(line: &str) -> bool {
    line.get(..IMPLEMENTATION_VERSION.len())
        .is_some_and(|name| name.eq_ignore_ascii_case(IMPLEMENTATION_VERSION))
        && line[IMPLEMENTATION_VERSION.len()..].starts_with(':')
}

/// `manifest_version` returns the line and the value of the one `Implementation-Version`
/// attribute in the manifest's main section. It matches the attribute name case-insensitively
/// in ASCII. The value follows `: ` on a single line and holds at least one character.
pub fn manifest_version(text: &str) -> Option<(&str, &str)> {
    let lines: Vec<&str> = manifest_lines(text)
        .take_while(|line| !line.is_empty())
        .collect();
    let mut found = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| implementation_version(line));
    let (at, line) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let version = line[IMPLEMENTATION_VERSION.len()..].strip_prefix(": ")?;
    let folded = lines.get(at + 1).is_some_and(|next| next.starts_with(' '));
    (!folded && !version.is_empty()).then_some((line, version))
}

/// `java_version` returns the first line of `java -version`'s standard error and the quoted
/// version on it.
pub fn java_version(err: &str) -> Option<(&str, &str)> {
    let first = err.lines().next()?;
    let (vendor, rest) = first.split_once(" version \"")?;
    let (version, _) = rest.split_once('"')?;
    let named = !vendor.is_empty() && !vendor.contains(char::is_whitespace);
    (named && !version.is_empty()).then_some((first, version))
}

fn thrown(line: &str) -> bool {
    let named = |rest: &str| {
        rest.strip_prefix(OUT_OF_MEMORY_ERROR)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(':'))
    };
    let threaded = line
        .strip_prefix("Exception in thread \"")
        .and_then(|rest| rest.split_once("\" "))
        .is_some_and(|(_, rest)| named(rest));
    named(line)
        || threaded
        || line.strip_prefix("Caused by: ").is_some_and(named)
        || line.strip_prefix("The exception was a ").is_some_and(named)
        || line
            .strip_prefix("Exception: ")
            .and_then(|rest| rest.strip_prefix(OUT_OF_MEMORY_ERROR))
            .is_some_and(|tail| {
                tail.strip_prefix(" thrown from the UncaughtExceptionHandler in thread \"")
                    .is_some_and(|rest| rest.ends_with('"'))
            })
}

fn starved(out: &str, err: &str) -> bool {
    let both = || out.lines().chain(err.lines());
    both().any(|line| line.starts_with(OUT_OF_MEMORY) || line == INITIAL_OUT_OF_MEMORY)
        || both().any(thrown)
}

/// `sany` returns `Outcome::Incomplete` when `starved(out, err)` is true. Otherwise it refuses
/// the module where a line of either stream starts, after its indent, with `*** Errors:`,
/// `***Parse Error***` or `Fatal errors`, and passes it at exit 0 with the exact standard
/// output line `Semantic processing of module <module>`.
pub fn sany(code: i32, out: &str, err: &str, module: &str) -> Judged<()> {
    if starved(out, err) {
        return Err(Verdict::new(
            Outcome::Incomplete,
            "SANY ran out of Java heap memory",
        ));
    }
    let processed = format!("Semantic processing of module {module}");
    let errors = out.lines().chain(err.lines()).find(|line| {
        let line = line.trim_start();
        ["*** Errors:", "***Parse Error***", "Fatal errors"]
            .iter()
            .any(|mark| line.starts_with(mark))
    });
    match errors {
        None if code == 0 && out.lines().any(|line| line == processed) => Ok(()),
        Some(line) => Err(refuse(format!("SANY refused {module}: {}", line.trim()))),
        None if code != 0 => Err(refuse(format!(
            "SANY exited {code} on {module} with no error line"
        ))),
        None => Err(refuse(format!(
            "SANY exited {code} without the line `{processed}`"
        ))),
    }
}

fn summary(line: &str) -> Option<Option<u64>> {
    let (generated, rest) = line.split_once(" states generated, ")?;
    let number = |digits: &str| {
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse::<u64>().ok())
            .flatten()
    };
    let (distinct, left) = rest.split_once(" distinct states found, ")?;
    if generated.is_empty() || !generated.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let drained = left
        .strip_suffix(" states left on queue.")
        .and_then(|left| {
            let (generated, distinct) = (number(generated)?, number(distinct)?);
            (number(left)? == 0 && distinct <= generated).then_some(distinct)
        });
    Some(drained)
}

fn violated<'a>(line: &'a str, invariant: &str) -> Option<&'a str> {
    let rest = line.strip_prefix("Error: Invariant ")?;
    let name = rest
        .strip_suffix(" is violated.")
        .or_else(|| rest.strip_suffix(" is violated by the initial state:"))?;
    ["TypeOK", invariant].contains(&name).then_some(name)
}

pub fn verdict(code: i32, out: &str, err: &str, selectors: &Selectors) -> Verdict {
    let invariant = selectors.invariant.as_str();
    if starved(out, err) {
        return Verdict::new(Outcome::Incomplete, "TLC ran out of Java heap memory");
    }
    let constant = out.lines().chain(err.lines()).find(|line| {
        line.strip_prefix("Warning: The invariant ")
            .is_some_and(|rest| rest.contains(" is a constant-level formula"))
    });
    if let Some(line) = constant {
        return refuse(format!(
            "TLC evaluated a listed invariant on no state: {line}"
        ));
    }
    if let Some(line) = err.lines().find(|line| line.starts_with("Error:")) {
        return refuse(format!("TLC printed an error on standard error: {line}"));
    }
    if let Some(line) = err.lines().find(|line| summary(line).is_some()) {
        return refuse(format!(
            "TLC printed a count line on standard error: {line}"
        ));
    }
    let errors: Vec<&str> = out
        .lines()
        .filter(|line| line.starts_with("Error:") && *line != TRACE)
        .take(2)
        .collect();
    let completed = out
        .lines()
        .filter(|line| *line == COMPLETED)
        .take(2)
        .count();
    let totals: Vec<Option<u64>> = out.lines().filter_map(summary).take(2).collect();
    let traced = out.lines().any(|line| line == TRACE);
    let named = match errors[..] {
        [line] => violated(line, invariant),
        _ => None,
    };
    match (code, errors.as_slice(), completed, totals.as_slice(), named) {
        (0, [], 1, [Some(0)], _) if !traced => Verdict::new(
            Outcome::Mismatch,
            "unmet witness: TLC's search reached no distinct state",
        ),
        (0, [], 1, [Some(distinct)], _) if !traced => Verdict::new(
            Outcome::Credited,
            format!("TLC checked TypeOK and {invariant} over {distinct} distinct states"),
        ),
        (SAFETY_VIOLATION, [_], 0, _, Some(name)) => Verdict::new(
            Outcome::Mismatch,
            format!("TLC: invariant {name} is violated"),
        ),
        (DEADLOCK, ["Error: Deadlock reached."], 0, _, _) => {
            Verdict::new(Outcome::Mismatch, "TLC: deadlock reached")
        }
        (code, errors, ..) => refuse(format!(
            "TLC exited {code} with output outside its decision lines: {}",
            errors.first().unwrap_or(&"no error line")
        )),
    }
}

#[cfg(test)]
#[path = "tlc_tests.rs"]
pub(crate) mod tests;
