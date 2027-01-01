//! [`judge`] checks a single run. [`judge_shards`] joins a run's two shards, with the join's
//! manifest ([`shard_manifest`]) and its provenance lines ([`shard_pins`]).
//!
//! A join reads each shard's five files once below that shard's directory and binds the digest of
//! each read in the manifest. A refusal keeps the manifest entries of the shards that passed.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::architecture::{X86_64, variant};
use super::cases::{Reads, held, judge_cases, standing};
use super::installation::architecture;
use super::models::rebuilt;
use super::readers::{read_below, read_json};
use super::registry::{Pinned, RunnerCases, declared_cases, mark_blocked, shard_cases};
use super::result::RunnerView;
use super::run::{Run, SHARD_INPUTS, SHARDS, shard_name};
use crate::genmc::refusal::{Code, Error, Refusal, member, tool_failure};
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{ignored, is_dir, is_link};
use crate::python::{repr, str_of};
use crate::quint_check::Case;
use crate::text::Text;

/// The tools a provenance line names, in the line's order.
const TOOLS: [&str; 4] = ["java", "node", "apalache", "quint"];

/// The most entries of a join's `shards` that [`mixed`] lists. A join holds one entry for each
/// of its two shards, and a directory of more than eight times as many is none whose results
/// the walk reads through.
const WALKED: usize = 16;

fn status(error: crate::ownership::PathError) -> Error {
    Error::Os(error.into_error())
}

fn incomplete(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::Incomplete, reason))
}

fn listing(models: &Result<Object, Error>) -> Result<&Object, Error> {
    models.as_ref().map_err(rebuilt)
}

/// `judge` checks the registry against the runner's `cases` and passes every declared case to
/// [`judge_cases`] with shard `None`. It then calls [`mark_blocked`] and returns each case's
/// outcome by name.
///
/// # Errors
///
/// `judge` returns the first error of [`declared_cases`], [`judge_cases`] and [`mark_blocked`].
#[allow(clippy::too_many_arguments)]
pub fn judge(
    view: &impl RunnerView,
    registry: (&Object, &str),
    evidence: &Path,
    record: &Object,
    revision: Option<&Text>,
    cases: &[Case],
    pinned: Pinned,
    models: &Result<Object, Error>,
    directory: &Path,
    reads: &mut Reads,
) -> Result<Object, Error> {
    let declared = declared_cases(registry.0, cases, pinned)?;
    let every: Vec<&Case> = declared.as_slice().iter().collect();
    let outcomes = judge_cases(
        view,
        registry,
        evidence,
        record,
        revision,
        &every,
        pinned,
        None,
        listing(models),
        directory,
        reads,
    )?;
    mark_blocked(outcomes.bounds().clone(), registry.0)
}

