#![doc = include_str!("quint.md")]

use std::collections::BTreeMap;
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
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn decimal(word: &str) -> Option<u64> {
    let canonical = !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_digit())
        && (word == "0" || !word.starts_with('0'));
    canonical.then(|| word.parse().ok()).flatten()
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
                return Err(refuse(format!("{option} {value} is no Quint name")));
            }
        }
        let number = |option: &str, value: &str| {
            decimal(value).ok_or_else(|| refuse(format!("{option} {value} is no decimal number")))
        };
        number("--seed", seed)?;
        number("--max-steps", steps)?;
        let samples = number("--max-samples", samples)?;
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

    pub fn case(&self) -> &str {
        &self.case
    }

    pub fn invariant(&self) -> &str {
        &self.invariant
    }

    pub fn run(&self, quint: &str) -> Vec<String> {
        let samples = self.samples.to_string();
        [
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
        ]
        .map(str::to_owned)
        .to_vec()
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
        .and_then(Path::to_str)
        .filter(|dir| !dir.is_empty() && !dir.contains(':'))
        .ok_or_else(|| refuse(format!("{node} has no directory to put on PATH")))?;
    Ok(if path.is_empty() {
        dir.to_owned()
    } else {
        format!("{dir}:{path}")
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

fn witnessed(line: &str, invariant: &str) -> Option<(u64, u64)> {
    let rest = line
        .strip_prefix(invariant)?
        .strip_prefix(" was witnessed in ")?;
    let (hit, rest) = rest.split_once(" trace(s) out of ")?;
    let (explored, _) = rest.split_once(" explored (")?;
    Some((decimal(hit)?, decimal(explored)?))
}

pub fn verdict(code: i32, out: &str, err: &str, selectors: &Selectors) -> Verdict {
    let (invariant, samples) = (selectors.invariant.as_str(), selectors.samples);
    let typed = out
        .lines()
        .chain(err.lines())
        .find(|line| line.trim_start().starts_with("Error [QNT"));
    if let Some(line) = typed {
        return refuse(format!(
            "Quint reported a parse or type error: {}",
            line.trim()
        ));
    }
    let count = |prefix: &str| out.lines().filter(|line| line.starts_with(prefix)).count();
    let violated = err.lines().any(|line| line == VIOLATED);
    let witnesses: Vec<&str> = out
        .lines()
        .filter(|line| line.contains(" was witnessed in "))
        .collect();
    let counted = match witnesses[..] {
        [line] => witnessed(line, invariant),
        _ => None,
    };
    match (code, count(PASSED), count(FOUND), violated, counted) {
        (0, 1, 0, false, Some((hit, explored))) => {
            if explored != samples {
                Verdict::new(
                    Outcome::Mismatch,
                    format!("Quint explored {explored} traces of {samples}"),
                )
            } else if hit != samples {
                Verdict::new(
                    Outcome::Mismatch,
                    format!("Quint: {invariant} was witnessed in {hit} traces of {samples}"),
                )
            } else {
                Verdict::new(
                    Outcome::Credited,
                    format!(
                        "Quint: {invariant} was witnessed in {samples} trace(s) out of {samples} explored"
                    ),
                )
            }
        }
        (1, 0, 1, true, _) => Verdict::new(
            Outcome::Mismatch,
            format!("Quint: invariant {invariant} is violated"),
        ),
        _ => refuse(format!(
            "Quint exited {code} with no verdict line: {}",
            crate::verdict::first_error(err)
        )),
    }
}

#[cfg(test)]
#[path = "quint_tests.rs"]
pub(crate) mod tests;
