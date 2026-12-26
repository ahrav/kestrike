//! The judgment covers the build identity, the declaration, the callers' run, each site's verdict
//! against its expectation, and the lane receipt over the evidence and the committed inputs.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::walk::judge_extent;
use super::{CREDITED, End as Ended, OFF, REFUSED};
use crate::environ::{self, Environ};
use crate::json::{self, DEPTH_REASON, Integer, Object, Value};
use crate::paths::pure_bytes;
use crate::plants::files::strerror;
use crate::python::{self, hexdigest, repr_3_9 as repr, str_of, truthy, type_name};
use crate::scan_barriers::{Class, End as Stop, Fault, Refusal, artifact, git_revision};
use crate::text::{Text, newlines, text};
use crate::verify_receipts::pin_lines;

pub const LIMITS: [&str; 6] = [
    "linked extent only: the judgment covers the declared callers' own instructions and lists each callee they \
     call; a callee's result carries the bytes of as many arguments as the declaration gives it",
    "anchor proxy: the decision caller realizes the production comparison in the release library-test build; other \
     sites that inline it are outside the judgment",
    "inspected build: the inspected executable is the library test target at 16 codegen units with LTO off, and \
     the release profile builds one unit; the credit covers the anchor in that executable alone, and no one-unit \
     build has been inspected",
    "forward paths: the walk follows every path through the extent's forward branches, up to 4096, and \
     refuses a backward branch",
    "over-approximation: arithmetic spreads every source byte over its result, so a full dependency can stand \
     for a partial one; the callers' tests at every mismatch position cover the decision's meaning",
    "dependency, not timing: a credited site has no partial-comparison branch, select or address in its \
     extent; instruction latency and microarchitectural timing are outside the judgment",
];
pub const IDENTITY_FIELDS: [&str; 12] = [
    "revision",
    "ci",
    "executable",
    "sha256",
    "profile",
    "cargo_profile",
    "lto",
    "codegen_units",
    "profile_env",
    "rustflags",
    "target_features",
    "native_build",
];
pub const CODEGEN_UNITS: &str = "16";
pub const DECLARATION: &str = "verification/tag-compare/expected.json";
pub const EVIDENCE: [&str; 6] = [
    "identity.json",
    "pins.txt",
    "extents.json",
    "callers.txt",
    "exit.txt",
    "report.json",
];
pub const COMMITTED: [&str; 4] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
    DECLARATION,
];
/// The judges whose build-time digests a receipt names under `tool.judges`.
pub const JUDGES: [&str; 2] = ["scan_barriers", "scan_tag_compare"];
const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];
pub const BARRIER_SCRIPT: &str = "scripts/scan-barriers.py";

pub(super) fn refusal(sentence: impl Into<Text>) -> Stop {
    Stop::Refused(Refusal::new(sentence))
}

pub(super) fn fault(class: Class, statement: impl Into<Text>) -> Stop {
    Stop::Fault(Fault::new(class, statement))
}

fn no_get(value: &Value) -> Stop {
    fault(
        Class::AttributeError,
        format!("'{}' object has no attribute 'get'", type_name(value)),
    )
}

/// `pure` drops empty and `.` components from `path`, matching `pathlib`.
pub(super) fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_bytes(
        path.as_os_str().as_encoded_bytes(),
    )))
}

pub(super) fn os_error(error: &io::Error, path: &Path) -> String {
    match error.raw_os_error() {
        Some(code) => format!(
            "[Errno {code}] {}: {}",
            strerror(error),
            repr(&Value::String(Text::from_os(path.as_os_str())))
        ),
        None => error.to_string(),
    }
}

pub(super) enum Unread {
    Os(String),
    Decode(String),
}

impl Unread {
    pub(super) fn sentence(self) -> String {
        match self {
            Self::Os(sentence) | Self::Decode(sentence) => sentence,
        }
    }
}

