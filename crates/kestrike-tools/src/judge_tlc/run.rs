//! The run-level TLC rules check the identity record against the registry and the committed models,
//! then check the lane's recorded command, its output's first line, its exit and the header of
//! `results.json`.
//!
//! The rules read each of `tlc.argv`, `tlc.exit`, `tlc.txt` and `results.json` once below the evidence
//! directory through [`read_evidence`], and each file's digest comes from the bytes of that read. A
//! member of the record, the registry or `results.json` of the wrong JSON type gives [`Error::Type`]
//! or [`Error::Key`], which the composition reports as malformed evidence.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::registry::{Model, model_digests, read_evidence, read_json};
use crate::genmc::refusal::{Code, Error, INTERRUPTED, Refusal, tool_failure};
use crate::json::{Object, Value};
use crate::judge_quint::{AARCH64, X86_64, declared_for};
use crate::paths;
use crate::python;
use crate::text::{self, Text};
use crate::tla_check::documents::STREAM_FAILED;

/// `JAR` indexes the jar path in a recorded `tlc.argv`.
pub const JAR: usize = 4;
/// `OUTPUT` indexes the output directory in a recorded `tlc.argv`.
pub const OUTPUT: usize = 10;

/// The results of a run by the text of each result's `case`, with the SHA-256 of each of the four files
/// [`command_rules`] read.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub results: BTreeMap<Text, Value>,
    pub digests: BTreeMap<&'static str, String>,
}

pub(super) fn object<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Error> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(Error::Type(format!(
            "{what} is a {}, not a JSON object",
            python::type_name(other)
        ))),
    }
}

pub(super) fn get<'v>(value: &'v Value, key: &str, what: &str) -> Result<Option<&'v Value>, Error> {
    Ok(object(value, what)?.get(key))
}

/// `index` returns [`Error::Key`] for a missing member and [`Error::Type`] for a `value` that is no
/// object.
pub(super) fn index<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Error> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| Error::Key(Text::from(key).repr())),
        other => Err(Error::Type(format!(
            "{what} is a {}, which holds no member {}",
            python::type_name(other),
            Text::from(key).repr()
        ))),
    }
}

/// `holds` is Python's `needle in value`: a substring of a text, an element of a list, a member name of
/// an object, and [`Error::Type`] for a number, a boolean or null.
pub(super) fn holds(value: &Value, needle: &Text, what: &str) -> Result<bool, Error> {
    match value {
        Value::String(text) => Ok(text.contains(needle)),
        Value::Array(items) => Ok(items
            .iter()
            .any(|item| python::same(item, &Value::String(needle.clone())))),
        Value::Object(object) => Ok(object.iter().any(|(name, _)| name == needle)),
        other => Err(Error::Type(format!(
            "{what} is a {}, which holds no text",
            python::type_name(other)
        ))),
    }
}

fn quoted_version(registry: &Value) -> Result<Text, Error> {
    let java = index(registry, "java", "the registry")?;
    let version = index(java, "version", "the registry's java")?;
    Ok(text::text!("\"", python::str_of(version), "\""))
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "None".to_owned(), python::repr)
}

