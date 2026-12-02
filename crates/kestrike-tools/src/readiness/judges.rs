//! [`Adapters`] reads a game-day run record, a rehearsal record and a hit-gate campaign for the
//! readiness judge, and runs the game-day judge's rerun. It records the SHA-256 of each file the
//! current call read in `seen`, every file it read in `opened` and every evidence tree it resolved in
//! `trees`. [`guard_output`] refuses an output path that names any of them, a path its caller names
//! or a pinned file under the context's root, and any path at which an entry stands. With the
//! caller's authority, the adapters read the files and resolve the trees their caller names.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{Committed, PINS, dated, rerun};
use crate::environ::Environ;
use crate::hit_gate::{self, Form, Kind, Lane, ObligationIds, Refusal, read_file};
use crate::json::{Object, Value};
use crate::measurement_frame::canonical;
use crate::paths;
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text};

/// When present and not null, these game-day run record fields must contain text.
pub const RUN_TEXTS: [&str; 9] = [
    "id",
    "mode",
    "revision",
    "run_status",
    "verdict",
    "package_sha256",
    "catalog_sha256",
    "executor",
    "author",
];

const NUL: &str = "embedded null byte";
const UNENCODED: &str = "the path holds a surrogate that names no file";
const RUN_RECORD: &str = "game-day run record";

/// The readiness judge calls an owning judge once for each piece of evidence an inputs file names.
/// It calls [`Judges::forget`] ahead of each call and copies [`Judges::seen`] into the refusal of a
/// call that fails.
pub trait Judges {
    /// `lane` returns the credit for the lane of `job` and `module` at `revision`, from the evidence
    /// tree `evidence` names.
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal>;
    /// `acceptance` returns the acceptance judgment for the inputs file at `path`.
    fn acceptance(&mut self, path: &Text) -> Result<Value, Refusal>;
    /// `hit_gate` returns the hit gate's receipt and the identity of the campaign file at `path`.
    fn hit_gate(&mut self, path: &Text) -> Result<Value, Refusal>;
    /// `fis` returns the fault-injection episode of `profile` at `revision` that the receipts `files`
    /// names judge.
    fn fis(&mut self, profile: &Text, files: &Value, revision: &Text) -> Result<Value, Refusal>;
    /// `gameday` returns the parsed game-day run record at `path` and its identity.
    fn gameday(&mut self, path: &Text) -> Result<Value, Refusal>;
    /// `rerun` runs the game-day judge on the evidence directory `evidence` names.
    fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Refusal>;
    /// `rehearsal` returns the SHA-256 of the rehearsal record at `path`.
    fn rehearsal(&mut self, path: &Text) -> Result<Value, Refusal>;
    /// `forget` clears the map returned by [`Judges::seen`].
    fn forget(&mut self);
    /// `seen` maps each path the current call read, as its caller wrote it, to the SHA-256 of its
    /// bytes, in the order read.
    fn seen(&self) -> &Object;
}

/// `seen` holds what the current call read; `opened` and `trees` grow over the whole run, and
/// `trees` grows through [`Adapters::tree`] alone.
pub struct Adapters<'a> {
    ctx: &'a Committed,
    lane: &'a Lane<'a>,
    owning: &'a Object,
    hit_gate: &'a str,
    command: &'a [OsString],
    target: &'a Path,
    environ: &'a Environ,
    seen: Object,
    opened: BTreeSet<PathBuf>,
    trees: BTreeSet<PathBuf>,
}

impl<'a> Adapters<'a> {
    /// `new` holds `lane` as the hardware lane's judgment the hit gate takes, `owning` as the owning
    /// judges' digests by name, `hit_gate` as the hit gate judge's name in `owning`, and `command`,
    /// `target` and `environ` as what [`rerun`] takes.
    pub fn new(
        ctx: &'a Committed,
        lane: &'a Lane<'a>,
        owning: &'a Object,
        hit_gate: &'a str,
        command: &'a [OsString],
        target: &'a Path,
        environ: &'a Environ,
    ) -> Self {
        Self {
            ctx,
            lane,
            owning,
            hit_gate,
            command,
            target,
            environ,
            seen: Object::new(),
            opened: BTreeSet::new(),
            trees: BTreeSet::new(),
        }
    }

    /// `seen` maps each path the current call read, as its caller wrote it, to the SHA-256 of its
    /// bytes, in the order read.
    pub fn seen(&self) -> &Object {
        &self.seen
    }