pub(super) type Selection<'s> =
    &'s dyn for<'a> Fn(&RunnerCases<'a>, u64) -> Result<Vec<&'a Case>, Error>;

/// `judge_shards` judges both shards of `run` below `evidence/shards` and returns each case's
/// outcome by name. `manifest` gains, under each shard's directory name and in index order, the
/// entry of a shard that passed: `inputs`, the SHA-256 of each of its five files as read;
/// `case_logs_sha256`, the digest [`judge_cases`] returned; and `cases`, the count judged. `reads`
/// records every file read, even on error, using `shards/<name>/` for shard files.
///
/// # Errors
///
/// It returns the first of these, in order:
///
/// 1. The tool failure `Quint's shards directory is a symbolic link` where `evidence/shards` is
///    a link, with nothing listed behind it; the incomplete refusal `Quint needs precisely this
///    attempt's shard artifacts: <names>` where its entry names differ from the two names
///    [`shard_name`] gives for `run`; [`Error::Os`] for a listing that fails.
/// 2. The refusal `cases` holds in place of the runner's cases, then an error of
///    [`declared_cases`].
/// 3. For shard 0, then shard 1: the tool failure `Quint shard <index> is not an artifact
///    directory` for an entry that is a link or no directory; `Quint shard <index> contains a
///    symbolic link` where one of [`SHARD_INPUTS`] is a link; a refusal of [`read_json`] for
///    `identity.json`; an error of [`shard_cases`] and of [`judge_cases`]; the tool failure
///    `Quint shard results overlap` for a case judged in both shards; and [`Error::Os`] for a
///    failed read of `quint.txt`, which leaves the shard without an entry.
/// 4. The incomplete refusal `Quint shard cases do not cover the declaration` where the judged
///    names differ from the declared ones.
/// 5. An error of [`mark_blocked`].
///
/// A refusal of this list that is no tool failure, an incomplete one or a mismatch, stands only
/// where each `results.json` in an entry of `evidence/shards` states `revision`, and under a
/// shard's name the join's run, by [`mixed`]:
/// its error takes the refusal's place. So a join that lacks a shard and one whose first shard
/// ends the judgment end as a run of mixed commits where a
/// shard's results state another revision, as a shard that [`judge_cases`] reads does.
#[allow(clippy::too_many_arguments)]
pub fn judge_shards(
    view: &impl RunnerView,
    registry: (&Object, &str),
    evidence: &Path,
    revision: Option<&Text>,
    cases: Result<&[Case], &Refusal>,
    pinned: Pinned,
    run: &Run,
    models: &Result<Object, Error>,
    directory: &Path,
    reads: &mut Reads,
    manifest: &mut Object,
) -> Result<Object, Error> {
    joined_by(
        view,
        registry,
        evidence,
        revision,
        cases,
        pinned,
        run,
        models,
        directory,
        reads,
        manifest,
        &|cases, index| shard_cases(cases, index),
    )
}

/// `mixed` holds a join to the judged revision by every result its shards hold: it reads each
/// `results.json` that stands as a regular file in an entry of `shards`, in the entries' name
/// order, and compares its revision with `revision`. The results of an entry under one of the
/// two names that [`shard_name`] gives for `run` are that shard's, and they are held to the
/// join's run as [`judge_cases`] holds a shard's results, by [`held`]: to its run and attempt
/// and, under a host run, to the window of its start. So a shard that the judgment did not
/// reach, and one that ended it, supply no results of another attempt to an ending that
/// earns a receipt. An entry under another name is no shard of this run by its name, and its
/// results are held to the revision alone. The walk passes through no link: [`shards_judged`]
/// has refused a `shards` that is one, and an entry that is a link is a tool failure with
/// nothing read behind it. It lists at most [`WALKED`] entries, and it reads no results that
/// the judgment read, which [`judge_cases`] has held and `reads` names: so it reads at most
/// that many files, each within the bound of [`read_json`]. `reads` gains each file read,
/// under `shards/<entry>/`.
///
/// # Errors
///
/// The tool failure `Quint's shards directory holds more than <WALKED> entries`; the tool
/// failure `Quint's shards directory holds <entry>, a symbolic link`, the entry as
/// [`Text::repr`] writes it; the tool failure of [`held`] for the first entry whose results
/// state another revision, or
/// under a shard's name another run, attempt or start;
/// an error of [`standing`] for results that cannot be read as a JSON object, a link at
/// `results.json` among them; and [`Error::Os`] for a `shards` that cannot be listed, but for
/// one that is absent, which holds no results.
fn mixed(
    shards: &Path,
    revision: Option<&Text>,
    run: &Run,
    reads: &mut Reads,
) -> Result<(), Error> {
    let judged = revision.map_or(Value::Null, |revision| Value::String(revision.clone()));
    let mut names = BTreeSet::new();
    match fs::read_dir(shards) {
        Ok(entries) => {
            for entry in entries {
                names.insert(entry.map_err(Error::Os)?.file_name());
                if names.len() > WALKED {
                    return Err(tool_failure(format!(
                        "Quint's shards directory holds more than {WALKED} entries"
                    )));
                }
            }
        }
        Err(error) if ignored(&error) => {}
        Err(error) => return Err(Error::Os(error)),
    }
    for name in names {
        let below = Path::new("shards").join(&name);
        if reads.digest(&below.join("results.json")).is_some() {
            continue;
        }
        let raw = shards.join(&name);
        if is_link(&raw).map_err(status)? {
            return Err(tool_failure(format!(
                "Quint's shards directory holds {}, a symbolic link",
                Text::from_os(&name).repr()
            )));
        }
        let mut read = Reads::new();
        let results = standing(&raw, &mut read);
        reads.absorb(&below, &read);
        let Some(results) = results? else {
            continue;
        };
        let named = |index: &usize| name == OsStr::new(&shard_name(*index, run));
        let index = SHARDS.iter().copied().find(named);
        held(&results, &judged, index.map(|index| (index, run)))?;
    }
    Ok(())
}

/// `joined_by` is [`judge_shards`] with `select` in place of [`shard_cases`].
#[allow(clippy::too_many_arguments)]
pub(super) fn joined_by(
    view: &impl RunnerView,
    registry: (&Object, &str),
    evidence: &Path,
    revision: Option<&Text>,
    cases: Result<&[Case], &Refusal>,
    pinned: Pinned,
    run: &Run,
    models: &Result<Object, Error>,
    directory: &Path,
    reads: &mut Reads,
    manifest: &mut Object,
    select: Selection<'_>,
) -> Result<Object, Error> {
    let joined = shards_judged(
        view, registry, evidence, revision, cases, pinned, run, models, directory, reads, manifest,
        select,
    );
    match joined {
        // An incomplete join and a mismatch earn a receipt that names the judged revision, so
        // each result under `shards` is compared with it first, a shard's that the judgment
        // ended ahead of among them.
        Err(Error::Refusal(refusal)) if refusal.code() != Code::ToolFailure => {
            mixed(&evidence.join("shards"), revision, run, reads)?;
            Err(Error::Refusal(refusal))
        }
        joined => joined,
    }
}

/// `shards_judged` judges the join as [`judge_shards`] states it in its numbered errors, with
/// `select` in place of [`shard_cases`] and ahead of the comparison of [`mixed`].
#[allow(clippy::too_many_arguments)]
fn shards_judged(
    view: &impl RunnerView,
    registry: (&Object, &str),
    evidence: &Path,
    revision: Option<&Text>,
    cases: Result<&[Case], &Refusal>,
    pinned: Pinned,
    run: &Run,
    models: &Result<Object, Error>,
    directory: &Path,
    reads: &mut Reads,
    manifest: &mut Object,
    select: Selection<'_>,
) -> Result<Object, Error> {
    let shards = evidence.join("shards");
    if is_link(&shards).map_err(status)? {
        return Err(tool_failure(
            "Quint's shards directory is a symbolic link".to_owned(),
        ));
    }
    let names: Vec<String> = SHARDS.iter().map(|index| shard_name(*index, run)).collect();
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(&shards).map_err(Error::Os)? {
        found.insert(entry.map_err(Error::Os)?.file_name());
        // A listing of more entries than the join has shards differs from their names
        // whatever follows, so the set holds one entry more than they at the most.
        if found.len() > names.len() {
            break;
        }
    }
    let wanted: BTreeSet<OsString> = names.iter().map(OsString::from).collect();
    if found != wanted {
        let listed = Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(name.as_str())))
                .collect(),
        );
        return Err(incomplete(format!(
            "Quint needs precisely this attempt's shard artifacts: {}",
            repr(&listed)
        )));
    }
    let cases = cases.map_err(|refusal| Error::Refusal(refusal.clone()))?;
    let declared = declared_cases(registry.0, cases, pinned)?;
    let mut outcomes = Object::new();
    for (index, name) in SHARDS.iter().zip(&names) {
        let raw = shards.join(name);
        if is_link(&raw).map_err(status)? || !is_dir(&raw).map_err(status)? {
            return Err(tool_failure(format!(
                "Quint shard {index} is not an artifact directory"
            )));
        }
        for input in SHARD_INPUTS {
            if is_link(&raw.join(input)).map_err(status)? {
                return Err(tool_failure(format!(
                    "Quint shard {index} contains a symbolic link"
                )));
            }
        }
        let mut held = Reads::new();
        let judged = shard(
            view, registry, &raw, revision, &declared, pinned, *index, run, models, directory,
            &mut held, select,
        );
        reads.absorb(&Path::new("shards").join(name), &held);
        let (judged, logs, built_for) = judged?;
        if judged
            .iter()
            .any(|(name, _)| outcomes.get_text(name).is_some())
        {
            return Err(tool_failure("Quint shard results overlap".to_owned()));
        }
        let count = judged.len();
        for (name, outcome) in judged.into_members() {
            outcomes.insert(name, outcome);
        }
        let below = Path::new("quint.txt");
        let log = read_below(&raw, below).map_err(|error| match error {
            Error::Os(error) => Error::Os(error),
            other => Error::Os(std::io::Error::other(other.to_string())),
        })?;
        held.record(below, log.digest());
        reads.absorb(&Path::new("shards").join(name), &held);
        let mut inputs = Object::new();
        for input in SHARD_INPUTS {
            let digest = held.digest(Path::new(input)).unwrap_or_default();
            inputs.insert(input, Value::String(Text::from(digest)));
        }
        let mut entry = Object::new();
        entry.insert("inputs", Value::Object(inputs));
        entry.insert("case_logs_sha256", Value::String(Text::from(logs)));
        entry.insert("cases", Value::Integer(Integer::from(count)));
        if built_for != X86_64 {
            entry.insert(ARCHITECTURE, Value::String(Text::from(built_for)));
        }
        manifest.insert(name.as_str(), Value::Object(entry));
    }
    let judged: BTreeSet<&Text> = outcomes.iter().map(|(name, _)| name).collect();
    let named: Vec<Text> = declared
        .as_slice()
        .iter()
        .map(|case| Text::from(case.fields().name.as_str()))
        .collect();
    if judged != named.iter().collect() {
        return Err(incomplete(
            "Quint shard cases do not cover the declaration".to_owned(),
        ));
    }
    mark_blocked(outcomes, registry.0)
}