/// `identity_rules` checks the identity `record` against the registry and the committed models, in
/// order: the jar's digest and version, the registry's Java version in double quotes within the
/// record's, the JDK tree's digest, which is the one declared for either architecture, and the digests
/// of the models [`model_digests`] reads under `top`.
/// On success, `identity_rules` returns those models.
pub fn identity_rules(record: &Value, registry: &Value, top: &Path) -> Result<Vec<Model>, Error> {
    let recorded = object(record, "the identity record")?;
    let sha = match recorded.get("jar") {
        None => None,
        Some(jar) => get(jar, "sha256", "the record's jar")?,
    };
    let jar = index(record, "jar", "the identity record")?;
    let version = get(jar, "version", "the record's jar")?;
    let declared = index(registry, "jar", "the registry")?;
    let declared_sha = index(declared, "sha256", "the registry's jar")?;
    let declared_version = index(declared, "version", "the registry's jar")?;
    let null = Value::Null;
    if !python::same(sha.unwrap_or(&null), declared_sha)
        || !python::same(version.unwrap_or(&null), declared_version)
    {
        return Err(tool_failure(format!(
            "the jar {} differs from the declared {}",
            shown(recorded.get("jar")),
            python::str_of(declared_sha)
        )));
    }
    let wanted = quoted_version(registry)?;
    let reported = match recorded.get("java") {
        None => None,
        Some(java) => get(java, "version", "the record's java")?,
    };
    let empty = Value::String(Text::new());
    if !holds(
        reported.unwrap_or(&empty),
        &wanted,
        "the record's java version",
    )? {
        let java = index(registry, "java", "the registry")?;
        return Err(tool_failure(format!(
            "java reports {}, declared {}",
            shown(reported),
            python::str_of(index(java, "version", "the registry's java")?)
        )));
    }
    let java = index(record, "java", "the identity record")?;
    let install = get(java, "install", "the record's java")?;
    let tree = match install.filter(|install| python::truthy(install)) {
        Some(install) => get(install, "sha256", "the record's java install")?,
        None => None,
    };
    let declared_java = index(registry, "java", "the registry")?;
    let declared_tree = index(declared_java, "install", "the registry's java")?;
    let tree = tree.unwrap_or(&null);
    let other = declared_for(declared_java, "java", AARCH64)
        .and_then(|other| index(other, "install", "the registry's java"));
    let passes = |declared: &Value| python::equal(tree, declared);
    if !passes(declared_tree) && !other.as_ref().is_ok_and(|other| passes(other)) {
        let declared = python::str_of(declared_tree);
        return Err(tool_failure(match other {
            Ok(other) => format!(
                "the JDK install tree is neither of the declared ones: sha256 {declared} for {X86_64} and {} for {AARCH64}",
                python::str_of(other)
            ),
            Err(_) => format!("the JDK install tree differs from the declared sha256 {declared}"),
        }));
    }
    let models = model_digests(top)?;
    if !python::equal(recorded.get("models").unwrap_or(&null), &digests(&models)) {
        return Err(tool_failure(
            "the models changed since the identity was taken".to_owned(),
        ));
    }
    Ok(models)
}

/// `digests` is the object of each model's name with its SHA-256, in the order of `models`.
pub fn digests(models: &[Model]) -> Value {
    let mut found = Object::new();
    for model in models {
        let digest = Value::String(Text::from(model.digest.as_str()));
        found.insert(model.name.clone(), digest);
    }
    found.insert(
        "tla_check",
        Value::String(Text::from(
            crate::judges::digest("tla_check").expect("the build enrolls the runner library"),
        )),
    );
    Value::Object(found)
}

fn read(
    evidence: &Path,
    name: &'static str,
    digests: &mut BTreeMap<&'static str, String>,
) -> Result<Vec<u8>, String> {
    let bytes = read_evidence(evidence, Path::new(name))?;
    digests.insert(name, python::hexdigest(&bytes));
    Ok(bytes)
}

fn strict(bytes: Vec<u8>) -> Result<Text, String> {
    String::from_utf8(bytes)
        .map(|decoded| Text::from(text::newlines(decoded)))
        .map_err(|error| {
            format!(
                "the bytes are not UTF-8 from byte {}",
                error.utf8_error().valid_up_to()
            )
        })
}

fn recorded(
    evidence: &Path,
    digests: &mut BTreeMap<&'static str, String>,
) -> Result<(Vec<Text>, crate::json::Integer), String> {
    let argv = strict(read(evidence, "tlc.argv", digests)?)?.splitlines();
    let exit = strict(read(evidence, "tlc.exit", digests)?)?.strip();
    let digits = Text::from(python::ascii_digits(&exit.to_string()));
    let exit =
        python::int(&Value::String(digits)).or_else(|_| python::int(&Value::String(exit)))?;
    Ok((argv, exit))
}

fn encoded(path: &Text) -> Result<std::ffi::OsString, Error> {
    let bytes = path
        .to_os()
        .ok_or_else(|| Error::Value(format!("{} holds a lone surrogate", path.repr())))?;
    if bytes.as_bytes().contains(&0) {
        return Err(Error::Value("embedded null byte".to_owned()));
    }
    Ok(bytes)
}

/// `spelled` resolves `path` to a text that keeps each component's spelling, so a jar named once with
/// a character and once with the `\udcXX` escapes of its UTF-8 bytes resolves to two unequal texts.
fn spelled(path: &Text) -> Result<Text, Error> {
    encoded(path)?;
    paths::resolve_spelled_text(path).map_err(Error::Os)
}

