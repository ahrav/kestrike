#![doc = include_str!("quint.md")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use crate::lanes::{self, Check, Contract, Environ, Install, Plan, Probe, Stream};
use crate::{Judged, Outcome, Verdict, ledger, refuse, tools, tree};

pub const STATEMENTS: &str = "statements/";

/// A case module and the modules it imports, transitively, may import only files
/// `quint/<name>.qnt`.
pub const MODELS: &str = "quint/";

pub const IMPORT: usize = 4096;

pub const IMPORTS: usize = 1024;

pub const SELECTORS: [&str; 6] = [
    "--case",
    "--main",
    "--invariant",
    "--seed",
    "--max-samples",
    "--max-steps",
];

pub const PASSED: &str = "[ok] No violation found (";

pub const FOUND: &str = "[violation] Found an issue (";

pub const VIOLATED: &str = "error: Invariant violated";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selectors {
    case: String,
    main: String,
    invariant: String,
    seed: String,
    samples: u64,
    steps: String,
    read: Vec<(String, String)>,
}

fn name(word: &str) -> bool {
    let mut chars = word.chars();
    let named = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    named && !["true", "false"].contains(&word)
}

/// `SAFE` caps `--max-samples` and `--max-steps` at JavaScript's `Number.MAX_SAFE_INTEGER`.
const SAFE: u64 = (1 << 53) - 1;

fn decimal(word: &str) -> Option<u64> {
    let canonical = !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_digit())
        && (word == "0" || !word.starts_with('0'));
    canonical.then(|| word.parse().ok()).flatten()
}

fn bounded(option: &str, value: &str, most: u64) -> Judged<u64> {
    decimal(value).filter(|number| *number <= most).ok_or_else(|| {
        refuse(format!(
            "{option} {value} is no decimal number from 0 to {most} without a sign or a leading \
             zero"
        ))
    })
}

fn case_file(case: &str, statements: &str) -> bool {
    case.strip_prefix(statements).is_some_and(stem)
}

fn stem(file: &str) -> bool {
    file.strip_suffix(".qnt").is_some_and(|stem| {
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// `VALUES` are the declaration keywords the judge accepts for the invariant; `OTHERS` are the
/// declaration keywords it refuses.
const VALUES: [&str; 2] = ["val", "def"];

const OTHERS: [&str; 6] = ["action", "temporal", "run", "var", "const", "nondet"];

#[derive(Default)]
struct Declared {
    value: bool,
    other: Option<&'static str>,
    imports: BTreeSet<String>,
    modules: BTreeSet<String>,
}

fn int(word: &str) -> bool {
    let grouped = |digits: &str, hex: bool| {
        digits.split('_').all(|group| {
            !group.is_empty()
                && group.bytes().all(|b| {
                    if hex {
                        b.is_ascii_hexdigit()
                    } else {
                        b.is_ascii_digit()
                    }
                })
        })
    };
    match word.strip_prefix("0x") {
        Some(hex) => grouped(hex, true),
        None => word == "0" || (!word.starts_with('0') && grouped(word, false)),
    }
}

/// An import path is relative to the importing file's directory and must resolve to
/// `quint/<name>.qnt`.
fn resolve(file: &str, from: &str) -> Judged<String> {
    if from.len() > IMPORT {
        return Err(refuse(format!(
            "{file} imports a path of more than {IMPORT} bytes"
        )));
    }
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    let imported = format!("{from}.qnt");
    for part in imported.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(refuse(format!(
                        "{file} imports \"{from}\", which leaves the tree"
                    )));
                }
            }
            part => parts.push(part),
        }
    }
    let resolved = parts.join("/");
    if !resolved.strip_prefix(MODELS).is_some_and(stem) {
        return Err(refuse(format!(
            "{file} imports \"{from}\", which resolves to {resolved}, not a file \
             {MODELS}<name>.qnt"
        )));
    }
    Ok(resolved)
}