    /// `forget` clears `seen`; `opened` and `trees` keep what the run recorded.
    pub fn forget(&mut self) {
        self.seen = Object::new();
    }

    /// `opened` holds each file path the adapters resolved after reading it, across the whole run.
    pub fn opened(&self) -> &BTreeSet<PathBuf> {
        &self.opened
    }

    /// `trees` holds every evidence tree [`Adapters::tree`] resolved over the run.
    pub fn trees(&self) -> &BTreeSet<PathBuf> {
        &self.trees
    }

    /// `read` returns the bytes of the file `path` names, read by [`read_file`] under its default
    /// limit, and records the SHA-256 of those bytes in `seen` under `path`, then the resolved path in
    /// `opened`.
    ///
    /// # Errors
    ///
    /// Each refusal of [`read_file`], with `what` as its subject and `path` written by
    /// [`Text::repr`] of the text as given; `<what> <repr> is unreadable: <reason>` with the reason
    /// `the path holds a surrogate that names no file` when `path.to_os()` returns `None`, then
    /// `embedded null byte` for a `path` that holds a NUL, each with `seen` and `opened` unchanged;
    /// a [`Refusal::fault`] where the read file's path does not resolve, with its digest in `seen`.
    pub fn read(&mut self, path: &Text, what: &str) -> Result<Vec<u8>, Refusal> {
        self.took(path, what).map(|(data, _)| data)
    }

    fn took(&mut self, path: &Text, what: &str) -> Result<(Vec<u8>, Text), Refusal> {
        let named = text!(what, " ", path.repr());
        let unreadable = |reason: &str| Refusal::refused(text!(named, " is unreadable: ", reason));
        let Some(name) = path.to_os() else {
            return Err(unreadable(UNENCODED));
        };
        if path.code_points().any(|code| code == 0) {
            return Err(unreadable(NUL));
        }
        let data = read_file(Path::new(&name), Form::Text, &Text::from(what), None).map_err(
            |refusal| {
                renamed(
                    refusal,
                    &text!(what, " ", Text::from_os(&name).repr()),
                    &named,
                )
            },
        )?;
        let digest = Text::from(python::hexdigest(&data));
        self.seen
            .insert(path.clone(), Value::String(digest.clone()));
        let resolved = paths::resolve(Path::new(&name)).map_err(|error| {
            Refusal::fault(text!(
                named,
                " was read and does not resolve: ",
                error.to_string()
            ))
        })?;
        self.opened.insert(resolved);
        Ok((data, digest))
    }

    /// # Errors
    ///
    /// The refusal of [`resolved`] under the subject `lane evidence`, with `trees` unchanged.
    pub fn tree(&mut self, evidence: &Text) -> Result<PathBuf, Refusal> {
        let root = resolved(evidence, "lane evidence")?;
        self.trees.insert(root.clone());
        Ok(root)
    }

    /// `hit_gate` reads the campaign file `path`, parses it and returns `{receipt, identity}`: the hit
    /// gate's receipt of the campaign under the context's manifest and catalog, whose `judge_sha256`
    /// is the entry of `owning` under the hit gate judge's name, and `identity` with
    /// `campaign_sha256` and the receipt's [`canonical`] digest as `receipt_sha256`.
    ///
    /// # Errors
    ///
    /// `hit_gate` passes on the refusals of [`Adapters::read`], [`recovery_packages::parse`] and
    /// [`hit_gate::judge`], and returns a [`Refusal::fault`] where `owning` holds no text under the
    /// hit gate judge's name.
    pub fn hit_gate(&mut self, path: &Text) -> Result<Value, Refusal> {
        const WHAT: &str = "hit-gate campaign";
        let (data, digest) = self.took(path, WHAT)?;
        let ids: Vec<Value> = self
            .ctx
            .context
            .catalog
            .iter()
            .map(|(id, _)| Value::String(id.clone()))
            .collect();
        let ids = ObligationIds::of(&ids)?;
        let campaign = recovery_packages::parse(&data, &Text::from(WHAT))?;
        let Some(Value::String(judge_sha256)) = self.owning.get(self.hit_gate) else {
            return Err(Refusal::fault(text!(
                "the owning judges hold no digest under ",
                self.hit_gate
            )));
        };
        let receipt = hit_gate::judge(
            &self.ctx.document,
            &Text::from(self.ctx.acceptance_ctx.manifest_sha256.as_str()),
            &ids,
            &campaign,
            self.lane,
            Some(&digest),
            judge_sha256,
        )?;
        let mut identity = Object::new();
        identity.insert("campaign_sha256", Value::String(digest));
        identity.insert("receipt_sha256", Value::String(canonical(&receipt).into()));
        Ok(pair("receipt", receipt, identity))
    }

