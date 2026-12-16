//! The pointer rule of `admit`: each ledger the command reads points at records of the
//! obligation catalog, and an entry whose link does not resolve is refused by name. A row of a
//! verification ledger names its record in its `judge`; a lane-backed property of a formal
//! ledger, one whose `intent.ref` names a record, names it there, and a held status carries the
//! evidence form the credit job writes. [`judgment`] reads the set of ledgers as one value,
//! judges each at the head and, with a base, against the merge base. The rule reads a row's link
//! to a `workspace` or a `quint` record and a property's link to a `quint` record, and refuses
//! every other link until its reading is added: [`row_gap`] holds the jobs a row links,
//! [`property_gap`] the lane whose target and evidence form a property is held to, and the items
//! module the items that lane's credit is compared by.

use std::ffi::OsString;
use std::path::Path;

use super::admit::CATALOG;
use super::checker::QUINT;
use super::fault::Fault;
use super::pointer_frozen::frozen;
use super::pointer_items::{Registered, differing, property_items};
use super::pointer_ledgers::{Kind, Ledger, entries, entry, held, read, refused};
use super::pointer_links::{
    HELD_BOUNDED, JUDGE_FORM, KEPT, REF_FORM, UNCHECKED, check, judge, linked, reference, text,
    texts,
};
use super::pointer_sides::{Tree, plain};
use super::pointer_standing as standing;
use super::report::{Refusal, TOOL};
use super::shared::nonblank;
use crate::environ::Environ;
use crate::json::{Object, Text, Value};
use crate::judge_quint::MODELS;

/// A link that does not resolve: a wrong ledger, row, record or job, or a missing file.
const LINK: &str = "ledger-link";
/// An entry the rule cannot read as a link.
const NO_LINK: &str = "ledger-no-link";
/// A status of a lane-backed property without its evidence form.
const HELD: &str = "ledger-held";
/// The notice of the properties the rule leaves to the formal validator.
const LEFT: &str = "ledger-left";
/// A verification ledger's project file that is missing or gives no list to compare.
const PROJECT_FILE: &str = "ledger-project";
/// The job whose records a row links beside [`QUINT`].
const WORKSPACE: &str = "workspace";
/// The directory of the Quint case runner, a file of which a Quint target's paths hold.
const QUINT_RUNNER: &str = "crates/kestrike-tools/src/quint_check/";

/// What the rule found: its refusals, its notice lines and the paths of the ledgers it read.
#[derive(Default)]
pub(super) struct Pointed {
    pub refusals: Vec<Refusal>,
    pub notices: Vec<String>,
    pub read: Vec<Value>,
}

/// The working tree with its registries, and the side of each commit a `check` names, made
/// once: a commit's catalog and expected-outcome file are read once for every property that
/// names it.
struct Reached<'a> {
    tree: Tree<'a>,
    registered: &'a Registered<'a>,
    sides: Vec<(&'a str, Option<Registered<'a>>)>,
}