fn last_name(path: &Text) -> Text {
    let pure = paths::pure(&path.to_string());
    match pure.rsplit_once('/') {
        Some((_, name)) => Text::from(name),
        None if pure == "." => Text::new(),
        None => Text::from(pure.as_str()),
    }
}

/// `command_rules` checks the lane's recorded command, the first line of its output, its exit and the
/// header of `results.json` against the registry, the identity `record`, the profile and the names of
/// the profile's `cases`. On the lane's host (`host`) the recorded jar and output directory resolve to
/// the record's jar and `<evidence>/tlc`; away from it the jar equals the record's path as text and the
/// output's last name is `tlc`.
pub fn command_rules(
    evidence: &Path,
    registry: &Value,
    record: &Value,
    profile: &str,
    cases: &BTreeSet<String>,
    host: bool,
) -> Result<Run, Error> {
    let mut digests = BTreeMap::new();
    let (argv, exit) = recorded(evidence, &mut digests).map_err(|words| {
        tool_failure(format!(
            "the lane recorded no runner command or exit: {words}"
        ))
    })?;
    let joined = evidence.join("tlc");
    let output = Text::from_os(std::ffi::OsStr::from_bytes(&paths::pure_os(
        joined.as_os_str().as_bytes(),
    )));
    let jar = index(
        index(record, "jar", "the identity record")?,
        "path",
        "the record's jar",
    )?;
    let workers = python::str_of(index(registry, "workers", "the registry")?);
    let word = |text: &str| Value::String(Text::from(text));
    let want = [
        word("bash"),
        word("scripts/tool.sh"),
        word("tla-check"),
        word("--jar"),
        jar.clone(),
        word("--workers"),
        Value::String(workers),
        word("--tier"),
        word(profile),
        word("--output"),
        Value::String(output.clone()),
    ];
    let operands = argv.len() == want.len() && operands(&argv, jar, &output, host)?;
    let fixed = (1..want.len()).filter(|&at| at != JAR && at != OUTPUT);
    let differs = |at: usize| !python::equal(&Value::String(argv[at].clone()), &want[at]);
    if !operands || last_name(&argv[0]) != "bash" || fixed.clone().any(differs) {
        let words: Vec<String> = want
            .iter()
            .map(|item| match item {
                Value::String(text) => Ok(text.to_string()),
                other => Err(Error::Type(format!(
                    "the wanted command holds a {}",
                    python::type_name(other)
                ))),
            })
            .collect::<Result<_, _>>()?;
        return Err(tool_failure(format!(
            "the lane ran {}, not {}",
            texts_repr(&argv),
            words.join(" ")
        )));
    }
    let printed = match read(evidence, "tlc.txt", &mut digests) {
        Ok(bytes) => Text::from(text::newlines(String::from_utf8_lossy(&bytes).into_owned())),
        Err(words) => {
            return Err(tool_failure(format!(
                "the lane recorded no runner output: {words}"
            )));
        }
    };
    let first = printed.partition(b'\n').0;
    let named = Text::from(format!("Evidence: {}", argv[OUTPUT]));
    if first != named {
        return Err(tool_failure(format!(
            "the runner's output names {}, the lane's command {}",
            first.repr(),
            argv[OUTPUT].repr()
        )));
    }
    exit_rule(&exit)?;
    header(evidence, registry, profile, cases, digests)
}

fn texts_repr(items: &[Text]) -> String {
    python::repr(&Value::Array(
        items.iter().cloned().map(Value::String).collect(),
    ))
}

fn operands(argv: &[Text], jar: &Value, output: &Text, host: bool) -> Result<bool, Error> {
    if !host {
        let same_jar = python::equal(&Value::String(argv[JAR].clone()), jar);
        return Ok(same_jar && last_name(&argv[OUTPUT]) == "tlc");
    }
    let unresolved = |error: Error| match error {
        Error::Os(error) => tool_failure(format!(
            "the lane's command {} names a path that does not resolve: {error}",
            texts_repr(argv)
        )),
        other => other,
    };
    let recorded = spelled(&argv[JAR]).map_err(unresolved)?;
    let Value::String(jar) = jar else {
        return Err(Error::Type(format!(
            "the record's jar path is a {}",
            python::type_name(jar)
        )));
    };
    if recorded != spelled(jar).map_err(unresolved)? {
        return Ok(false);
    }
    Ok(spelled(&argv[OUTPUT]).map_err(unresolved)? == spelled(output).map_err(unresolved)?)
}