    /// `rehearsal` returns `{record_sha256}`, the SHA-256 of the bytes of the rehearsal record at
    /// `path`.
    ///
    /// # Errors
    ///
    /// `rehearsal` passes on the refusals of [`Adapters::read`].
    pub fn rehearsal(&mut self, path: &Text) -> Result<Value, Refusal> {
        let (_, digest) = self.took(path, "rehearsal record")?;
        let mut result = Object::new();
        result.insert("record_sha256", Value::String(digest));
        Ok(Value::Object(result))
    }

    /// `gameday` returns `{record, identity}`: the parsed run record at `path`, and `identity` with
    /// `record_sha256` and `date`, the record's own where [`dated`] holds for it and null otherwise.
    ///
    /// # Errors
    ///
    /// `gameday` passes on the refusals of [`Adapters::read`] and [`recovery_packages::parse`], then
    /// refuses, in this order, `the game-day run record is no object` and
    /// `the game-day run record's <names> are not text`, `<names>` being the [`python::repr`] of the
    /// list of the members of [`RUN_TEXTS`] that stand, are not null and are no text, in that
    /// table's order.
    pub fn gameday(&mut self, path: &Text) -> Result<Value, Refusal> {
        let (data, digest) = self.took(path, RUN_RECORD)?;
        let run = recovery_packages::parse(&data, &Text::from(RUN_RECORD))?;
        let Value::Object(fields) = &run else {
            return Err(Refusal::refused(Text::from(
                "the game-day run record is no object",
            )));
        };
        let wrong: Vec<Value> = RUN_TEXTS
            .iter()
            .filter(|name| {
                fields
                    .get(name)
                    .is_some_and(|value| !matches!(value, Value::Null | Value::String(_)))
            })
            .map(|name| Value::String(Text::from(*name)))
            .collect();
        if !wrong.is_empty() {
            return Err(Refusal::refused(text!(
                "the game-day run record's ",
                python::repr(&Value::Array(wrong)),
                " are not text"
            )));
        }
        let date = match fields.get("date") {
            Some(date) if dated(date) => date.clone(),
            _ => Value::Null,
        };
        let mut identity = Object::new();
        identity.insert("record_sha256", Value::String(digest));
        identity.insert("date", date);
        Ok(pair("record", run, identity))
    }

    /// When `evidence` is `Some`, `rerun` records the directory with [`Adapters::tree`]. In either
    /// case it returns [`rerun`] of `evidence` under the context's parsed game-day catalog, null where
    /// its file is absent, and the context's parsed fault-injection profiles file whole.
    ///
    /// # Errors
    ///
    /// `rerun` passes on the refusals of [`resolved`] and [`rerun`].
    pub fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Refusal> {
        if let Some(evidence) = evidence {
            self.tree(evidence)?;
        }
        let absent = Value::Null;
        let catalog = self.ctx.context.gamedays.as_ref().unwrap_or(&absent);
        rerun(
            self.command,
            self.target,
            evidence,
            catalog,
            &self.ctx.context.fis,
            self.environ,
        )
    }
}

fn pair(name: &str, value: Value, identity: Object) -> Value {
    let mut result = Object::new();
    result.insert(name, value);
    result.insert("identity", Value::Object(identity));
    Value::Object(result)
}

/// `resolved` returns `path` with its links followed by [`paths::resolve`].
///
/// # Errors
///
/// `resolved` refuses with `<what> <repr> does not resolve: <reason>`, where `<repr>` is
/// [`Text::repr`] of `path`. The first component of `path` that holds a NUL or a surrogate
/// `path.to_os()` gives no bytes for decides the reason: `the path holds a surrogate that names no
/// file` where that component holds such a surrogate and `embedded null byte` otherwise. If the
/// path ahead of that component fails to resolve, the surrogate reason applies where `path` holds
/// such a surrogate and the NUL reason otherwise. A path with neither gets the text of the error
/// [`paths::resolve`] returns.
pub fn resolved(path: &Text, what: &str) -> Result<PathBuf, Refusal> {
    resolving(path, what).map(|(_, resolved)| resolved)
}