/// `scan` reads one Quint file outside its comments and strings. It records whether a `VALUES`
/// keyword declares `invariant`, keeps the first `OTHERS` keyword that does, and resolves the
/// string after each `from` as an import.
fn scan(file: &str, text: &str, invariant: &str) -> Judged<Declared> {
    if text.starts_with("#!") {
        return Err(refuse(format!(
            "{file} opens with a #! line, which Quint reads as one token"
        )));
    }
    if text
        .match_indices('\r')
        .any(|(at, _)| !text[at + 1..].starts_with('\n'))
    {
        return Err(refuse(format!(
            "{file} holds a carriage return outside a CRLF line end, which Quint reads as a \
             line end"
        )));
    }
    let bytes = text.as_bytes();
    let mut declared = Declared::default();
    let mut last: Option<&str> = None;
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let rest = &text[at..];
        let unclosed = |what: &str| refuse(format!("{file} holds an unclosed {what}"));
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(body) = rest.strip_prefix("/*") {
            at += 2 + body.find("*/").ok_or_else(|| unclosed("block comment"))? + 2;
        } else if let Some(body) = rest.strip_prefix('"') {
            let end = body.find('"').ok_or_else(|| unclosed("string"))?;
            if last == Some("from") {
                let resolved = resolve(file, &body[..end])?;
                if !declared.imports.contains(&resolved) && declared.imports.len() >= IMPORTS {
                    return Err(refuse(format!("{file} imports more than {IMPORTS} files")));
                }
                declared.imports.insert(resolved);
            }
            last = None;
            at += end + 2;
        } else if byte.is_ascii_digit() {
            let end = rest
                .bytes()
                .position(|b| !b.is_ascii_alphanumeric() && b != b'_')
                .unwrap_or(rest.len());
            if !int(&rest[..end]) {
                return Err(refuse(format!(
                    "{file} holds {}, which is no Quint number and which Quint reads as a \
                     number and a name",
                    &rest[..end]
                )));
            }
            last = None;
            at += end;
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            let end = rest
                .bytes()
                .position(|b| !b.is_ascii_alphanumeric() && b != b'_')
                .unwrap_or(rest.len());
            let word = &rest[..end];
            if last == Some("module") {
                declared.modules.insert(word.to_owned());
            }
            if word == invariant {
                let kind = last.and_then(|key| OTHERS.iter().find(|other| **other == key));
                declared.other = declared.other.or(kind.copied());
                declared.value |= last.is_some_and(|key| VALUES.contains(&key));
            }
            last = Some(word);
            at += end;
        } else {
            if !byte.is_ascii_whitespace() {
                last = None;
            }
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    Ok(declared)
}

/// `declaration` checks the case module and its transitive imports. Each imported module must
/// be a regular file at `quint/<name>.qnt`, one of the files must declare `invariant`, and
/// every declaration of that name must use `val` or `def`.
fn declaration(
    root: &Path,
    case: &str,
    main: &str,
    invariant: &str,
) -> Judged<Vec<(String, String)>> {
    let mut pending = vec![case.to_owned()];
    let mut seen = BTreeSet::from([case.to_owned()]);
    let mut read = Vec::new();
    let mut value = false;
    while let Some(file) = pending.pop() {
        let bytes = ledger::read(&root.join(&file))?;
        let text =
            std::str::from_utf8(&bytes).map_err(|_| refuse(format!("{file} is not UTF-8")))?;
        let declared = scan(&file, text, invariant)?;
        if file == case && !declared.modules.contains(main) {
            return Err(refuse(format!(
                "--main {main} is no module that {case} declares"
            )));
        }
        read.push((file.clone(), tree::sha256(&bytes)));
        if let Some(kind) = declared.other {
            return Err(refuse(format!(
                "--invariant {invariant} is declared by {kind} in {file}, not by val or def \
                 alone"
            )));
        }
        value |= declared.value;
        for import in declared.imports {
            if !seen.insert(import.clone()) {
                continue;
            }
            let models = MODELS.trim_end_matches('/');
            if !fs::symlink_metadata(root.join(models)).is_ok_and(|meta| meta.is_dir()) {
                return Err(refuse(format!("{models} is no directory of the tree")));
            }
            let regular = fs::symlink_metadata(root.join(&import)).is_ok_and(|meta| meta.is_file());
            if !regular {
                return Err(refuse(format!(
                    "{file} imports {import}, which is no regular file of the tree"
                )));
            }
            pending.push(import);
        }
    }
    if !value {
        return Err(refuse(format!(
            "--invariant {invariant} is declared by no val or def of {case} or the files it \
             imports"
        )));
    }
    Ok(read)
}

impl Selectors {
    /// `--case` must name a regular file directly under `root/verification/statements/`.
    pub fn parse(
        selected: &BTreeMap<String, String>,
        root: &Path,
        statements: &str,
    ) -> Judged<Selectors> {
        let chosen = |flag: &str| lanes::selected(selected, flag);
        let (case, main, invariant) = (chosen("--case"), chosen("--main"), chosen("--invariant"));
        let (seed, samples, steps) = (
            chosen("--seed"),
            chosen("--max-samples"),
            chosen("--max-steps"),
        );
        if !case_file(case, statements) {
            return Err(refuse(format!(
                "--case {case} is not a file {statements}<name>.qnt"
            )));
        }
        let dirs = statements
            .match_indices('/')
            .map(|(at, _)| &statements[..at])
            .filter(|dir| !dir.is_empty());
        for dir in dirs {
            if !fs::symlink_metadata(root.join(dir)).is_ok_and(|meta| meta.is_dir()) {
                return Err(refuse(format!("{dir} is no directory of the tree")));
            }
        }
        if !root
            .join(case)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file())
        {
            return Err(refuse(format!(
                "--case {case} is no regular file of the tree"
            )));
        }
        for (option, value) in [("--main", main), ("--invariant", invariant)] {
            if !name(value) {
                return Err(refuse(format!(
                    "{option} {value} is no Quint name other than a Boolean literal"
                )));
            }
        }
        bounded("--seed", seed, u64::MAX)?;
        bounded("--max-steps", steps, SAFE)?;
        let samples = bounded("--max-samples", samples, SAFE)?;
        if samples == 0 {
            return Err(refuse("--max-samples 0 runs no sample"));
        }
        let read = declaration(root, case, main, invariant)?;
        Ok(Selectors {
            case: case.to_owned(),
            main: main.to_owned(),
            invariant: invariant.to_owned(),
            seed: seed.to_owned(),
            samples,
            steps: steps.to_owned(),
            read,
        })
    }

    pub fn read(&self) -> &[(String, String)] {
        &self.read
    }

    pub fn prepare(&self, tree: &Path) -> Judged<()> {
        declaration(tree, &self.case, &self.main, &self.invariant).map(drop)
    }

    pub fn run(&self, quint: &str) -> Judged<Vec<String>> {
        let quint = crate::tlc::program(quint)?;
        let samples = self.samples.to_string();
        Ok(lanes::words(&[
            quint,
            "run",
            &self.case,
            "--main",
            &self.main,
            "--backend",
            "typescript",
            "--seed",
            &self.seed,
            "--max-samples",
            &samples,
            "--max-steps",
            &self.steps,
            "--invariant",
            &self.invariant,
            "--witnesses",
            &self.invariant,
            "--verbosity",
            "1",
        ]))
    }
}