pub(super) fn read_text(path: &Path) -> Result<String, Unread> {
    let bytes = fs::read(path).map_err(|error| Unread::Os(os_error(&error, path)))?;
    let text = String::from_utf8(bytes).map_err(|error| {
        let at = error.utf8_error().valid_up_to();
        let byte = error.as_bytes()[at];
        let reason = match error.utf8_error().error_len() {
            None => "unexpected end of data",
            Some(_) if (0xc2..=0xf4).contains(&byte) => "invalid continuation byte",
            Some(_) => "invalid start byte",
        };
        let span = error
            .utf8_error()
            .error_len()
            .unwrap_or(error.as_bytes().len() - at);
        Unread::Decode(if span > 1 {
            format!(
                "'utf-8' codec can't decode bytes in position {at}-{}: {reason}",
                at + span - 1
            )
        } else {
            format!("'utf-8' codec can't decode byte {byte:#04x} in position {at}: {reason}")
        })
    })?;
    Ok(newlines(text))
}

pub(super) fn parsed(text: &str, shown: &Text) -> Result<Result<Value, String>, Stop> {
    match json::parse(text) {
        Ok(value) => Ok(Ok(value)),
        Err(error) if error.reason() == DEPTH_REASON => Err(fault(
            Class::RecursionError,
            text!(
                shown.repr(),
                " nests deeper than ",
                json::MAX_DEPTH,
                " levels"
            ),
        )),
        Err(error) => Ok(Err(error.to_string())),
    }
}

fn read_json(path: &Path) -> Result<Result<Value, String>, Stop> {
    match read_text(path) {
        Ok(text) => parsed(&text, &Text::from_os(path.as_os_str())),
        Err(unread) => Ok(Err(unread.sentence())),
    }
}

fn subscript(value: &Value) -> String {
    match value {
        Value::Array(_) => "list indices must be integers or slices, not str".into(),
        Value::String(_) => "string indices must be integers".into(),
        other => format!("'{}' object is not subscriptable", type_name(other)),
    }
}

fn member(object: &Object, key: &str) -> Value {
    object.get(key).cloned().unwrap_or(Value::Null)
}