/// `shard` reads the identity record of the shard at `raw` and judges the cases `select` gives
/// for `index`. It returns the outcomes by name, the log digest, using an empty string when
/// `outcomes.logs()` returns `None`, and the [`architecture`] of the shard's tools.
#[allow(clippy::too_many_arguments)]
fn shard(
    view: &impl RunnerView,
    registry: (&Object, &str),
    raw: &Path,
    revision: Option<&Text>,
    declared: &RunnerCases<'_>,
    pinned: Pinned,
    index: usize,
    run: &Run,
    models: &Result<Object, Error>,
    directory: &Path,
    held: &mut Reads,
    select: Selection<'_>,
) -> Result<(Object, String, &'static str), Error> {
    let below = Path::new("identity.json");
    let (record, digest) = read_json(raw, below)?;
    held.record(below, &digest);
    let selected = select(declared, index as u64)?;
    let outcomes = judge_cases(
        view,
        registry,
        raw,
        &record,
        revision,
        &selected,
        pinned,
        Some((index, run)),
        listing(models),
        directory,
        held,
    )?;
    let logs = outcomes.logs().unwrap_or_default().to_owned();
    let built_for = architecture(registry.0, &record)?;
    Ok((outcomes.bounds().clone(), logs, built_for))
}

/// The member of a manifest's entry that names its shard's architecture, where that is not [`X86_64`].
const ARCHITECTURE: &str = "architecture";

