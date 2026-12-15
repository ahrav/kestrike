#![doc = include_str!("tlc.md")]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use serde_json::Value;

use crate::lanes::{self, Artifact, Check, Environ, Plan, Probe, Stream};
use crate::{Judged, Outcome, Verdict, ledger, phase, refuse, tools, tree};

pub const DECLARATION: &str = "verification/tlc/expected.json";

pub const SELECTORS: [&str; 3] = ["--model", "--config", "--invariant"];

pub const COMPLETED: &str = "Model checking completed. No error has been found.";

pub const OUT_OF_MEMORY: &str = "Error: Java ran out of memory.";

const TRACE: &str = "Error: The behavior up to this point is:";

pub const MANIFEST: &str = "META-INF/MANIFEST.MF";

const SAFETY_VIOLATION: i32 = 12;

const DEADLOCK: i32 = 11;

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

impl Selectors {
    pub fn parse(selected: &BTreeMap<String, String>, declaration: &Value) -> Judged<Selectors> {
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
            .ok_or_else(|| refuse(format!("{DECLARATION} lists no conjuncts of {key}")))?;
        if !conjuncts
            .iter()
            .any(|listed| listed.as_str() == Some(invariant))
        {
            return Err(refuse(format!(
                "{invariant} is no Safety conjunct of {key} in {DECLARATION}"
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

    /// `checked()` returns TLC's `-config` path relative to `tla/`.
    pub fn checked(&self) -> String {
        format!("{}.judge.cfg", self.model)
    }

    pub fn module(&self) -> String {
        format!("{}MC", self.model)
    }

    /// `prepare` writes `tla/<Model>.judge.cfg` into `tree` from the copy's own configuration.
    pub fn prepare(&self, tree: &Path) -> Judged<()> {
        let dir = tree.join("tla");
        let text = ledger::text(&dir.join(format!("{}.cfg", self.model)))?;
        phase::write(
            &dir.join(self.checked()),
            &configuration(&text, &self.invariant)?,
        )
    }

    pub fn sany(&self, java: &str, jar: &str) -> Vec<String> {
        let module = format!("{}.tla", self.module());
        [java, "-cp", jar, "tla2sany.SANY", &module]
            .map(str::to_owned)
            .to_vec()
    }

    pub fn tlc(&self, java: &str, jar: &str) -> Vec<String> {
        let (checked, module) = (self.checked(), format!("{}.tla", self.module()));
        [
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
        ]
        .map(str::to_owned)
        .to_vec()
    }
}

fn jar(env: &Environ) -> Judged<String> {
    let named = tools::named(env, "JUDGE_TLA_TOOLS_JAR", "tla2tools.jar")?;
    if named.contains('/') {
        return Ok(named);
    }
    let path = tools::search_path(env)?;
    let Ok(found) = tools::located(&named, Some(OsStr::new(&path)), false) else {
        return Ok(named);
    };
    found
        .to_str()
        .filter(|_| found.is_absolute())
        .map(str::to_owned)
        .ok_or_else(|| {
            refuse(format!(
                "{} on PATH is no absolute UTF-8 path",
                found.display()
            ))
        })
}

pub fn plan(selected: &BTreeMap<String, String>, root: &Path, env: &Environ) -> Judged<Plan> {
    let bytes = ledger::read(&root.join(DECLARATION))?;
    let declaration = ledger::parse(&bytes, Path::new(DECLARATION))?;
    let selectors = Selectors::parse(selected, &declaration)?;
    let declared = declaration
        .get("jar")
        .and_then(|jar| jar.get("sha256"))
        .and_then(Value::as_str)
        .filter(|sha| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| refuse(format!("{DECLARATION} declares no jar.sha256")))?;
    let java = tools::named(env, "JUDGE_JAVA", "java")?;
    let jar = jar(env)?;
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
            argv: extract(&java, &jar),
            stream: Stream::File(MANIFEST),
            version: manifest_version,
            artifact: Some(Artifact {
                path: jar.clone(),
                sha256: declared.to_owned(),
            }),
        },
    ];
    Ok(Plan {
        env: Vec::new(),
        read: vec![(DECLARATION.to_owned(), tree::sha256(&bytes))],
        probes,
        build: Some(selectors.sany(&java, &jar)),
        run: selectors.tlc(&java, &jar),
        dir: "tla",
        inputs: vec!["tla/".to_owned(), DECLARATION.to_owned()],
        check: Check::Tlc(selectors),
    })
}

const KEYWORDS: &[&str] = &[
    "CONSTANT",
    "CONSTANTS",
    "INIT",
    "NEXT",
    "SPECIFICATION",
    "INVARIANT",
    "INVARIANTS",
    "PROPERTY",
    "PROPERTIES",
    "CONSTRAINT",
    "CONSTRAINTS",
    "ACTION_CONSTRAINT",
    "ACTION_CONSTRAINTS",
    "SYMMETRY",
    "VIEW",
    "CHECK_DEADLOCK",
    "POSTCONDITION",
    "ALIAS",
];

fn header(line: &str) -> Option<&str> {
    let word = line.split_whitespace().next()?;
    (!line.starts_with(char::is_whitespace) && KEYWORDS.contains(&word)).then_some(word)
}

fn stray(line: &str) -> bool {
    let code = line.split("\\*").next().unwrap_or_default();
    let opened = header(line).is_some();
    code.split_whitespace()
        .enumerate()
        .any(|(at, word)| KEYWORDS.contains(&word) && !(at == 0 && opened))
}

fn quiet(line: &str) -> bool {
    let body = line.trim();
    body.is_empty() || body.starts_with("\\*")
}

fn ends(lines: &[&str], at: usize) -> bool {
    match lines[at + 1..].iter().find(|line| !quiet(line)) {
        None => true,
        Some(next) => header(next).is_some(),
    }
}

/// `configuration` sets the one `INVARIANT` or `INVARIANTS` line of `text` to
/// `INVARIANTS TypeOK <invariant>` and drops top-level `PROPERTY` and `PROPERTIES` sections.
/// Each targeted section must hold a value on its unindented header line. The next line,
/// after any blank lines and `\*` comments, if present, must start with a keyword from
/// `KEYWORDS` in column one.
pub fn configuration(text: &str, invariant: &str) -> Judged<String> {
    if text.contains("(*") {
        return Err(refuse("the configuration holds a (* block comment"));
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut rewritten = String::new();
    let mut invariants = 0;
    if let Some(at) = lines.iter().position(|line| stray(line)) {
        return Err(refuse(format!(
            "the configuration's line {} holds a section keyword past its first word",
            at + 1
        )));
    }
    for (at, line) in lines.iter().enumerate() {
        let replaced = match header(line) {
            Some("INVARIANT" | "INVARIANTS") => {
                invariants += 1;
                format!("INVARIANTS TypeOK {invariant}\n")
            }
            Some("PROPERTY" | "PROPERTIES") => String::new(),
            _ => {
                rewritten.push_str(line);
                rewritten.push('\n');
                continue;
            }
        };
        if line.split_whitespace().count() < 2 || !ends(&lines, at) {
            return Err(refuse(format!(
                "the configuration's section on line {} continues past its line",
                at + 1
            )));
        }
        rewritten.push_str(&replaced);
    }
    if invariants != 1 {
        return Err(refuse(format!(
            "the configuration holds {invariants} INVARIANTS lines"
        )));
    }
    Ok(rewritten)
}

/// `extract` returns arguments for a JDK `jar` invocation that writes `META-INF/MANIFEST.MF`
/// relative to the process's working directory.
pub fn extract(java: &str, jar: &str) -> Vec<String> {
    [
        java,
        "-m",
        "jdk.jartool/sun.tools.jar.Main",
        "--extract",
        "--file",
        jar,
        MANIFEST,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// `manifest_version` reads the one `Implementation-Version` line of the manifest's main
/// section. The `Implementation-Version` value must occupy a single line and contain at least
/// one character.
pub fn manifest_version(text: &str) -> Option<(&str, &str)> {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .take_while(|line| !line.is_empty())
        .collect();
    let mut found = lines.iter().enumerate().filter_map(|(at, line)| {
        let version = line.strip_prefix("Implementation-Version: ")?;
        Some((at, *line, version))
    });
    let (at, line, version) = found.next()?;
    let folded = lines.get(at + 1).is_some_and(|next| next.starts_with(' '));
    (found.next().is_none() && !folded && !version.is_empty()).then_some((line, version))
}

/// `java_version` reads the quoted version on the first line of `java -version`'s standard
/// error.
pub fn java_version(err: &str) -> Option<(&str, &str)> {
    let first = err.lines().next()?;
    let (vendor, rest) = first.split_once(" version \"")?;
    let (version, _) = rest.split_once('"')?;
    let named = !vendor.is_empty() && !vendor.contains(char::is_whitespace);
    (named && !version.is_empty()).then_some((first, version))
}

fn holds(text: &str, wanted: &str) -> bool {
    text.lines().any(|line| line == wanted)
}

/// `sany` requires exit code 0 and an exact `Semantic processing of module {module}` line. Any
/// output line containing `*** Errors:`, `***Parse Error***`, or `Fatal errors` rejects the run.
pub fn sany(code: i32, out: &str, err: &str, module: &str) -> Judged<()> {
    if starved(out, err) {
        return Err(Verdict::new(
            Outcome::Incomplete,
            "SANY ran out of Java heap memory",
        ));
    }
    let processed = format!("Semantic processing of module {module}");
    let errors = out.lines().find(|line| {
        line.contains("*** Errors:")
            || line.contains("***Parse Error***")
            || line.contains("Fatal errors")
    });
    match errors {
        None if code == 0 && holds(out, &processed) => Ok(()),
        Some(line) => Err(refuse(format!("SANY refused {module}: {}", line.trim()))),
        None => Err(refuse(format!(
            "SANY exited {code} without processing {module}"
        ))),
    }
}

fn counts(line: &str) -> Option<(u64, u64)> {
    let rest = line.strip_suffix(" states left on queue.")?;
    let (rest, left) = rest.rsplit_once(", ")?;
    let (generated, distinct) = rest.split_once(" states generated, ")?;
    let distinct = distinct.strip_suffix(" distinct states found")?;
    let number = |digits: &str| {
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    };
    (left == "0").then_some(())?;
    Some((number(generated)?, number(distinct)?))
}

fn violated<'a>(line: &'a str, invariant: &str) -> Option<&'a str> {
    let rest = line.strip_prefix("Error: Invariant ")?;
    let name = rest
        .strip_suffix(" is violated.")
        .or_else(|| rest.strip_suffix(" is violated by the initial state:"))?;
    ["TypeOK", invariant].contains(&name).then_some(name)
}

fn starved(out: &str, err: &str) -> bool {
    out.lines().any(|line| line.starts_with(OUT_OF_MEMORY))
        || out
            .lines()
            .chain(err.lines())
            .any(|line| line.contains("java.lang.OutOfMemoryError"))
}

pub fn verdict(code: i32, out: &str, err: &str, invariant: &str) -> Verdict {
    if starved(out, err) {
        return Verdict::new(Outcome::Incomplete, "TLC ran out of Java heap memory");
    }
    let errors: Vec<&str> = out
        .lines()
        .filter(|line| line.starts_with("Error:") && *line != TRACE)
        .collect();
    let completed = out.lines().filter(|line| *line == COMPLETED).count();
    let totals: Vec<(u64, u64)> = out.lines().filter_map(counts).collect();
    let named = match errors.as_slice() {
        [line] => violated(line, invariant),
        _ => None,
    };
    match (code, errors.as_slice(), completed, totals.as_slice(), named) {
        (0, [], 1, [(_, 0)], _) => Verdict::new(
            Outcome::Mismatch,
            format!("TLC checked TypeOK and {invariant} over 0 distinct states"),
        ),
        (0, [], 1, [(_, distinct)], _) => Verdict::new(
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
        (code, errors, _, _, _) => refuse(format!(
            "TLC exited {code} with no verdict line: {}",
            errors.first().unwrap_or(&"no error line")
        )),
    }
}

#[cfg(test)]
#[path = "tlc_tests.rs"]
pub(crate) mod tests;