fn named(value: &Value, key: &str) -> Option<Text> {
    match value {
        Value::Object(object) => match object.get(key) {
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn is(value: &Value, text: &str) -> bool {
    matches!(value, Value::String(found) if found == &text)
}

pub(super) struct Site {
    pub(super) site: Text,
    pub(super) symbol: Text,
    pub(super) expect: Text,
    pub(super) flags: Option<Text>,
}

pub(super) struct Declaration {
    pub(super) sites: Vec<Site>,
    pub(super) callees: Rc<[(Text, usize)]>,
    pub(super) callers: Vec<Text>,
}

fn count(value: &Value) -> Option<usize> {
    match value {
        Value::Bool(flag) => Some(usize::from(*flag)),
        Value::Integer(number) => {
            let digits = number.to_string();
            (!digits.starts_with('-')).then(|| digits.parse().unwrap_or(usize::MAX))
        }
        _ => None,
    }
}

pub(super) fn load_declaration(path: &Path) -> Result<Declaration, Stop> {
    let shown = Text::from_os(path.as_os_str());
    let unreadable =
        |sentence: String| refusal(text!("unreadable declaration ", shown, ": ", sentence));
    let content = read_text(path).map_err(|unread| unreadable(unread.sentence()))?;
    let declaration = parsed(&content, &shown)?.map_err(unreadable)?;
    let Value::Object(object) = &declaration else {
        return Err(unreadable(subscript(&declaration)));
    };
    let mut members = Vec::new();
    for key in ["sites", "callees", "callers"] {
        members.push(
            object
                .get(key)
                .ok_or_else(|| unreadable(format!("'{key}'")))?,
        );
    }
    let (sites, callees, callers) = (members[0], members[1], members[2]);
    let Value::Array(sites) = sites else {
        return Err(refusal("the declaration names no sites"));
    };
    if sites.is_empty() {
        return Err(refusal("the declaration names no sites"));
    }
    let mut admitted = Vec::new();
    for site in sites {
        let (Some(name), Some(symbol)) = (named(site, "site"), named(site, "symbol")) else {
            return Err(refusal(format!(
                "a site without a name and symbol: {}",
                repr(site)
            )));
        };
        let Value::Object(object) = site else {
            unreachable!("a named site is an object")
        };
        let expect = member(object, "expect");
        if !is(&expect, "pass") && !is(&expect, "control") {
            return Err(refusal(text!(
                "site ",
                name,
                " expects ",
                repr(&expect),
                ", not pass or control"
            )));
        }
        let flags = match object.get("flags") {
            Some(Value::String(flags)) => Some(flags.clone()),
            _ => None,
        };
        if is(&expect, "control") != flags.is_some() {
            return Err(refusal(text!(
                "site ",
                name,
                ": a control, and only a control, names the falsifier it flags"
            )));
        }
        let Value::String(expect) = expect else {
            unreachable!("an admitted expectation is a text")
        };
        admitted.push(Site {
            site: name,
            symbol,
            expect,
            flags,
        });
    }
    let distinct = |key: fn(&Site) -> &Text| {
        admitted.iter().map(key).collect::<BTreeSet<_>>().len() == admitted.len()
    };
    if !distinct(|site| &site.symbol) {
        return Err(refusal("two sites share a symbol"));
    }
    if !distinct(|site| &site.site) {
        return Err(refusal("two sites share a name"));
    }
    let expects: BTreeSet<&Text> = admitted.iter().map(|site| &site.expect).collect();
    if expects.len() != 2 {
        return Err(refusal(
            "the declaration needs a pass site and a control site",
        ));
    }
    let counts = match callees {
        Value::Object(callees) => callees
            .iter()
            .map(|(name, value)| count(value).map(|count| (name.clone(), count)))
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let callees =
        counts.ok_or_else(|| refusal("callees must map each callee to its argument count"))?;
    Ok(Declaration {
        sites: admitted,
        callees: callees.into(),
        callers: listed_once(callers)?,
    })
}

fn listed_once(callers: &Value) -> Result<Vec<Text>, Stop> {
    let once = || refusal("callers must list each declared caller test once");
    let Value::Array(items) = callers else {
        return Err(once());
    };
    if items.is_empty() {
        return Err(once());
    }
    if let Some(unhashable) = items
        .iter()
        .find(|item| matches!(item, Value::Array(_) | Value::Object(_)))
    {
        return Err(fault(
            Class::TypeError,
            format!("unhashable type: '{}'", type_name(unhashable)),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    items
        .iter()
        .map(|item| match item {
            Value::String(name) if !name.is_empty() && seen.insert(name) => Ok(name.clone()),
            _ => Err(once()),
        })
        .collect()
}

fn has_line(output: &str, line: &str) -> bool {
    let mut starts = std::iter::once(0).chain(output.match_indices('\n').map(|(at, _)| at + 1));
    starts.any(|at| {
        output[at..].starts_with(line)
            && output
                .as_bytes()
                .get(at + line.len())
                .is_none_or(|&byte| byte == b'\n')
    })
}

pub(super) fn callers_gaps(evidence: &Path, callers: &[Text]) -> Result<Vec<Text>, Stop> {
    let read = |name: &str| match read_text(&evidence.join(name)) {
        Ok(text) => Ok(Ok(text)),
        Err(Unread::Os(sentence)) => Ok(Err(sentence)),
        Err(Unread::Decode(sentence)) => Err(refusal(sentence)),
    };
    let code = match read("exit.txt")? {
        Ok(code) => code,
        Err(sentence) => return Ok(vec![text!("no recorded callers' run: ", sentence)]),
    };
    let output = match read("callers.txt")? {
        Ok(output) => output,
        Err(sentence) => return Ok(vec![text!("no recorded callers' run: ", sentence)]),
    };
    let code = Text::from(code.as_str()).strip();
    let mut gaps = Vec::new();
    if code != "0" {
        gaps.push(text!("the callers exited ", code));
    }
    for name in callers {
        let passed = name
            .to_str()
            .is_some_and(|name| has_line(&output, &format!("test {name} ... ok")));
        if !passed {
            gaps.push(text!("no ok line for ", name));
        }
    }
    let summary = format!(
        r"(?m)^test result: ok\. {} passed; 0 failed; 0 ignored;",
        callers.len()
    );
    if !crate::classes::compiled(&summary).is_match(&output) {
        gaps.push(Text::from(format!(
            "the callers' run does not report {} passed, 0 failed, 0 ignored",
            callers.len()
        )));
    }
    Ok(gaps)
}

fn variable(environ: &Environ, key: &str) -> Value {
    environ::get(environ, key).map_or(Value::Null, |value| Value::String(Text::from_os(value)))
}

fn ci(environ: &Environ) -> Value {
    let mut ci = Object::new();
    for key in CI {
        ci.insert(key, variable(environ, key));
    }
    Value::Object(ci)
}

fn pinned(environ: &Environ, key: &str, what: &str) -> Result<Value, Stop> {
    match variable(environ, key) {
        Value::String(value) if !value.is_empty() => Ok(Value::String(value)),
        _ => Err(refusal(format!("the build pins no {what}: {key} is unset"))),
    }
}

pub(super) fn sha256_file(path: &Path) -> Result<String, Stop> {
    fs::read(path)
        .map(|bytes| hexdigest(&bytes))
        .map_err(|error| refusal(os_error(&error, path)))
}

pub(super) fn identity(
    lines: &[&str],
    features: &Text,
    pins: Vec<Text>,
    top: &Path,
    environ: &Environ,
) -> Result<Value, Stop> {
    let mut message = artifact(lines)?;
    let lto = pinned(environ, "CARGO_PROFILE_RELEASE_LTO", "LTO setting")?;
    let units = pinned(
        environ,
        "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
        "codegen-unit count",
    )?;
    let features: Vec<Value> = comma_parts(features)
        .into_iter()
        .filter(|feature| !feature.is_empty())
        .map(Value::String)
        .collect();
    if features.is_empty() {
        return Err(refusal("the compiler reported no target features"));
    }
    let revision =
        git_revision(top, environ)?.ok_or_else(|| refusal("git names no checked-out revision"))?;
    let Some(Value::String(executable)) = message.remove("executable") else {
        unreachable!("the selected message names its executable as a text")
    };
    let path = executable
        .to_os()
        .ok_or_else(|| refusal(text!("unreadable executable ", executable)))?;
    let digest = sha256_file(&pure(Path::new(&path)))?;
    let mut profile_env = Object::new();
    let mut names: Vec<&(OsString, OsString)> = environ
        .iter()
        .filter(|(key, _)| key.as_encoded_bytes().starts_with(b"CARGO_PROFILE_"))
        .collect();
    names.sort_by(|left, right| Text::from_os(&left.0).cmp(&Text::from_os(&right.0)));
    for (key, value) in names {
        if profile_env.get_text(&Text::from_os(key)).is_none() {
            profile_env.insert(Text::from_os(key), Value::String(Text::from_os(value)));
        }
    }
    let mut record = Object::new();
    record.insert("revision", Value::String(revision.into()));
    record.insert("ci", ci(environ));
    record.insert("executable", Value::String(executable));
    record.insert("sha256", Value::String(digest.into()));
    record.insert("profile", Value::String("release".into()));
    record.insert(
        "cargo_profile",
        message.remove("profile").unwrap_or(Value::Null),
    );
    record.insert("lto", lto);
    record.insert("codegen_units", units);
    record.insert("profile_env", Value::Object(profile_env));
    record.insert("rustflags", variable(environ, "RUSTFLAGS"));
    record.insert("target_features", Value::Array(features));
    record.insert(
        "native_build",
        Value::Array(pins.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(record))
}

fn comma_parts(text: &Text) -> Vec<Text> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = text.as_bytes();
    for at in (0..=bytes.len()).filter(|&at| at == bytes.len() || bytes[at] == b',') {
        let mut part = Text::new();
        part.push_range(text, start..at);
        parts.push(part);
        start = at + 1;
    }
    parts
}

fn or_empty(value: Value) -> Value {
    if truthy(&value) {
        value
    } else {
        Value::Object(Object::new())
    }
}

fn dict_get(value: &Value, key: &str) -> Result<Value, Stop> {
    match value {
        Value::Object(object) => Ok(member(object, key)),
        other => Err(no_get(other)),
    }
}

fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(object) => object.is_empty(),
        _ => false,
    }
}

fn text_value(revision: Option<&Text>) -> Value {
    revision.map_or(Value::Null, |revision| Value::String(revision.clone()))
}

pub(super) fn identity_gaps(
    record: &Value,
    digest: &Value,
    revision: Option<&Text>,
) -> Result<Vec<Text>, Stop> {
    let Value::Object(record) = record else {
        return Ok(vec![Text::from("no identity")]);
    };
    let mut gaps: Vec<Text> = IDENTITY_FIELDS
        .iter()
        .filter(|field| empty(&member(record, field)))
        .map(|field| Text::from(format!("the identity lacks {field}")))
        .collect();
    let revision = text_value(revision);
    if !python::equal(&member(record, "revision"), &revision) {
        gaps.push(Text::from(format!(
            "the identity binds revision {}, the judgment is for {}",
            repr(&member(record, "revision")),
            repr(&revision)
        )));
    }
    let profile = or_empty(member(record, "cargo_profile"));
    let release = is(&member(record, "profile"), "release")
        && is(&dict_get(&profile, "opt_level")?, "3")
        && matches!(dict_get(&profile, "debug_assertions")?, Value::Bool(false));
    if !release {
        gaps.push(Text::from(format!(
            "profile {} with {}, not the release profile (opt_level 3, debug_assertions off)",
            repr(&member(record, "profile")),
            repr(&profile)
        )));
    }
    let environment = or_empty(member(record, "profile_env"));
    let lto = is(&member(record, "lto"), "false")
        && is(
            &dict_get(&environment, "CARGO_PROFILE_RELEASE_LTO")?,
            "false",
        );
    if !lto {
        gaps.push(Text::from(format!(
            "the identity binds LTO {} under {}; the procedure pins CARGO_PROFILE_RELEASE_LTO=false",
            repr(&member(record, "lto")),
            repr(&member(record, "profile_env"))
        )));
    }
    let overridden = dict_get(&environment, "CARGO_PROFILE_RELEASE_CODEGEN_UNITS")?;
    if !is(&member(record, "codegen_units"), CODEGEN_UNITS) || !is(&overridden, CODEGEN_UNITS) {
        gaps.push(Text::from(format!(
            "the identity binds {} codegen units under {}; the procedure pins \
             CARGO_PROFILE_RELEASE_CODEGEN_UNITS={CODEGEN_UNITS}",
            repr(&member(record, "codegen_units")),
            repr(&member(record, "profile_env"))
        )));
    }
    if !python::equal(&member(record, "sha256"), digest) {
        gaps.push(text!(
            "the identity binds sha256 ",
            str_of(&member(record, "sha256")),
            ", the executable is ",
            str_of(digest)
        ));
    }
    Ok(gaps)
}

fn limits() -> Value {
    Value::Array(
        LIMITS
            .iter()
            .map(|limit| Value::String((*limit).into()))
            .collect(),
    )
}

fn code(value: u8) -> Value {
    Value::Integer(Integer::from(u64::from(value)))
}

fn site_reason(end: &Ended) -> Value {
    match end {
        Ended::Refused(sentence) => Value::String(sentence.clone()),
        Ended::Raised { class, statement } if statement.is_empty() => {
            Value::String(format!("{class:?}").into())
        }
        Ended::Raised { statement, .. } => Value::String(statement.as_str().into()),
    }
}

fn architecture(value: &Value) -> Option<&'static str> {
    super::MACHINES
        .iter()
        .map(|(_, name)| *name)
        .find(|name| is(value, name))
}

fn judged_site(
    arch: &'static str,
    site: &Site,
    recorded: &Value,
    callees: &Rc<[(Text, usize)]>,
) -> Result<Object, Stop> {
    let mut entry = Object::new();
    entry.insert("site", Value::String(site.site.clone()));
    entry.insert("symbol", Value::String(site.symbol.clone()));
    entry.insert("expect", Value::String(site.expect.clone()));
    let refused = truthy(recorded) && truthy(&dict_get(recorded, "refused")?);
    if !truthy(recorded) || refused {
        let reason = if refused {
            dict_get(recorded, "refused")?
        } else {
            Value::String("no recorded extent".into())
        };
        entry.insert("verdict", Value::String("refused".into()));
        entry.insert("reason", reason);
        return Ok(entry);
    }
    let Value::Object(fields) = recorded else {
        unreachable!("a truthy record that answers `get` is an object")
    };
    for key in ["address", "size"] {
        let value = fields
            .get(key)
            .cloned()
            .ok_or_else(|| fault(Class::KeyError, format!("'{key}'")))?;
        entry.insert(key, value);
    }
    match fields.get("disassembly") {
        None => {
            entry.insert("verdict", Value::String("refused".into()));
            entry.insert("reason", Value::String("'disassembly'".into()));
        }
        Some(Value::String(text)) => match judge_extent(arch, text, callees) {
            Ok(judged) => {
                for (key, value) in judged.into_members() {
                    entry.insert(key, value);
                }
            }
            Err(Ended::Raised {
                class: super::Class::OverflowError,
                statement,
            }) => return Err(fault(Class::OverflowError, statement)),
            Err(end) => {
                entry.insert("verdict", Value::String("refused".into()));
                entry.insert("reason", site_reason(&end));
            }
        },
        Some(other) => {
            return Err(fault(
                Class::AttributeError,
                format!(
                    "'{}' object has no attribute 'splitlines'",
                    type_name(other)
                ),
            ));
        }
    }
    Ok(entry)
}

fn met(entry: &Object, site: &Site) -> bool {
    let verdict = member(entry, "verdict");
    match &site.flags {
        None => is(&verdict, "pass"),
        Some(flags) => {
            is(&verdict, "flagged")
                && matches!(entry.get("falsifiers"), Some(Value::Array(roles))
                    if roles.iter().any(|role| matches!(role, Value::String(role) if role.contains(flags))))
        }
    }
}

pub(super) fn judge(
    extents: &Value,
    identity: &Value,
    declaration: &Declaration,
    revision: Option<&Text>,
) -> Result<Object, Stop> {
    let Value::Object(recorded) = extents else {
        return Err(no_get(extents));
    };
    let mut report = Object::new();
    report.insert("identity", identity.clone());
    report.insert("limits", limits());
    report.insert("credited", Value::Bool(false));
    report.insert("code", code(REFUSED));
    let gaps = identity_gaps(identity, &member(recorded, "sha256"), revision)?;
    if !gaps.is_empty() {
        report.insert("reason", Value::String(Text::join("; ", &gaps)));
        return Ok(report);
    }
    let machine = member(recorded, "machine");
    let Some(arch) = architecture(&machine) else {
        report.insert(
            "reason",
            Value::String(format!("machine {}", repr(&machine)).into()),
        );
        return Ok(report);
    };
    report.insert("machine", machine);
    report.insert("sha256", member(recorded, "sha256"));
    report.insert("objdump", member(recorded, "objdump"));
    let sites = recorded
        .get("sites")
        .cloned()
        .unwrap_or_else(|| Value::Object(Object::new()));
    let mut entries = Vec::new();
    for site in &declaration.sites {
        let Value::Object(listed) = &sites else {
            return Err(no_get(&sites));
        };
        let found = listed.get_text(&site.site).cloned().unwrap_or(Value::Null);
        let mut entry = judged_site(arch, site, &found, &declaration.callees)?;
        let kept = met(&entry, site);
        entry.insert("met", Value::Bool(kept));
        entries.push(entry);
    }
    let credited = entries
        .iter()
        .all(|entry| matches!(entry.get("met"), Some(Value::Bool(true))));
    let refused = entries
        .iter()
        .any(|entry| is(&member(entry, "verdict"), "refused"));
    let reason = if credited {
        Value::Null
    } else {
        let unmet: Vec<Text> = entries
            .iter()
            .filter(|entry| !matches!(entry.get("met"), Some(Value::Bool(true))))
            .map(|entry| {
                text!(
                    str_of(&member(entry, "site")),
                    " ",
                    str_of(&member(entry, "verdict")),
                    ", expected ",
                    str_of(&member(entry, "expect")),
                    ": ",
                    str_of(&member(entry, "reason"))
                )
            })
            .collect();
        Value::String(Text::join("; ", &unmet))
    };
    report.insert(
        "sites",
        Value::Array(entries.into_iter().map(Value::Object).collect()),
    );
    report.insert("credited", Value::Bool(credited));
    let outcome = if refused {
        REFUSED
    } else if credited {
        CREDITED
    } else {
        OFF
    };
    report.insert("code", code(outcome));
    report.insert("reason", reason);
    Ok(report)
}

/// `receipt` binds the SHA-256 of each evidence file that is a regular file and of each committed
/// input, and names the judges of [`JUDGES`] by their build-time digests.
pub(super) fn receipt(
    evidence: &Path,
    top: &Path,
    revision: Option<&Text>,
    report: &Object,
    machine: &Value,
    environ: &Environ,
) -> Result<Object, Stop> {
    let status = |path: &Path| {
        crate::ownership::status(path)
            .map_err(|unread| refusal(os_error(unread.error(), unread.path())))
    };
    let is_file = |path: &Path| Ok::<_, Stop>(status(path)?.is_some_and(|found| found.is_file()));
    let mut inputs = Object::new();
    for name in EVIDENCE {
        let path = evidence.join(name);
        if is_file(&path)? {
            inputs.insert(name, Value::String(sha256_file(&path)?.into()));
        }
    }
    for name in COMMITTED {
        inputs.insert(name, Value::String(sha256_file(&top.join(name))?.into()));
    }
    if is_file(&top.join(BARRIER_SCRIPT))? {
        let digest = sha256_file(&top.join(BARRIER_SCRIPT))?;
        inputs.insert(BARRIER_SCRIPT, Value::String(digest.into()));
    }
    let mut judges = Object::new();
    for name in JUDGES {
        let digest =
            crate::judges::digest(name).expect("each judge of the receipt is a judge of the build");
        judges.insert(name, Value::String(digest.into()));
    }
    let pins = evidence.join("pins.txt");
    let provenance = if status(&pins)?.is_some() {
        let text = read_text(&pins).map_err(|unread| refusal(unread.sentence()))?;
        pin_lines(&text, true, |bound| {
            refusal(format!("pins.txt holds {bound}"))
        })?
        .into_iter()
        .map(Value::String)
        .collect()
    } else {
        Vec::new()
    };
    let sites = match report.get("sites") {
        Some(Value::Array(sites)) => sites.as_slice(),
        _ => &[],
    };
    let mut met: Vec<Text> = sites
        .iter()
        .filter_map(|entry| match entry {
            Value::Object(entry) if truthy(&member(entry, "met")) => {
                Some(str_of(&member(entry, "site")))
            }
            _ => None,
        })
        .collect();
    met.sort();
    let credited = truthy(&member(report, "credited"));
    let job = text!("tag-compare-", str_of(machine));
    let reason = member(report, "reason");
    let completed = matches!(report.get("code"), Some(Value::Integer(value))
        if *value == Integer::from(u64::from(CREDITED)) || *value == Integer::from(u64::from(OFF)));
    let mut tool = Object::new();
    tool.insert("name", Value::String("scan-tag-compare".into()));
    tool.insert("provenance", Value::Array(provenance));
    tool.insert("judges", Value::Object(judges));
    let mut bounds = Object::new();
    bounds.insert("machine", member(report, "machine"));
    bounds.insert("sha256", member(report, "sha256"));
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", reason.clone());
    let executed: Vec<Value> = if credited {
        met.iter().cloned().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let mut receipt = Object::new();
    receipt.insert("job", Value::String(job.clone()));
    receipt.insert("module", Value::Null);
    receipt.insert("lane", Value::String(job.clone()));
    receipt.insert("revision", text_value(revision));
    receipt.insert("inputs", Value::Object(inputs));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert("assumptions", limits());
    receipt.insert("bounds", Value::Object(bounds));
    let completion = if completed {
        "completed"
    } else {
        "tool failure"
    };
    receipt.insert("completion", Value::String(completion.into()));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", reason);
    receipt.insert("selection", Value::Object(selection));
    receipt.insert("executions", Value::Integer(Integer::from(executed.len())));
    receipt.insert("executed", Value::Array(executed));
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "replay",
        Value::String(text!("bash scripts/rust-lane.sh ", job)),
    );
    receipt.insert("ci", ci(environ));
    Ok(receipt)
}

fn refused_sentence(stop: Stop) -> Result<Text, Stop> {
    match stop {
        Stop::Refused(refusal) => Ok(refusal.sentence().clone()),
        fault @ Stop::Fault(_) => Err(fault),
    }
}

pub(super) fn derive(
    evidence: &Path,
    revision: Option<&Text>,
    top: &Path,
    environ: &Environ,
) -> Result<(Object, Object), Stop> {
    let evidence = pure(evidence);
    let mut extents = Value::Object(Object::new());
    let mut judged = || -> Result<Result<Object, Text>, Stop> {
        extents = match read_json(&evidence.join("extents.json"))? {
            Ok(value) => value,
            Err(sentence) => return Ok(Err(sentence.into())),
        };
        let identity = match read_json(&evidence.join("identity.json"))? {
            Ok(value) => value,
            Err(sentence) => return Ok(Err(sentence.into())),
        };
        let declaration = match load_declaration(&top.join(DECLARATION)) {
            Ok(declaration) => declaration,
            Err(stop) => return Ok(Err(refused_sentence(stop)?)),
        };
        let gaps = match callers_gaps(&evidence, &declaration.callers) {
            Ok(gaps) => gaps,
            Err(stop) => return Ok(Err(refused_sentence(stop)?)),
        };
        if !gaps.is_empty() {
            return Ok(Err(Text::join("; ", &gaps)));
        }
        judge(&extents, &identity, &declaration, revision).map(Ok)
    };
    let report = match judged()? {
        Ok(report) => report,
        Err(sentence) => {
            let mut report = Object::new();
            report.insert("credited", Value::Bool(false));
            report.insert("code", code(REFUSED));
            report.insert("reason", Value::String(sentence));
            report.insert("limits", limits());
            report
        }
    };
    let machine = match &extents {
        Value::Object(object) => member(object, "machine"),
        _ => Value::Null,
    };
    let receipt = receipt(&evidence, top, revision, &report, &machine, environ)?;
    Ok((report, receipt))
}
