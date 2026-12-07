//! Committed replay traces bind to the declaration their family gives a replay case. Each trace and each
//! model opens once; the reader refuses a symbolic link at the final path component and uses the same
//! bytes for the digest and the parse. The caller supplies trace and source directories it trusts as part
//! of the checkout.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

use super::{Case, Command, Dispatch, Refusal};
use crate::gameday::{FILE_LIMIT, ReadError, read_file};
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::text::Text;

#[cfg(test)]
#[path = "traces_tests.rs"]
mod tests;

const ENDING: &str = ".itf.json";

/// `metadata` holds `steps`, `recipe` or both, so [`Trace::steps`] always has a count.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    name: String,
    model: String,
    metadata: Object,
    steps: Integer,
}

impl Trace {
    /// The count of steps is the integer `steps` where `metadata` holds it, else the length of `recipe`.
    ///
    /// # Errors
    ///
    /// `Trace::new` returns a `Refusal` if `steps` is present but not an integer, or if `steps` is absent
    /// and `recipe` is missing or has no length.
    pub fn new(
        name: impl Into<String>,
        model: impl Into<String>,
        metadata: Object,
    ) -> Result<Self, Refusal> {
        let name = name.into();
        let steps = match (metadata.get("steps"), metadata.get("recipe")) {
            (Some(Value::Integer(steps)), _) => steps.clone(),
            (Some(_), _) => {
                return Err(Refusal(format!(
                    "{name}: declared steps must be an integer"
                )));
            }
            (None, Some(recipe)) => match python::len(recipe) {
                Some(len) => Integer::from(len),
                None => return Err(Refusal(format!("{name}: a declared recipe needs a length"))),
            },
            (None, None) => {
                return Err(Refusal(format!(
                    "{name}: a declaration gives steps or a recipe"
                )));
            }
        };
        Ok(Self {
            name,
            model: model.into(),
            metadata,
            steps,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn metadata(&self) -> &Object {
        &self.metadata
    }

    pub fn steps(&self) -> &Integer {
        &self.steps
    }
}

/// The traces of a replay: their directory under the repository's top, their `#meta` key and each trace
/// once by name, in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    directory: String,
    key: String,
    traces: Vec<Trace>,
}

impl Declaration {
    /// # Errors
    ///
    /// A `Refusal` names the first trace name that `traces` repeats.
    pub fn new(
        directory: impl Into<String>,
        key: impl Into<String>,
        traces: Vec<Trace>,
    ) -> Result<Self, Refusal> {
        let mut seen = BTreeSet::new();
        if let Some(trace) = traces.iter().find(|t| !seen.insert(t.name.as_str())) {
            return Err(Refusal(format!("{}: declared twice", trace.name)));
        }
        Ok(Self {
            directory: directory.into(),
            key: key.into(),
            traces,
        })
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn traces(&self) -> &[Trace] {
        &self.traces
    }
}

/// The `Bound` function takes the case because one family's replays can name distinct directories.
#[derive(Clone, Copy, Debug)]
pub enum Traces {
    None,
    Pending,
    Bound(fn(&Case) -> Result<Declaration, Refusal>),
}

impl Dispatch {
    /// For non-replay cases, `replay_traces` returns `Ok(None)` before family lookup.
    ///
    /// # Errors
    ///
    /// `replay_traces` propagates refusals from `family_checks` and the `Bound` function, and refuses a
    /// `Traces::Pending` family.
    pub fn replay_traces(&self, case: &Case) -> Result<Option<Declaration>, Refusal> {
        let f = case.fields();
        if f.command != Command::Replay {
            return Ok(None);
        }
        match self.family_checks(case)?.binds_traces {
            Traces::None => Ok(None),
            Traces::Pending => Err(Refusal(format!(
                "{}: the {} replay requires committed traces",
                f.name, f.family
            ))),
            Traces::Bound(declare) => declare(case).map(Some),
        }
    }

    /// `replay_steps` returns step counts for traces matching `<family>.qnt`, in declaration order.
    ///
    /// # Errors
    ///
    /// `replay_steps` propagates refusals from [`Dispatch::replay_traces`].
    pub fn replay_steps(&self, case: &Case) -> Result<Option<Vec<Integer>>, Refusal> {
        let model = format!("{}.qnt", case.fields().family);
        Ok(self.replay_traces(case)?.map(|declared| {
            declared
                .traces
                .iter()
                .filter(|t| t.model == model)
                .map(|t| t.steps.clone())
                .collect()
        }))
    }
}

pub fn verify_fixtures(
    directory: &Path,
    source: &Path,
    key: &str,
    declared: &[Trace],
) -> Result<(), Refusal> {
    let found = listed(directory)?;
    let names: BTreeSet<&str> = declared.iter().map(Trace::name).collect();
    let same = found.len() == names.len()
        && found
            .iter()
            .all(|stem| stem.to_str().is_some_and(|stem| names.contains(stem)));
    if !same {
        return Err(Refusal(format!(
            "{}: fixture names differ from the declaration",
            last(directory)
        )));
    }
    let mut digests: Vec<(&str, String)> = Vec::new();
    for trace in declared {
        if !digests.iter().any(|(model, _)| *model == trace.model) {
            let bytes = read(&source.join(&trace.model))?;
            digests.push((&trace.model, python::hexdigest(&bytes)));
        }
    }
    for trace in declared {
        let digest = digests
            .iter()
            .find(|(model, _)| *model == trace.model)
            .map(|(_, digest)| digest.as_str())
            .expect("every declared model has its digest");
        check(directory, key, trace, digest)?;
    }
    Ok(())
}

fn check(directory: &Path, key: &str, trace: &Trace, digest: &str) -> Result<(), Refusal> {
    let name = &trace.name;
    let path = directory.join(format!("{name}{ENDING}"));
    let bytes = read(&path)?;
    let malformed = |reason: &str| Refusal(format!("{name}: fixture is malformed: {reason}"));
    let text = std::str::from_utf8(&bytes).map_err(|e| malformed(&e.to_string()))?;
    let data = match json::parse(text) {
        Ok(data) => data,
        Err(e) if e.reason() == json::DEPTH_REASON => {
            return Err(Refusal(format!("{}: {e}", path.display())));
        }
        Err(e) => return Err(malformed(&e.to_string())),
    };
    let (recorded, states) = parts(&data, key).map_err(malformed)?;
    let digest = Value::String(Text::from(digest));
    let member = |field: &str| recorded.get(field).unwrap_or(&Value::Null);
    let drifted = !python::equal(member("model_sha256"), &digest)
        || trace.metadata.iter().any(|(field, value)| {
            *field != "model_sha256"
                && !python::equal(recorded.get_text(field).unwrap_or(&Value::Null), value)
        });
    if drifted {
        return Err(Refusal(format!(
            "{name}: fixture model, recipe or bounds drifted"
        )));
    }
    if Integer::from(states).minus_one().as_ref() != Some(&trace.steps) {
        return Err(Refusal(format!(
            "{name}: fixture stopped before its final action"
        )));
    }
    Ok(())
}

fn parts<'d>(data: &'d Value, key: &str) -> Result<(&'d Object, usize), &'static str> {
    let Value::Object(data) = data else {
        return Err("the trace is no object");
    };
    let Some(Value::Object(meta)) = data.get("#meta") else {
        return Err("the trace holds no #meta object");
    };
    let Some(Value::Object(recorded)) = meta.get(key) else {
        return Err("#meta holds no object under the key");
    };
    let states = data.get("states").ok_or("the trace holds no states")?;
    let states = python::len(states).ok_or("the states have no length")?;
    Ok((recorded, states))
}

fn listed(directory: &Path) -> Result<Vec<OsString>, Refusal> {
    let failed = |e: io::Error| Refusal(format!("{}: {e}", directory.display()));
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ) || e.raw_os_error() == Some(libc::ELOOP) =>
        {
            return Ok(Vec::new());
        }
        Err(e) => return Err(failed(e)),
    };
    let mut stems = Vec::new();
    for entry in entries {
        let name = entry.map_err(failed)?.file_name();
        if let Some(stem) = name.as_bytes().strip_suffix(ENDING.as_bytes()) {
            stems.push(OsStr::from_bytes(stem).to_owned());
        }
    }
    Ok(stems)
}

fn last(directory: &Path) -> String {
    match directory.components().next_back() {
        Some(Component::Normal(name)) => name.to_string_lossy().into_owned(),
        Some(Component::ParentDir) => "..".into(),
        _ => String::new(),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, Refusal> {
    let what = Text::from(path.display().to_string());
    read_file(path, None, &what, FILE_LIMIT, false).map_err(|e| match e {
        ReadError::Nul => Refusal(format!("{}: the path holds a NUL byte", path.display())),
        ReadError::Refused(refusal) => Refusal(refusal.to_string()),
        ReadError::Closed(reason) => Refusal(format!("{}: {reason}", path.display())),
    })
}
