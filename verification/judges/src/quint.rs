#![doc = include_str!("quint.md")]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::lanes::{self, Check, Environ, Plan, Probe, Stream};
use crate::{Judged, Outcome, Verdict, ledger, refuse, tools, tree};

pub const STATEMENTS: &str = "verification/statements/";

pub const LOCK: &str = "verification/quint/package-lock.json";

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

fn case_file(case: &str) -> bool {
    case.strip_prefix(STATEMENTS)
        .and_then(|file| file.strip_suffix(".qnt"))
        .is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

impl Selectors {
    /// `--case` must name a regular file directly under `root/verification/statements/`.
    pub fn parse(selected: &BTreeMap<String, String>, root: &Path) -> Judged<Selectors> {
        let chosen = |flag: &str| lanes::selected(selected, flag);
        let (case, main, invariant) = (chosen("--case"), chosen("--main"), chosen("--invariant"));
        let (seed, samples, steps) = (
            chosen("--seed"),
            chosen("--max-samples"),
            chosen("--max-steps"),
        );
        if !case_file(case) {
            return Err(refuse(format!(
                "--case {case} is not a file {STATEMENTS}<name>.qnt"
            )));
        }
        for dir in ["verification", STATEMENTS.trim_end_matches('/')] {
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
        Ok(Selectors {
            case: case.to_owned(),
            main: main.to_owned(),
            invariant: invariant.to_owned(),
            seed: seed.to_owned(),
            samples,
            steps: steps.to_owned(),
        })
    }

    pub fn run(&self, quint: &str) -> Vec<String> {
        let samples = self.samples.to_string();
        lanes::words(&[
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
        ])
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

pub fn plan(selected: &BTreeMap<String, String>, root: &Path, env: &Environ) -> Judged<Plan> {
    let selectors = Selectors::parse(selected, root)?;
    let case = tree::sha256(&ledger::read(&root.join(&selectors.case))?);
    let node = tools::tool(env, "JUDGE_NODE", "node", true)?;
    let quint = tools::tool(env, "JUDGE_QUINT", "quint", true)?;
    let overrides = if node.contains('/') {
        let path = tools::search_path(env)?.unwrap_or_default();
        vec![("PATH".to_owned(), search(&node, &path)?)]
    } else {
        Vec::new()
    };
    let probe = |name, tool, argv: &str, version| Probe {
        name,
        tool,
        argv: vec![argv.to_owned(), "--version".to_owned()],
        stream: Stream::Out,
        version,
        artifact: None,
    };
    Ok(Plan {
        env: overrides,
        read: vec![(selectors.case.clone(), case)],
        probes: vec![
            probe("node-version", "node", &node, node_version),
            probe("quint-version", "quint", &quint, quint_version),
        ],
        build: None,
        run: selectors.run(&quint),
        dir: "",
        inputs: vec![
            selectors.case.clone(),
            "quint/*.qnt".to_owned(),
            LOCK.to_owned(),
        ],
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

fn witnessed(line: &str, invariant: &str) -> Option<(u64, u64)> {
    let rest = line
        .strip_prefix(invariant)?
        .strip_prefix(" was witnessed in ")?;
    let (hit, rest) = rest.split_once(" trace(s) out of ")?;
    let (explored, _) = rest.split_once(" explored (")?;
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
    let passed = (count(out, PASSED), count(err, PASSED));
    let flagged = (count(out, "[violation]"), count(err, "[violation]"));
    let witnesses: Vec<&str> = out.lines().filter(|line| reported(line)).take(2).collect();
    let counted = match witnesses[..] {
        [line] => witnessed(line, invariant),
        _ => None,
    };
    let counted = counted.filter(|(_, explored)| *explored <= samples);
    let found = count(out, FOUND);
    let lines = (out_errors.as_slice(), err_errors.as_slice());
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