/// `quint` runs under the first `node` on `PATH`, so `search` puts the probed `node`'s
/// directory first.
pub fn search(node: &str, path: &str) -> Judged<String> {
    let named = Path::new(node).file_name().and_then(|name| name.to_str());
    if named != Some("node") {
        return Err(refuse(format!(
            "{node} is not named node, the name quint's #! line starts"
        )));
    }
    let dir = Path::new(node)
        .parent()
        .filter(|dir| dir.is_absolute())
        .and_then(Path::to_str)
        .filter(|dir| !dir.contains(':'))
        .ok_or_else(|| refuse(format!("{node} has no absolute directory to put on PATH")))?;
    Ok(if path.is_empty() {
        dir.to_owned()
    } else {
        format!("{dir}:{path}")
    })
}

pub const INSTALL: &str = "quint-install";

pub const LAUNCH: &str = "#!/usr/bin/env node";

pub fn plan(
    selected: &BTreeMap<String, String>,
    root: &Path,
    contract: &Contract,
    env: &Environ,
) -> Judged<Plan> {
    let selectors = Selectors::parse(selected, root, &contract.file(STATEMENTS))?;
    let node = tools::tool(env, "JUDGE_NODE", "node", true)?;
    let overrides = if node.contains('/') {
        let path = tools::search_path(env)?.unwrap_or_default();
        vec![("PATH".to_owned(), search(&node, &path)?)]
    } else {
        Vec::new()
    };
    let phases = |key: &str| match (key, overrides.first()) {
        ("PATH", Some((_, path))) => Some(OsString::from(path)),
        _ => env(key),
    };
    let quint = tools::tool(&phases, "JUDGE_QUINT", "quint", true)?;
    let probe = |name, tool, argv: &str, version| Probe {
        name,
        tool,
        argv: vec![argv.to_owned(), "--version".to_owned()],
        stream: Stream::Out,
        version,
        artifact: None,
    };
    Ok(Plan {
        env: overrides.clone(),
        read: selectors.read().to_vec(),
        probes: vec![
            probe("node-version", "node", &node, node_version),
            probe("quint-version", "quint", &quint, quint_version),
        ],
        installs: vec![Install {
            tool: INSTALL,
            start: quint.clone(),
            first: LAUNCH,
        }],
        located: true,
        binding: None,
        build: None,
        run: selectors.run(&quint)?,
        dir: "",
        check: Check::Quint(selectors),
    })
}