impl<'a> Reached<'a> {
    /// `side` is the side of `commit`, and `None` where the head reaches no such commit.
    fn side(&mut self, commit: &'a str) -> Result<Option<&Registered<'a>>, Fault> {
        let at = match self.sides.iter().position(|(held, _)| *held == commit) {
            Some(at) => at,
            None => {
                let side = self.tree.reached(commit)?.map(Registered::at);
                self.sides.push((commit, side));
                self.sides.len() - 1
            }
        };
        Ok(self.sides[at].1.as_ref())
    }
}

/// What the rule finds of an entry it does not pass.
enum Gap {
    /// A refusal's code and the reason behind the entry's name.
    Refused(&'static str, String),
    /// A property the rule refuses nothing of and leaves to the formal validator.
    Left,
}

/// `gap` is the answer of a rule that refuses its entry for `reason`.
fn gap(reason: impl Into<String>) -> Result<Option<String>, Fault> {
    Ok(Some(reason.into()))
}

/// `row_gap` says why the link of the row `id` does not resolve in the working tree's catalog.
fn row_gap(
    tree: &Registered,
    ledger: &Ledger,
    id: &str,
    row: &Object,
) -> Result<Option<Gap>, Fault> {
    let Some(named) = judge(row) else {
        let reason = format!("its judge is not `{JUDGE_FORM}`");
        return Ok(Some(Gap::Refused(NO_LINK, reason)));
    };
    let (job, linked) = (named.job, named.record);
    let held = match tree.record(linked)? {
        Some(Value::Object(held)) => text(held, "job"),
        _ => None,
    };
    let reason = if named.ledger != ledger.path {
        format!("its judge names the ledger {}, not its own", named.ledger)
    } else if named.row != id {
        format!("its judge names the row {}, not itself", named.row)
    } else if held != Some(job) {
        format!("{CATALOG} holds no record {linked} of the job {job}, which its judge names")
    } else if ![WORKSPACE, QUINT].contains(&job) {
        format!("the rule reads no link of a row to a record of the job {job}")
    } else {
        return Ok(None);
    };
    Ok(Some(Gap::Refused(LINK, reason)))
}

/// `quint_target_gap` says why the target of a property that links a Quint record does not
/// stand in the tree: its `artifact` is the directory the Quint lane reads its models from, each
/// of its `paths` is a file, and the paths hold a model file directly under the artifact and a
/// file of the case runner's directory.
fn quint_target_gap(
    tree: &Tree,
    ledger: &Ledger,
    property: &Object,
) -> Result<Option<String>, Fault> {
    let named = text(property, "target").and_then(|id| entry(&ledger.doc, "targets", id));
    let Some(target) = named else {
        return gap("its target is no target of the ledger");
    };
    let artifact = text(target, "artifact").unwrap_or_default();
    if artifact != MODELS {
        return gap(format!(
            "its target's artifact is not {MODELS}, the directory the Quint lane reads its models from"
        ));
    }
    let Some(paths) = texts(target.get("paths")) else {
        return gap("its target's paths are no array of texts");
    };
    let (mut model, mut runner) = (false, false);
    for path in paths {
        if tree.side.file(path)?.is_none() {
            return gap(format!("its target's path {path:?} is no file of the tree"));
        }
        let under = path
            .strip_prefix(MODELS)
            .and_then(|rest| rest.strip_prefix('/'));
        model |= under.is_some_and(|name| name.ends_with(".qnt") && !name.contains('/'));
        runner |= path.starts_with(QUINT_RUNNER);
    }
    Ok((!(model && runner)).then(|| {
        format!(
            "its target's paths hold no .qnt model directly under {MODELS}/ beside a file under {QUINT_RUNNER}"
        )
    }))
}

/// `held_gap` says why the status of a property that links the Quint record `linked` lacks its
/// evidence form. The property's id gives the path of its record file. An `unchecked` property
/// carries no `check`, no `bounds` and nothing at that path. A `held-bounded` one carries the
/// `check` `quint:<record>@<commit>`, a `bounds` text and a record file of exactly its `status`,
/// `bounds` and `check`; the head reaches the commit, and each item [`property_items`] compares
/// equals the working tree's there. Any other status is refused.
fn held_gap<'a>(
    reached: &mut Reached<'a>,
    ledger: &Ledger,
    id: &str,
    property: &'a Object,
    linked: &str,
) -> Result<Option<String>, Fault> {
    let (tree, registered) = (reached.tree, reached.registered);
    let file = ledger.beside(&format!("records/properties/{id}.json"));
    if !plain(&file) {
        return gap(format!(
            "its id gives {file:?} as its record file, which is no path the rule reads"
        ));
    }
    let written = |name: &str| property.get(name).filter(|value| **value != Value::Null);
    let (noted, bounds) = (written("check"), written("bounds"));
    let status = text(property, "status");
    if status == Some(UNCHECKED) {
        let bare = noted.is_none() && bounds.is_none() && !tree.holds(&file);
        return Ok((!bare).then(|| {
            format!("it reads unchecked and carries a check, a bounds or the record file {file}")
        }));
    }
    if status != Some(HELD_BOUNDED) {
        return gap("its status is none a lane-backed property reads: unchecked or held-bounded");
    }
    let own = check(noted).filter(|named| named.job == QUINT && named.record == linked);
    let Some(commit) = own.map(|named| named.commit) else {
        return gap(format!(
            "its check is not `{QUINT}:{linked}@<commit>`, the commit in 40 lower-case hexadecimal digits"
        ));
    };
    if !bounds.is_some_and(nonblank) {
        return gap("it holds no bounds text");
    }
    let exact = match tree.side.json(&file)? {
        Some(Value::Object(filed)) => {
            let same = |name: &&str| filed.get(name) == property.get(name);
            filed.len() == KEPT.len() && KEPT.iter().all(same)
        }
        _ => false,
    };
    if !exact {
        return gap(format!(
            "its record file {file} does not hold exactly its status, bounds and check"
        ));
    }
    let Some(at) = reached.side(commit)? else {
        return gap(format!(
            "its check names {commit}, which is no commit the head reaches"
        ));
    };
    let then = held(&at.side, &ledger.path)?;
    let then = then.map_or(Value::Null, |(_, then)| then);
    let Some(judged) = entry(&then, Kind::Formal.member(), id) else {
        return gap(format!(
            "the commit {commit} its check names holds no such property in this ledger"
        ));
    };
    let was = property_items(at, &then, judged)?;
    let is = property_items(registered, &ledger.doc, property)?;
    Ok(differing(&was, &is).map(|item| {
        format!("{item} at the commit {commit} its check names differs from the working tree's")
    }))
}

/// `property_gap` says why the property `id` is refused at the head, and answers [`Gap::Left`]
/// for a property with no link and no `check` of the lane form. A property is held to the lane
/// of the record it links in the working tree's catalog: the Quint lane's target rule and
/// evidence form, and no other lane's until its reading is added.
fn property_gap<'a>(
    reached: &mut Reached<'a>,
    ledger: &Ledger,
    id: &str,
    property: &'a Object,
) -> Result<Option<Gap>, Fault> {
    let refused = |code, reason: String| Ok(Some(Gap::Refused(code, reason)));
    let Some(named) = linked(property) else {
        let named = Text::from(CATALOG);
        if reference(property).is_some_and(|held| held.contains(&named)) {
            let form =
                format!("its intent.ref names the catalog and is not `{REF_FORM}<record id>`");
            return refused(NO_LINK, form);
        }
        if check(property.get("check")).is_some() {
            let reason = "its check has a lane's form, and its intent.ref names no record";
            return refused(NO_LINK, reason.into());
        }
        return Ok(Some(Gap::Left));
    };
    let job = match reached.registered.record(named)? {
        Some(Value::Object(record)) => text(record, "job"),
        _ => {
            let reason = format!("its intent.ref names the record {named}, which {CATALOG} lacks");
            return refused(NO_LINK, reason);
        }
    };
    if job != Some(QUINT) {
        let reason =
            format!("the rule reads no link of a property to the record {named} of its job");
        return refused(LINK, reason);
    }
    if let Some(reason) = quint_target_gap(&reached.tree, ledger, property)? {
        return refused(LINK, reason);
    }
    let held = held_gap(reached, ledger, id, property, named)?;
    Ok(held.map(|reason| Gap::Refused(HELD, reason)))
}