/// `exit_rule` passes the runner's exit 0 and refuses every other one: an exit of [`INTERRUPTED`] as
/// an incomplete run; [`STREAM_FAILED`] as a tool failure, since a failed write of a stream is the
/// runner's own failure and no outcome of a case, whatever `results.json` holds; and each other exit
/// as the mismatch of a case the runner refused.
fn exit_rule(exit: &crate::json::Integer) -> Result<(), Error> {
    if INTERRUPTED
        .iter()
        .any(|&code| *exit == crate::json::Integer::from(code))
    {
        return Err(Refusal::with_completion(
            Code::Incomplete,
            format!("the run was interrupted (exit {exit})"),
            "timeout",
        )
        .into());
    }
    if *exit == crate::json::Integer::from(u64::from(STREAM_FAILED)) {
        return Err(tool_failure(format!(
            "the runner exited {exit}: a write to one of its streams failed, which is no outcome of a case"
        )));
    }
    if *exit != crate::json::Integer::from(0u64) {
        return Err(Refusal::new(
            Code::Mismatch,
            format!("the runner exited {exit}: it refused a case, by its outcome, coverage, parse, mutation anchor, mutated step or last step"),
        )
        .into());
    }
    Ok(())
}

fn header(
    evidence: &Path,
    registry: &Value,
    profile: &str,
    cases: &BTreeSet<String>,
    mut digests: BTreeMap<&'static str, String>,
) -> Result<Run, Error> {
    let (mut results, digest) = read_json(evidence, Path::new("results.json"))?;
    digests.insert("results.json", digest);
    let wanted = quoted_version(registry)?;
    let runtime = get(&results, "runtime", "results.json")?;
    let empty = Value::String(Text::new());
    if !holds(runtime.unwrap_or(&empty), &wanted, "the results' runtime")? {
        let java = index(registry, "java", "the registry")?;
        return Err(tool_failure(format!(
            "the runner ran under {}, declared java {}",
            shown(runtime),
            python::str_of(index(java, "version", "the registry's java")?)
        )));
    }
    let count = match get(&results, "results", "results.json")? {
        None => 0,
        Some(Value::Array(items)) => items.len(),
        Some(Value::String(text)) if text.is_empty() => 0,
        Some(Value::Object(object)) if object.is_empty() => 0,
        Some(Value::String(_) | Value::Object(_)) => {
            return Err(Error::Type(
                "a result is a str, not a JSON object".to_owned(),
            ));
        }
        Some(other) => {
            return Err(Error::Type(format!(
                "the results are a {}, which no loop walks",
                python::type_name(other)
            )));
        }
    };
    let items = match &mut results {
        Value::Object(object) => match object.get_mut("results") {
            Some(Value::Array(items)) => std::mem::take(items),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut by_name = BTreeMap::new();
    for result in items {
        let case = python::str_of(get(&result, "case", "a result")?.unwrap_or(&Value::Null));
        by_name.insert(case, result);
    }
    let declared = index(
        index(registry, "jar", "the registry")?,
        "sha256",
        "the registry's jar",
    )?;
    if !python::equal(
        get(&results, "jar_sha256", "results.json")?.unwrap_or(&Value::Null),
        declared,
    ) {
        return Err(tool_failure(
            "the runner ran under a jar other than the declared one".to_owned(),
        ));
    }
    let named: BTreeSet<Text> = by_name.keys().cloned().collect();
    let wanted: BTreeSet<Text> = cases.iter().map(|name| Text::from(name.as_str())).collect();
    if named != wanted || count != by_name.len() {
        let list = |names: Vec<&Text>| texts_repr(&names.into_iter().cloned().collect::<Vec<_>>());
        return Err(tool_failure(format!(
            "the results for profile {profile} miss {}, add {} or repeat a case",
            list(wanted.difference(&named).collect()),
            list(named.difference(&wanted).collect())
        )));
    }
    Ok(Run {
        results: by_name,
        digests,
    })
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