/// `recorded` is the architecture that `entry`, one of a manifest, names.
fn recorded(entry: &Value) -> &str {
    let Value::Object(entry) = entry else {
        return X86_64;
    };
    match entry.get(ARCHITECTURE) {
        Some(Value::String(name)) => name.to_str().unwrap_or(X86_64),
        _ => X86_64,
    }
}

/// `shard_manifest` writes the manifest with sorted keys at an indent of two and a final line feed.
pub fn shard_manifest(manifest: &Object) -> String {
    let mut text = json::indented_by_nonfinite(&Value::Object(manifest.clone()), 2);
    text.push('\n');
    text
}

/// `shard_pins` pairs `SHARDS` with manifest entries until either iterator ends. Each pair yields
/// a line starting with `- Quint shard <n>: ` followed by `; `-separated tool entries in [`TOOLS`]
/// order. Each entry contains the tool's name, the registry's `version`, `tree sha256` and the
/// registry's `install`, each value as [`str_of`] writes it. The `install` of a tool with a
/// [`variant`] for the architecture that the manifest's entry names is that variant's, and the
/// tool's version is followed by ` for ` and the architecture.
///
/// # Errors
///
/// `shard_pins` returns [`Error::Key`] for a tool or a member the registry lacks,
/// [`Error::Type`] for a tool that is no object and the refusal of [`variant`].
pub fn shard_pins(registry: &Object, manifest: &Object) -> Result<Vec<String>, Error> {
    let mut lines = Vec::new();
    for (index, (_, entry)) in SHARDS.iter().zip(manifest.iter()) {
        let mut parts = Vec::new();
        for tool in TOOLS {
            let declared = registry
                .get(tool)
                .ok_or_else(|| Error::Key(Text::from(tool).repr()))?;
            let (host, place) = match variant(tool, recorded(entry))? {
                Some(name) => (format!(" for {name}"), member(declared, name)?),
                None => (String::new(), declared),
            };
            parts.push(format!(
                "{tool} {}{host} tree sha256 {}",
                str_of(member(declared, "version")?),
                str_of(member(place, "install")?)
            ));
        }
        lines.push(format!("- Quint shard {index}: {}", parts.join("; ")));
    }
    Ok(lines)
}