/// `head` adds the refusals and the notice of `ledger` at the head. A verification ledger is
/// refused where the project file beside it gives no `frozen_paths` that a later comparison
/// against this head could read.
fn head<'a>(
    reached: &mut Reached<'a>,
    ledger: &'a Ledger,
    pointed: &mut Pointed,
) -> Result<(), Fault> {
    let mut left = Vec::new();
    for (id, held) in entries(&ledger.doc, ledger.kind.member()) {
        let gap = match ledger.kind {
            Kind::Verification => row_gap(reached.registered, ledger, id, held)?,
            Kind::Formal => property_gap(reached, ledger, id, held)?,
        };
        match gap {
            Some(Gap::Left) => left.push(id),
            Some(Gap::Refused(code, reason)) => {
                pointed.refusals.push(ledger.refused(code, id, &reason));
            }
            None => (),
        }
    }
    if ledger.kind == Kind::Verification
        && let (project, Err(reason)) = frozen(&reached.tree.side, ledger, "tree")?
    {
        let reason = format!("{project}: {reason}");
        pointed
            .refusals
            .push(refused(PROJECT_FILE, &ledger.path, &reason));
    }
    if !left.is_empty() {
        pointed.notices.push(format!(
            "{TOOL}: {LEFT}: {}: the rule reads no link of these properties and leaves them to the formal validator: {}",
            ledger.path,
            left.join(", ")
        ));
    }
    Ok(())
}

/// `judgment` reads the ledgers `named` gives or the list file holds and judges each at the
/// head, with `catalog` as the working tree's catalog, and against `base`, the merge base of a
/// comparison. `base` also tells a deleted ledger from a path that names none and holds the
/// list to the base's.
///
/// # Errors
///
/// `judgment` returns the fault of a Git child that cannot run or cannot print a file its tree
/// lists, of a file the system refuses to read, of the catalog's reader for the working tree's
/// catalog, and of a working tree whose expected-outcome file the rule cannot read.
pub(super) fn judgment(
    top: &Path,
    environ: &Environ,
    catalog: &Value,
    named: &[OsString],
    base: Option<&str>,
) -> Result<Pointed, Fault> {
    let tree = Tree::new(top, environ);
    let base = base.map(|commit| tree.at(commit));
    let mut pointed = Pointed::default();
    let ledgers = read(&tree, base.as_ref(), named, &mut pointed.refusals)?;
    let (registered, base) = (
        Registered::tree(tree.side, catalog),
        base.map(Registered::at),
    );
    let mut reached = Reached {
        tree,
        registered: &registered,
        sides: Vec::new(),
    };
    for ledger in &ledgers {
        let path = Text::from(ledger.path.as_str());
        pointed.read.push(Value::String(path));
        head(&mut reached, ledger, &mut pointed)?;
        if let Some(base) = &base {
            standing::judgment(&registered, base, ledger, &mut pointed.refusals)?;
        }
    }
    Ok(pointed)
}