fn one_line(out: &str) -> Option<&str> {
    out.strip_suffix('\n')
        .filter(|line| !line.is_empty() && !line.contains(char::is_whitespace))
}

pub fn node_version(out: &str) -> Option<(&str, &str)> {
    let line = one_line(out)?;
    Some((line, line.strip_prefix('v')?))
}

pub fn quint_version(out: &str) -> Option<(&str, &str)> {
    one_line(out).map(|line| (line, line))
}

fn reported(line: &str) -> bool {
    line.split_once(" was witnessed in ")
        .is_some_and(|(head, _)| name(head))
}

fn closed<'a>(line: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    line.strip_prefix(prefix)?
        .strip_suffix(suffix)
        .filter(|body| !body.is_empty())
}

fn witnessed(line: &str, invariant: &str) -> Option<(u64, u64)> {
    let rest = line
        .strip_prefix(invariant)?
        .strip_prefix(" was witnessed in ")?;
    let (hit, rest) = rest.split_once(" trace(s) out of ")?;
    let (explored, share) = rest.split_once(" explored (")?;
    closed(share, "", "%)")?;
    let (hit, explored) = (decimal(hit)?, decimal(explored)?);
    (hit <= explored).then_some((hit, explored))
}

pub fn verdict(code: i32, out: &str, err: &str, selectors: &Selectors) -> Verdict {
    let (invariant, samples) = (selectors.invariant.as_str(), selectors.samples);
    let typed = out
        .lines()
        .chain(err.lines())
        .find(|line| line.trim_start().starts_with("Error [QNT"));
    if let Some(line) = typed {
        return refuse(format!("Quint reported an error: {}", line.trim()));
    }
    let banner = out
        .lines()
        .chain(err.lines())
        .find(|line| line.starts_with("[error]"));
    if let Some(line) = banner {
        return refuse(format!("Quint printed an error result: {line}"));
    }
    if let Some(line) = err.lines().find(|line| reported(line)) {
        return refuse(format!(
            "Quint printed a witness line on standard error: {line}"
        ));
    }
    let count = |text: &str, prefix: &str| {
        text.lines()
            .filter(|line| line.starts_with(prefix))
            .take(2)
            .count()
    };
    let errors = |text| -> Vec<&str> {
        let lines = str::lines(text);
        lines
            .filter(|line| line.starts_with("error:"))
            .take(2)
            .collect()
    };
    let (out_errors, err_errors) = (errors(out), errors(err));
    let whole = |tag: &str, prefix: &str| {
        out.lines()
            .chain(err.lines())
            .filter(|line| line.starts_with(tag))
            .all(|line| closed(line, prefix, ").").is_some())
    };
    let passed = (count(out, "[ok]"), count(err, "[ok]"));
    let flagged = (count(out, "[violation]"), count(err, "[violation]"));
    let decided = whole("[ok]", PASSED) && whole("[violation]", FOUND);
    let witnesses: Vec<&str> = out.lines().filter(|line| reported(line)).take(2).collect();
    let counted = match witnesses[..] {
        [line] => witnessed(line, invariant),
        _ => None,
    };
    let counted = counted.filter(|(_, explored)| *explored <= samples);
    let found = count(out, FOUND);
    let lines = (out_errors.as_slice(), err_errors.as_slice());
    if !decided {
        return refuse(format!(
            "Quint exited {code} with a result line cut before its end"
        ));
    }
    match (code, passed, flagged, found, lines, counted) {
        (0, (1, 0), (0, 0), _, ([], []), Some((_, explored))) if explored != samples => {
            Verdict::new(
                Outcome::Mismatch,
                format!("unmet witness: Quint explored {explored} traces of {samples}"),
            )
        }
        (0, (1, 0), (0, 0), _, ([], []), Some((hit, _))) if hit != samples => Verdict::new(
            Outcome::Mismatch,
            format!("unmet witness: Quint's witness count is {hit} of {samples} traces"),
        ),
        (0, (1, 0), (0, 0), _, ([], []), Some(_)) => Verdict::new(
            Outcome::Credited,
            format!(
                "Quint: {invariant} was witnessed in {samples} trace(s) out of {samples} explored"
            ),
        ),
        (1, (0, 0), (1, 0), 1, ([], [VIOLATED]), _) => Verdict::new(
            Outcome::Mismatch,
            format!("Quint: invariant {invariant} is violated"),
        ),
        _ => refuse(format!(
            "Quint exited {code} with output outside its decision lines: {}",
            crate::verdict::first_error(err)
        )),
    }
}

#[cfg(test)]
#[path = "quint_tests.rs"]
pub(crate) mod tests;
