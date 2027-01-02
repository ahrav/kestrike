use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{Committed, Faulted, PINS, dated, rerun};
use crate::environ::Environ;
use crate::hit_gate::{self, Form, Kind, Lane, ObligationIds, Refusal, read_file};
use crate::json::{Object, Value};
use crate::measurement_frame::canonical;
use crate::paths;
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text, try_text, try_written};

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
    /// `rerun` runs the game-day judge on the evidence directory `evidence` names. Its fault keeps
    /// the image the child printed ahead of it.
    fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Faulted>;
    /// `rehearsal` returns the SHA-256 of the rehearsal record at `path`.
    fn rehearsal(&mut self, path: &Text) -> Result<Value, Refusal>;
    /// `forget` clears the map returned by [`Judges::seen`].
    fn forget(&mut self);
    /// `seen` maps each path the current call read, as its caller wrote it, to the SHA-256 of its
    /// bytes, in the order read.
    fn seen(&self) -> &Object;
}

/// `Adapters` holds the `hit_gate`, `rehearsal`, `gameday` and `rerun` calls of [`Judges`] with
/// `seen` and `forget`. `seen` holds the reads since construction or the last `forget`, so a caller
/// that wants one call's reads calls `forget` ahead of that call; `opened` and `trees` grow over the
/// whole run, each path held by its exact bytes, and `trees` grows through [`Adapters::tree`] alone.
/// The adapters open the files and resolve the trees their caller names with the caller's authority,
/// whoever owns them.
pub struct Adapters<'a> {
    ctx: &'a Committed,
    lane: &'a Lane<'a>,
    owning: &'a Object,
    hit_gate: &'a str,
    command: &'a [OsString],
    target: &'a Path,
    environ: &'a Environ,
    seen: Object,
    opened: BTreeSet<OsString>,
    trees: BTreeSet<OsString>,
}

impl<'a> Adapters<'a> {
    /// `new` holds `lane` as the hardware lane's judgment the hit gate takes, `owning` as the owning
    /// judges' digests by name, `hit_gate` as the hit gate judge's name in `owning`, and `command`,
    /// `target` and `environ` as what [`rerun`](fn@rerun) takes.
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

    /// `seen` maps each path read since construction or the last `forget`, as its caller wrote it,
    /// to the SHA-256 of its bytes, in the order read. A refused call leaves the digests of the
    /// reads it made ahead of its refusal.
    pub fn seen(&self) -> &Object {
        &self.seen
    }

    /// `forget` clears `seen`; `opened` and `trees` keep what the run recorded.
    pub fn forget(&mut self) {
        self.seen = Object::new();
    }

    /// `opened` holds, across the whole run, the path `paths::resolve` gives for the name of each
    /// file the adapters read, resolved behind the read; that path can name another entry than the
    /// one the read opened. A read whose name then fails to resolve leaves its digest in `seen` and
    /// adds no path. `opened` also holds the path of each file [`Adapters::evidence`] recorded,
    /// which records the path by name resolution alone.
    pub fn opened(&self) -> &BTreeSet<OsString> {
        &self.opened
    }

    /// `trees` holds every evidence tree [`Adapters::tree`] resolved over the run.
    pub fn trees(&self) -> &BTreeSet<OsString> {
        &self.trees
    }