fn resolving(path: &Text, what: &str) -> Result<(OsString, PathBuf), Refusal> {
    let refused = |reason: &str| {
        Refusal::refused(text!(what, " ", path.repr(), " does not resolve: ", reason))
    };
    if let Some(reason) = unresolvable(path) {
        return Err(refused(reason));
    }
    let name = path.to_os().ok_or_else(|| refused(UNENCODED))?;
    let resolved = paths::resolve(Path::new(&name)).map_err(|error| refused(&error.to_string()))?;
    Ok((name, resolved))
}

/// `unresolvable` returns the reason for the first component of `path` that holds a NUL or a
/// surrogate outside U+DC80 to U+DCFF. If that component holds both, it returns `UNENCODED`. Where
/// [`paths::resolve`] refuses the path ahead of that component, the whole of `path` decides between
/// the two reasons in the same way.
fn unresolvable(path: &Text) -> Option<&'static str> {
    let codes: Vec<u32> = path.code_points().collect();
    let unencodable =
        |code: &u32| (0xD800..=0xDFFF).contains(code) && !(0xDC80..=0xDCFF).contains(code);
    let mut start = 0;
    while start <= codes.len() {
        let end = codes[start..]
            .iter()
            .position(|&code| code == u32::from(b'/'))
            .map_or(codes.len(), |at| start + at);
        let component = &codes[start..end];
        if component.iter().any(unencodable) || component.contains(&0) {
            let ahead = Text::from_code_points(codes[..start].iter().copied())
                .and_then(|ahead| ahead.to_os())
                .is_some_and(|ahead| paths::resolve(Path::new(&ahead)).is_ok());
            let judged = if ahead { component } else { &codes[..] };
            return Some(if judged.iter().any(unencodable) {
                UNENCODED
            } else {
                NUL
            });
        }
        start = end + 1;
    }
    None
}

/// `renamed` writes `named` in place of `lead` at the start of the sentence of `refusal`, keeping
/// its kind.
fn renamed(refusal: Refusal, lead: &Text, named: &Text) -> Refusal {
    let sentence = refusal.sentence();
    if lead == named || !sentence.starts_with(lead) {
        return refusal;
    }
    let rest = sentence.code_points().skip(lead.code_points().count());
    let Some(rest) = Text::from_code_points(rest) else {
        return refusal;
    };
    let sentence = text!(named, rest);
    match refusal.kind() {
        Kind::Refused => Refusal::refused(sentence),
        Kind::Fault => Refusal::fault(sentence),
    }
}

/// `guard_output` admits `path` as the place of a receipt the run creates. `named` holds the
/// caller's further evidence: the record, the inputs file and the files of the judging programs.
///
/// # Errors
///
/// `guard_output` returns the first error that applies: the refusal of [`resolved`] of `path` with
/// the subject `--output`; a [`Refusal::fault`] where a path of `named` or a pinned path under the
/// context's root holds a NUL or does not resolve; `--output <repr> names evidence this run read`
/// where the resolved `path` equals one of those paths resolved or a member of `opened`, or
/// starts with a member of `trees` by whole components; and
/// `--output <repr> names an existing entry: the judge creates its receipt and replaces no file`
/// where `fs::symlink_metadata` of `path` succeeds, a dangling link included.
pub fn guard_output(path: &Text, judges: &Adapters<'_>, named: &[PathBuf]) -> Result<(), Refusal> {
    let (name, target) = resolving(path, "--output")?;
    let root = &judges.ctx.context.root;
    let pinned = PINS.iter().map(|(_, file, _)| root.join(file));
    let mut read = BTreeSet::new();
    for file in named.iter().cloned().chain(pinned) {
        let file = resolved(&Text::from_os(file.as_os_str()), "the evidence path")
            .map_err(|refusal| Refusal::fault(refusal.sentence().clone()))?;
        read.insert(file);
    }
    if read.contains(&target)
        || judges.opened.contains(&target)
        || judges.trees.iter().any(|tree| target.starts_with(tree))
    {
        return Err(Refusal::refused(text!(
            "--output ",
            path.repr(),
            " names evidence this run read"
        )));
    }
    if fs::symlink_metadata(name).is_ok() {
        return Err(Refusal::refused(text!(
            "--output ",
            path.repr(),
            " names an existing entry: the judge creates its receipt and replaces no file"
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "judges_tests.rs"]
mod tests;