    pub fn ctx(&self) -> &'a Committed {
        self.ctx
    }

    /// `lane` returns the hardware lane's judgment [`Adapters::new`] took.
    pub fn lane(&self) -> &'a Lane<'a> {
        self.lane
    }

    /// `owning` returns the owning judges' digests by name that [`Adapters::new`] took.
    pub fn owning(&self) -> &'a Object {
        self.owning
    }

    /// `read` returns the bytes of the file `path` names, read by [`read_file`] under its default
    /// limit, and records the SHA-256 of those bytes in `seen` under `path`, then the resolved path in
    /// `opened`.
    ///
    /// # Errors
    ///
    /// Each refusal of [`read_file`], with `what` as its subject and `path` written by
    /// [`Text::repr`] of the text as given, or with the path as [`read_file`] wrote it where the
    /// allocator refuses the room to write it again; `<what> <repr> is unreadable: <reason>` with
    /// the reason `the path holds a surrogate that names no file` when `path.to_os()` returns
    /// `None`, then `embedded null byte` for a `path` that holds a NUL, each with `seen` and
    /// `opened` unchanged; a [`Refusal::fault`] where the read file's path does not resolve, with
    /// its digest in `seen`.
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
        let data = read_file(Path::new(&name), Form::Text, &Text::from(what), None)
            .map_err(|refusal| as_given(refusal, what, &name, &named))?;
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
        self.opened.insert(resolved.into_os_string());
        Ok((data, digest))
    }

    /// # Errors
    ///
    /// The refusal of [`resolved`] under the subject `lane evidence`, with `trees` unchanged.
    pub fn tree(&mut self, evidence: &Text) -> Result<PathBuf, Refusal> {
        let root = resolved(evidence, "lane evidence")?;
        self.trees.insert(root.clone().into_os_string());
        Ok(root)
    }

    /// `evidence` records in `opened` the path of a file another judge reads, as [`resolved`] gives
    /// it under the subject `what`, so [`guard_output`] refuses an output at that file. It resolves
    /// whatever text it is given, the empty text to the working directory, so its caller passes over
    /// a file that is no text or an empty text.
    ///
    /// # Errors
    ///
    /// If [`resolved`] fails, `evidence` returns its refusal and leaves `opened` unchanged.
    pub fn evidence(&mut self, path: &Text, what: &str) -> Result<PathBuf, Refusal> {
        let file = resolved(path, what)?;
        self.opened.insert(file.clone().into_os_string());
        Ok(file)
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
    /// case it returns [`rerun`](fn@rerun) of `evidence` under the context's parsed game-day catalog, null where
    /// its file is absent, and the context's parsed fault-injection profiles file whole.
    ///
    /// # Errors
    ///
    /// `rerun` passes on the refusals of [`resolved`] and [`rerun`](fn@rerun).
    pub fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Faulted> {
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

/// When every component of `path` is walkable, `resolved` delegates to [`paths::resolve_spelled`],
/// which keys each link it is resolving by the path's text as `path` spells it.
///
/// # Errors
///
/// `resolved` refuses with `<what> <repr> does not resolve: <reason>`, where `<repr>` is
/// [`Text::repr`] of `path`. It finds the first component that holds a NUL or a surrogate
/// `path.to_os()` gives no bytes for and checks the prefix ahead of it, its empty and `.` components
/// dropped, with `paths::walks_whole_spelled`.
/// If the walk of that prefix fails, in `paths::walks_whole_spelled` or in
/// `paths::realpath_spelled`, with a link that cannot be read, links nested more than
/// `paths::DEPTH` deep or, for a relative prefix, a working directory that cannot be read,
/// `resolved` refuses with the walk's error text as `<reason>`.
/// If the prefix walk is whole, that component gives `the path holds a surrogate that names no
/// file` where it holds such a surrogate and `embedded null byte` otherwise. If the prefix walk
/// stops at a link loop, `resolved` appends the remaining components to the prefix as
/// `paths::realpath_spelled` walks it and normalizes the combined path lexically: a surviving
/// component with such a surrogate gives the surrogate reason, else one with a NUL the NUL reason.
/// With neither, `resolved` returns the normalized path unless its lookup reports a loop, which it
/// refuses with `symlink loop from <path>`, `<path>` being the [`Text`] of the normalized path's
/// bytes. For a path with neither kind of component, `resolved` returns the path from
/// [`paths::resolve_spelled`] on success and uses its error text as `<reason>` on failure.
pub fn resolved(path: &Text, what: &str) -> Result<PathBuf, Refusal> {
    let refused = |reason: &str| {
        Refusal::refused(text!(what, " ", path.repr(), " does not resolve: ", reason))
    };
    let failed = |error: std::io::Error| refused(&error.to_string());
    let codes: Vec<u32> = path.code_points().collect();
    let Some((start, end)) = first_unwalkable(&codes) else {
        return paths::resolve_spelled(path).map_err(failed);
    };
    let ahead = pure(&codes[..start]);
    if paths::walks_whole_spelled(&ahead).map_err(failed)? {
        return Err(refused(reason_of(&codes[start..end])));
    }
    let walked = paths::realpath_spelled(&ahead).map_err(failed)?;
    let mut rest: Vec<u32> = Text::from_os(walked.as_os_str()).code_points().collect();
    if rest.last() != Some(&u32::from(b'/')) {
        rest.push(u32::from(b'/'));
    }
    rest.extend_from_slice(&codes[start..]);
    let (root, names) = normalized(&rest);
    let surviving = names.concat();
    if first_unwalkable(&surviving).is_some() {
        return Err(refused(reason_of(&surviving)));
    }
    let mut joined = vec![u32::from(b'/'); root];
    joined.extend_from_slice(&names.join(&u32::from(b'/')));
    let joined = PathBuf::from(encoded(&joined));
    match fs::metadata(&joined) {
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(Refusal::refused(text!(
            what,
            " ",
            path.repr(),
            " does not resolve: symlink loop from ",
            Text::from_os(joined.as_os_str())
        ))),
        _ => Ok(joined),
    }
}

fn unencodable(code: &u32) -> bool {
    (0xD800..=0xDFFF).contains(code) && !(0xDC80..=0xDCFF).contains(code)
}

/// `first_unwalkable` returns the code point range of the first `/`-separated component of `codes`
/// that holds a NUL or a surrogate outside U+DC80 to U+DCFF.
fn first_unwalkable(codes: &[u32]) -> Option<(usize, usize)> {
    let mut start = 0;
    while start <= codes.len() {
        let end = codes[start..]
            .iter()
            .position(|&code| code == u32::from(b'/'))
            .map_or(codes.len(), |at| start + at);
        let component = &codes[start..end];
        if component.iter().any(unencodable) || component.contains(&0) {
            return Some((start, end));
        }
        start = end + 1;
    }
    None
}

fn reason_of(codes: &[u32]) -> &'static str {
    if codes.iter().any(unencodable) {
        UNENCODED
    } else {
        NUL
    }
}

/// `encoded` holds `codes` as bytes, each surrogate U+DC80 to U+DCFF as the byte it escapes. Its
/// callers pass code points in which `first_unwalkable` finds no component.
fn encoded(codes: &[u32]) -> OsString {
    Text::from_code_points(codes.iter().copied())
        .and_then(|text| text.to_os())
        .expect("code points of a path text with no unencodable surrogate have bytes")
}

/// `pure` is the text of `codes` with its empty and `.` components dropped and `..` kept: exactly two
/// leading slashes stay, one or three or more stand as one, and a relative text with no component
/// left is `.`. Its callers pass code points that came from a [`Text`].
fn pure(codes: &[u32]) -> Text {
    let slash = u32::from(b'/');
    let root = if codes.starts_with(&[slash, slash]) && codes.get(2) != Some(&slash) {
        2
    } else {
        usize::from(codes.first() == Some(&slash))
    };
    let names: Vec<&[u32]> = codes
        .split(|&code| code == slash)
        .filter(|name| !name.is_empty() && *name != [u32::from(b'.')])
        .collect();
    let mut pure = vec![slash; root];
    pure.extend(names.join(&slash));
    if pure.is_empty() {
        pure.push(u32::from(b'.'));
    }
    Text::from_code_points(pure).expect("the code points of a text are a text's")
}

/// `normalized` returns the count of root slashes and the components of `codes`, the code points of
/// an absolute path: two root slashes where `codes` open with exactly two and one otherwise, with
/// empty and `.` components dropped and each `..` removing the component ahead of it, or nothing at
/// the root. Its caller passes the walked prefix, which is absolute, with the rest of the path; for
/// a relative path the result would gain a root slash and lose its leading `..` components.
fn normalized(codes: &[u32]) -> (usize, Vec<&[u32]>) {
    let slash = u32::from(b'/');
    let root = if codes.starts_with(&[slash, slash]) && codes.get(2) != Some(&slash) {
        2
    } else {
        1
    };
    let mut names: Vec<&[u32]> = Vec::new();
    for name in codes.split(|&code| code == slash) {
        match name {
            [] => {}
            [dot] if *dot == u32::from(b'.') => {}
            [dot, other] if *dot == u32::from(b'.') && *other == u32::from(b'.') => {
                names.pop();
            }
            name => names.push(name),
        }
    }
    (root, names)
}

/// `as_given` is `refusal`, a refusal of [`read_file`] for the file `name` under the subject `what`,
/// with `named` in the place of the file's name as [`read_file`] wrote it. The refusal can stand
/// behind a reservation the allocator has just refused, so `as_given` reserves that name and the
/// new sentence fallibly and returns `refusal` as it came where the allocator refuses either.
fn as_given(refusal: Refusal, what: &str, name: &OsStr, named: &Text) -> Refusal {
    let lead = try_text!(name)
        .and_then(|spelled| try_written(|out| spelled.write_repr(out, |_| false)))
        .and_then(|spelled| try_text!(what, " ", spelled));
    match lead {
        Ok(lead) => renamed(refusal, &lead, named),
        Err(_) => refusal,
    }
}

/// `renamed` writes `named` in place of `lead` at the start of the sentence of `refusal`, keeping
/// its kind and what it answers to [`Refusal::found_no_room`]. It reserves the new sentence
/// fallibly and returns `refusal` as it came where the allocator refuses that room.
fn renamed(refusal: Refusal, lead: &Text, named: &Text) -> Refusal {
    let sentence = refusal.sentence();
    if lead == named || !sentence.starts_with(lead) {
        return refusal;
    }
    let rest = lead.as_bytes().len()..sentence.as_bytes().len();
    let mut rewritten = Text::new();
    if rewritten
        .try_reserve(named.as_bytes().len() + rest.len())
        .is_err()
    {
        return refusal;
    }
    rewritten.push_text(named);
    rewritten.push_range(sentence, rest);
    match refusal.kind() {
        Kind::Refused => Refusal::refused(rewritten),
        Kind::Fault => refusal.fault_saying(rewritten),
    }
}

/// `guard_output` admits `path` as the place of a receipt the run creates. `named` holds the
/// caller's further evidence: the record, the inputs file and the files of the judging programs.
///
/// # Errors
///
/// `guard_output` returns the first error that applies: the refusal of [`resolved`] of `path` with
/// the subject `--output`; a [`Refusal::fault`] where [`resolved`] refuses a path of `named` or a
/// pinned path under the context's root; `--output <repr> names evidence this run read`
/// where the resolved `path` equals one of those paths resolved or a member of `opened`, or is a
/// member of `trees` or lies under one by whole components, each path compared by its exact bytes; and
/// `--output <repr> names an existing entry: the judge creates its receipt and replaces no file`
/// where `fs::symlink_metadata` of `path` succeeds, a dangling link included.
///
/// A named path may hold a NUL in a component that a later `..` removes behind a link loop:
/// [`resolved`] returns the normalized path for it where no component with a NUL or an unencodable
/// surrogate survives and the lookup of the normalized path reports no loop, and `guard_output`
/// compares the target with the resolved evidence paths once every named and pinned path has
/// resolved.
///
/// The test for an existing entry reads the path as given, so for a path that ends in `/` or `/.` it
/// misses an entry that is no directory, a regular file and a dangling link included;
/// `hit_gate::write_receipt` drops that ending, replaces the regular file and refuses the link.
pub fn guard_output(path: &Text, judges: &Adapters<'_>, named: &[PathBuf]) -> Result<(), Refusal> {
    let target = resolved(path, "--output")?.into_os_string();
    let root = &judges.ctx.context.root;
    let pinned = PINS.iter().map(|(_, file, _)| root.join(file));
    let mut read = BTreeSet::new();
    for file in named.iter().cloned().chain(pinned) {
        let file = resolved(&Text::from_os(file.as_os_str()), "the evidence path")
            .map_err(|refusal| Refusal::fault(refusal.sentence().clone()))?;
        read.insert(file.into_os_string());
    }
    if read.contains(&target)
        || judges.opened.contains(&target)
        || judges
            .trees
            .iter()
            .any(|tree| inside(target.as_bytes(), tree.as_bytes()))
    {
        return Err(Refusal::refused(text!(
            "--output ",
            path.repr(),
            " names evidence this run read"
        )));
    }
    if path
        .to_os()
        .is_some_and(|name| fs::symlink_metadata(name).is_ok())
    {
        return Err(Refusal::refused(text!(
            "--output ",
            path.repr(),
            " names an existing entry: the judge creates its receipt and replaces no file"
        )));
    }
    Ok(())
}

/// `inside` is whether `path` is `tree` or lies under it by whole components, byte for byte. Both are
/// absolute and lexically normalized, so `tree` ends in `/` only where it is a root.
fn inside(path: &[u8], tree: &[u8]) -> bool {
    path.strip_prefix(tree).is_some_and(|rest| {
        if tree.ends_with(b"/") {
            !rest.starts_with(b"/")
        } else {
            rest.is_empty() || rest.starts_with(b"/")
        }
    })
}

#[cfg(test)]
#[path = "judges_tests.rs"]
mod tests;
