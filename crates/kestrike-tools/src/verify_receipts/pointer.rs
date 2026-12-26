//! The pointer rule of `admit`: each ledger the command reads points at records of the
//! obligation catalog, and an entry whose link does not resolve is refused by name. A row of a
//! verification ledger names its record in its `judge`; a lane-backed property of a formal
//! ledger, one whose `intent.ref` names a record, names it there, and a held status carries the
//! evidence form the credit job writes. [`judgment`] reads the set of ledgers as one value,
//! judges each at the head and, with a base, against the merge base. The rule reads a row's link
//! to a record of the `workspace`, the `quint`, the `loom` or the `tlc` lane, a row's selection
//! of exact tests for the `workspace` lane and, of the library that holds its module, for the
//! `loom` lane, a row's link to each record its `assumptions` name and a property's link to a
//! `quint` record, and refuses every other link until its reading is added: [`row_gap`] holds
//! the jobs a row links, [`property_gap`] the lane whose target and evidence form a property
//! is held to, and the items module the items that lane's credit is compared by.

use std::ffi::OsString;
use std::path::Path;

use super::admit::{CATALOG, INVENTORY};
use super::checker::QUINT;
use super::fault::Fault;
use super::pointer_frozen::{frozen, project_beside};
use super::pointer_items::{Registered, differing, listed_case, property_items};
use super::pointer_ledgers::{Kind, Ledger, entries, entry, read, refused, shaped};
use super::pointer_links::{
    HELD_BOUNDED, JUDGE_FORM, Judge, KEPT, REF_FORM, Selection, UNCHECKED, VALUED, assumed, check,
    judge, linked, names_catalog, reference, rooted, sampled, text, texts, valued,
};
use super::pointer_sides::{Tree, plain};
use super::pointer_standing as standing;
use super::quint_cases::{Listed, Runner};
use super::report::{Refusal, TOOL};
use super::row::{formed, reported, unexpected};
use super::row_loom::{LOOM, library};
use super::row_tlc::TLC;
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
/// `WORD` identifies notices for bare catalog record IDs.
const WORD: &str = "ledger-word";
/// A verification ledger's project file that is missing or gives no list to compare.
const PROJECT_FILE: &str = "ledger-project";
/// A row selects `workspace` tests by id in a target that `row` can map to the judge's package.
pub(super) const WORKSPACE: &str = "workspace";
/// The rule links a row to a record of one of these jobs.
const LINKED: [&str; 4] = [WORKSPACE, QUINT, LOOM, TLC];
/// The target by which a judge names a package's library. The library's own name is Cargo's
/// to give, which the rule does not ask, so it holds a row of that target to no one name of
/// the inventory, and by [`library_gap`] to a package that the inventory lists.
const LIBRARY: &str = "lib";
/// The inventory's member of the packages whose test targets a lane of Cargo's reports, as
/// the command `row` reads it for [`reported`].
const ORDINARY: &str = "ordinary";
/// The directory of the Quint case runner, a file of which a Quint target's paths hold.
const QUINT_RUNNER: &str = "crates/kestrike-tools/src/quint_check/";
/// The files of [`QUINT_RUNNER`] that give a value to `depth` or `stepped`, the two members by
/// which the fields listing states a search under a step, for a case of every family: the
/// case's fields and the depth one past a bound (`case.rs`), the entry `BOUND` that the pin
/// is read from (`settings.rs`), the member with its pin (`stepped.rs`) and the listing that
/// writes both members (`listing.rs`).
const STATED_FOR_ALL: [&str; 4] = ["case.rs", "listing.rs", "settings.rs", "stepped.rs"];
/// The family of the Quint cases that check a projection's module of the one model [`JOINS`].
const JOIN: &str = "join";
const JOINS: &str = "joins";
/// The one input file that the Quint runner generates for a case, under this name for every
/// family: the instance module of the case. Every other input file of a case is a model of the
/// models' directory.
const INSTANCE: &str = "case.qnt";
/// The most bytes a file's name holds, which bounds a property id by its record file's name.
const NAME_MOST: usize = 255;
/// The most characters of a path that a refusal shows.
pub(super) const SHOWN: usize = 256;

/// What the rule found: its refusals, its notice lines and the paths of the ledgers it read.
#[derive(Default)]
pub(super) struct Pointed {
    pub refusals: Vec<Refusal>,
    pub notices: Vec<String>,
    pub read: Vec<Value>,
}

/// What the judgment of a ledger at the head reads beside the ledger: the working tree with its
/// registries, the declared test inventory as the admission read it, the Quint runner's listing of its cases, and the side of each commit a `check`
/// names, made once, so that a commit's catalog and expected-outcome file are read once for
/// every property that names it.
struct Head<'a> {
    tree: Tree<'a>,
    registered: &'a Registered<'a>,
    inventory: &'a Value,
    quint: &'a Runner,
    sides: Vec<(&'a str, Option<Registered<'a>>)>,
}

impl<'a> Head<'a> {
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

/// `shown` is `path` as a refusal shows it: quoted, and cut behind [`SHOWN`] characters with the
/// count of the bytes left out, so that one long path does not grow each refusal that names it.
pub(super) fn shown(path: &str) -> String {
    let cut: String = path.chars().take(SHOWN).collect();
    match path.len() - cut.len() {
        0 => format!("{path:?}"),
        more => format!("{cut:?} and {more} more bytes"),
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

/// `withheld` says which case of the Quint record `record`, which a link names as `linked`, the
/// lane withholds from credit, by the working tree's expected-outcome file as `tree` read it for
/// the outcomes it compares: the first such case of the record, with their count.
fn withheld(tree: &Registered, linked: &str, record: &Object) -> Result<Option<String>, Fault> {
    Ok(tree.blocked(record)?.map(|(first, count)| {
        format!(
            "its record {linked} holds a blocked case, which the lane withholds from credit: {} of {count} such cases",
            shown(&first.to_string())
        )
    }))
}

/// `assumed_gap` says why a record that the `assumptions` of `row` name does not resolve in
/// the working tree's catalog, for a row whose judge's own link resolves: the member is no list
/// of texts, so the rule reads no record of it; it names a record by an id that is none of
/// the form of [`valued`], which the command's detail would hold as other than one entry or
/// as an absolute path; the
/// catalog lacks a record it names, the first such in the member's order; or the row names a
/// record and is not of strength `sampled`, the one strength under which a row may assume
/// one. The command `row` gives no verdict on such a row, by the same two readings
/// ([`valued`], [`sampled`]), so no credit stands over one.
fn assumed_gap(tree: &Registered, row: &Object) -> Result<Option<Gap>, Fault> {
    let Some(assumed) = assumed(row) else {
        let reason = "its assumptions are no list of texts, so the rule reads no record they name";
        return Ok(Some(Gap::Refused(NO_LINK, reason.into())));
    };
    for id in &assumed {
        if !valued(id) {
            let id = shown(id);
            let reason = format!(
                "its assumptions name a record by the id {id}, which is no {VALUED}, so the rule reads no record of it"
            );
            return Ok(Some(Gap::Refused(NO_LINK, reason)));
        }
        if tree.record(id)?.is_none() {
            let id = shown(id);
            let reason = format!("its assumptions name the record {id}, which {CATALOG} lacks");
            return Ok(Some(Gap::Refused(LINK, reason)));
        }
    }
    if !assumed.is_empty() && !sampled(row) {
        let reason = "its assumptions name a record, which a row of strength sampled alone may";
        return Ok(Some(Gap::Refused(LINK, reason.into())));
    }
    Ok(None)
}

/// `library_gap` says why the lane's run reports the library of `package` under no name that
/// `inventory` lists: the inventory's packages hold no member of that name with a target
/// that [`reported`] takes for it, one that no other package lists. The library's own name is
/// none the rule knows, so a package with one such target passes, whichever target it is: a
/// package whose listed targets are integration tests alone, and one that has no library,
/// pass here and are refused by the command `row`, which reads the judged commit's targets.
fn library_gap(inventory: &Value, package: &str) -> Option<String> {
    fn under<'a>(held: Option<&'a Value>, name: &str) -> Option<&'a Value> {
        match held? {
            Value::Object(held) => held.get(name),
            _ => None,
        }
    }
    let listed = under(under(Some(inventory), ORDINARY), package);
    let targets = texts(under(listed, "targets")).unwrap_or_default();
    let own = |own: &&str| reported(inventory, package, LIBRARY, own).is_ok();
    (!targets.iter().any(own)).then(|| {
        format!(
            "the lane's run names no one target for the judge's {package} {LIBRARY}: {INVENTORY} lists no target for the package {package} that it lists for no other package"
        )
    })
}

/// `module_gap` says why the module of `named`, the judge of a row whose record is of the
/// judge's job, does not link the row: the module misfits the job, by [`Judge::unfit`], for a
/// record and for exact tests alike; or, for a record of a keyed job, `record`, the module is
/// another than the record's own `module`, or the record states none. A module whose run
/// would credit the record under `credit`'s rule, as a `scheduled` profile's covers a `pr`
/// record, is refused as another: a row names the module of its record. The record's module
/// is any text of the catalog, so the refusal shows it quoted and cut, by [`shown`].
pub(super) fn module_gap(named: &Judge, record: Option<&Object>) -> Option<String> {
    if let Some(unfit) = named.unfit("its judge names") {
        return Some(unfit);
    }
    let (module, linked) = (named.module?, named.record()?);
    match record.and_then(|record| text(record, "module")) {
        Some(own) if own == module => None,
        Some(own) => Some(format!(
            "its judge names the module {module:?}, and its record {linked} states the module {}",
            shown(own)
        )),
        None => Some(format!(
            "its judge names the module {module:?}, and its record {linked} states no module"
        )),
    }
}

/// `row_gap` says why the link of the row `id` does not resolve in the working tree's catalog:
/// its judge holds a value that names an absolute path, by the one reading of a judge's value
/// that the command `row` holds its own words to ([`rooted`]), as a record's or a row's id that opens
/// with `/` or holds a `/` directly behind a `:`, whatever follows the `/`; its
/// judge names another ledger or row than its own or a project file that is no file of the
/// tree, its record is none of the catalog under the named job, its module misfits its job or
/// is another than its record's own, by [`module_gap`], behind that refusal of its record and
/// ahead of each other refusal of its selection, or its exact tests are selected
/// of a target that the command `row` cannot map: the
/// lane's run reports a target by its executable's name, the judge's word with `_` for each
/// `-`, which the inventory lists for the judge's package and for no other, by the reading
/// the command holds its own plan to ([`reported`]); a judge's [`LIBRARY`] is held to a
/// package the inventory lists, by [`library_gap`]. The rule accepts exact test selections
/// only for `workspace` and `loom`, and for `loom` only of the package and the library that
/// [`library`] returns for the judge's module. A row whose
/// `mutant.expect` is a text is held to the form by which the command takes a rejection,
/// by the command's own reading ([`unexpected`]); the rule reads nothing else of a mutant and runs none. It also says why a row that reads `credited` stands over
/// a Quint record with a case the lane withholds from credit, whether or not that case's block
/// changed against a base, or with a case the Quint runner lists not once or whose expected
/// outcome is not the entry the lane pins for it. A row that it refuses for none of these is
/// held to the records its `assumptions` name, by [`assumed_gap`].
///
/// What it still passes, on which the command `row` gives no verdict: a row with no statement
/// path or with a mutant that lacks a member, holds an old or a new text of two lines or
/// states its expected text as no text, which the command refuses by the row alone; under
/// `--mutant`, an expected text that is a part of a selected test's id and a mutant whose
/// target no frozen path covers; and each
/// row that the command refuses by the judged commit's targets, which the rule does not read.
fn row_gap(head: &Head, ledger: &Ledger, id: &str, row: &Object) -> Result<Option<Gap>, Fault> {
    let tree = head.registered;
    let Some(named) = judge(row) else {
        let reason = format!("its judge is not {JUDGE_FORM}");
        return Ok(Some(Gap::Refused(NO_LINK, reason)));
    };
    if let Some(word) = named.words().into_iter().find(|word| rooted(word)) {
        let reason = format!(
            "its judge holds an absolute path, {word}, which no receipt's key holds, so the command row gives no verdict on the row"
        );
        return Ok(Some(Gap::Refused(NO_LINK, reason)));
    }
    let job = named.job;
    let record = match named.record().map(|linked| tree.record(linked)) {
        Some(found) => match found? {
            Some(Value::Object(held)) => Some(held),
            _ => None,
        },
        None => None,
    };
    let unfiled = match named.project {
        Some(project) if tree.side.file(project)?.is_none() => Some(project),
        _ => None,
    };
    let held = record.and_then(|record| text(record, "job"));
    let credited = job == QUINT && text(row, "status") == Some("credited");
    let unexpected = match row.get("mutant") {
        Some(Value::Object(mutant)) => text(mutant, "expect").and_then(unexpected),
        _ => None,
    };
    let unformed = formed(row).err();
    let reason = if named.ledger != ledger.path {
        format!("its judge names the ledger {}, not its own", named.ledger)
    } else if named.row != id {
        format!("its judge names the row {}, not itself", named.row)
    } else if let Some(project) = unfiled {
        format!("its judge names the project file {project}, which is no file of the tree")
    } else if let Some(why) = unexpected {
        format!("the command row takes no rejection by its mutant.expect: it holds a mutant {why}")
    } else if let Some(why) = unformed {
        format!("the command row gives no verdict on the row: it {why}")
    } else {
        match named.selection {
            Selection::Record(linked) if held != Some(job) => format!(
                "{CATALOG} holds no record {linked} of the job {job}, which its judge names"
            ),
            _ if let Some(reason) = module_gap(&named, record) => reason,
            Selection::Record(_) if !LINKED.contains(&job) => {
                format!("the rule reads no link of a row to a record of the job {job}")
            }
            Selection::Record(linked) => {
                let Some(record) = record.filter(|_| credited) else {
                    return assumed_gap(tree, row);
                };
                let withheld = withheld(tree, linked, record)?;
                let gap = match withheld {
                    Some(reason) => Some(reason),
                    None => tree.unpinned(record, head.quint.cases()?)?,
                };
                let Some(reason) = gap else {
                    return assumed_gap(tree, row);
                };
                reason
            }
            Selection::Exact {
                package, target, ..
            } if job == LOOM => {
                let module = named.module.unwrap_or_default();
                let gap = match library(head.inventory, module) {
                    Ok((own, _)) if own == package && target == LIBRARY => None,
                    Ok((own, _)) => Some(format!(
                        "the lane's run of the module {module} reports the library of the package {own} alone, and its judge names {package} {target}"
                    )),
                    Err(undeclared) => Some(undeclared),
                };
                match gap {
                    Some(gap) => gap,
                    None => return assumed_gap(tree, row),
                }
            }
            Selection::Exact { .. } if job != WORKSPACE => format!(
                "its judge selects exact tests, which the rule reads for the jobs {WORKSPACE} and {LOOM} alone"
            ),
            Selection::Exact {
                package, target, ..
            } => {
                let unmapped = match target {
                    LIBRARY => library_gap(head.inventory, package),
                    _ => reported(head.inventory, package, target, &target.replace('-', "_"))
                        .err()
                        .map(|unmapped| unmapped.reason().to_string()),
                };
                match unmapped {
                    Some(unmapped) => unmapped,
                    None => return assumed_gap(tree, row),
                }
            }
        }
    };
    Ok(Some(Gap::Refused(LINK, reason)))
}

/// `family_model` is the model file that the Quint cases of `family` name: the file of the
/// family, `quint/<family>.qnt`, and the one file of the joined model for the family of its
/// projections. A case's replacements are made in that file's text, a join case's in the text
/// of its projection's module there.
pub(super) fn family_model(family: &str) -> String {
    let stem = if family == JOIN { JOINS } else { family };
    format!("{MODELS}/{stem}.qnt")
}

/// What [`record_models`] reads of a record's cases.
struct Cited<'a> {
    /// Each model file that the family of one of the cases names, once.
    models: Vec<String>,
    /// The listed name of each case, in the record's order.
    cases: Vec<&'a str>,
    /// Each of the record's tests that the runner lists as an exhaustive check, in the
    /// record's order.
    exhaustive: Vec<&'a Listed>,
}

/// `record_models` is each model file that the family of a case of `record` names, by the Quint
/// runner's listing of its cases' fields: the file of the case's family, `quint/<family>.qnt`,
/// and the one file of the joined model for the family of its projections. It reads no file and
/// asks the runner for no case's inputs: [`input_models`] adds the models that only the
/// runner's listing of a case's inputs names. Beside the models it returns the listed name of
/// each case, in the record's order, and each of the record's tests that the runner lists as
/// an exhaustive check. A record names its cases as the texts of
/// its `tests` and the `test` of each of its `controls`, both lists, and each is judged at its
/// place in that order: where one of the two is no list or holds a value that is no text, where
/// a name is no text of the language, or where the runner lists a name not once, no model
/// stands for it, and the error says which, by the case's name where it has one. Each
/// name is resolved to its one listed case by [`listed_case`], and no other reading of a
/// record's cases stands beside that one at the head.
fn record_models<'a>(head: &Head<'a>, record: &Object) -> Result<Result<Cited<'a>, String>, Fault> {
    const UNREAD: &str = "its record's tests, or the tests of its controls, are no lists of texts";
    let (Some(Value::Array(controls)), Some(Value::Array(tests))) =
        (record.get("controls"), record.get("tests"))
    else {
        return Ok(Err(UNREAD.into()));
    };
    let controls = controls.iter().map(|control| match control {
        Value::Object(control) => control.get("test"),
        _ => None,
    });
    let quint: &'a Runner = head.quint;
    let listed = quint.cases()?;
    let (count, mut models, mut exhaustive) = (tests.len(), Vec::new(), Vec::new());
    let mut cases = Vec::new();
    for (at, case) in tests.iter().map(Some).chain(controls).enumerate() {
        let Some(Value::String(case)) = case else {
            return Ok(Err(UNREAD.into()));
        };
        let found = match listed_case(listed, case) {
            Ok(found) => found,
            Err(reason) => return Ok(Err(reason)),
        };
        if at < count && found.exhaustive {
            exhaustive.push(found);
        }
        let model = family_model(&found.family);
        if !models.contains(&model) {
            models.push(model);
        }
        cases.push(found.name.as_str());
    }
    Ok(Ok(Cited {
        models,
        cases,
        exhaustive,
    }))
}

/// `input_models` adds to `models` each input file that the runner writes for a case of `cited`
/// but [`INSTANCE`], the one it generates, as a file of the models' directory, by the runner's
/// listing of those cases' inputs. To list a case's inputs the runner reads each of its models
/// by its path, so the listing is asked only behind the caller's reading of the family models,
/// and behind a walk of the models' directory that follows no link: an entry there that is a
/// model by its name and no regular file is the reason returned, and the runner is not started
/// over it. A listing the runner refuses of its own accord, as for a model it cannot open, is
/// a reason as well, with the runner's sentence, and so is a case whose inputs the listing
/// lacks. The runner is started once for the cases: [`Runner::inputs`] reads the refusal from
/// that start's own end.
///
/// # Errors
///
/// `input_models` returns the crash of the walk, and the fault of the runner's listing where
/// the runner does not refuse it by its own sentence: a listing whose read found no room ends
/// the run with that fault, and so does a listing that the runner ended with a status of its
/// own because its read of a model's text found no room.
fn input_models(
    head: &Head,
    cited: &[&str],
    models: &mut Vec<String>,
) -> Result<Option<String>, Fault> {
    if let Some(entry) = head.tree.irregular(MODELS, ".qnt")? {
        return gap(format!(
            "the models' directory holds {entry}, which is no regular file of the tree, so the Quint runner, which reads a case's models by their paths, is asked for no case's inputs"
        ));
    }
    let inputs = match head.quint.inputs(cited)? {
        Ok(inputs) => inputs,
        Err(said) => {
            return gap(format!(
                "the Quint runner refuses to list the inputs of the cases its record names: {}",
                shown(&said)
            ));
        }
    };
    for case in cited {
        let Some(names) = inputs.get(*case) else {
            let case = shown(case);
            return gap(format!(
                "its record names the case {case}, whose inputs the Quint runner does not list"
            ));
        };
        for name in names {
            let model = format!("{MODELS}/{name}");
            if name != INSTANCE && !models.contains(&model) {
                models.push(model);
            }
        }
    }
    Ok(None)
}

/// `quint_target_gap` says why the target of a property that links the Quint record `record`
/// does not stand in the tree: its `backend` is the Quint lane's, its `artifact` is the directory
/// that lane reads its models from, each of its `paths` is a file, and the paths hold a model
/// file directly under the artifact, a file of the case runner's directory and each model that
/// a case the record names reads, by [`record_models`] and, behind it, by [`input_models`].
fn quint_target_gap(
    head: &Head,
    ledger: &Ledger,
    property: &Object,
    record: &Object,
) -> Result<Option<String>, Fault> {
    let named = text(property, "target").and_then(|id| entry(&ledger.doc, "targets", id));
    let Some(target) = named else {
        return gap("its target is no target of the ledger");
    };
    if text(target, "backend") != Some(QUINT) {
        return gap(format!(
            "its target's backend is not {QUINT}, the lane of the record it links"
        ));
    }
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
    for path in &paths {
        if !head.tree.regular(path)? {
            let path = shown(path);
            return gap(format!("its target's path {path} is no file of the tree"));
        }
        let under = path
            .strip_prefix(MODELS)
            .and_then(|rest| rest.strip_prefix('/'));
        model |= under.is_some_and(|name| name.ends_with(".qnt") && !name.contains('/'));
        runner |= path.starts_with(QUINT_RUNNER);
    }
    if !(model && runner) {
        return gap(format!(
            "its target's paths hold no .qnt model directly under {MODELS}/ beside a file under {QUINT_RUNNER}"
        ));
    }
    let (mut models, cited) = match record_models(head, record)? {
        Ok(cited) => (cited.models, cited.cases),
        Err(reason) => return gap(reason),
    };
    if models.is_empty() {
        return gap("its record names no case that the Quint runner lists");
    }
    // The models that the cases' families name are held to the target's paths ahead of the
    // runner's listing of the cases' inputs, which reads each model by its path: a model the
    // target omits is refused here by its path, whether or not a file stands there.
    let lacked = |models: &[String]| {
        let lacked = models.iter().find(|model| !paths.contains(&model.as_str()));
        lacked.map(|model| {
            format!("its target's paths hold no {model}, a model that a case of its record reads")
        })
    };
    if let Some(reason) = lacked(&models) {
        return gap(reason);
    }
    if let Some(reason) = input_models(head, &cited, &mut models)? {
        return gap(reason);
    }
    Ok(lacked(&models))
}

/// `stating` is each file of the Quint runner that gives a value to what the fields listing
/// states of a search of `family` under a step, its `depth` and its member `stepped`: the
/// files in which the family's generator and its site are written, and [`STATED_FOR_ALL`].
/// The join's rows and site stand in `join.rs`, its generator in `projection.rs` and the
/// reader of a row's prefix as the turns in `coverage.rs`; the loss family's roots, wrapper,
/// generator and site stand in `loss.rs`; the detect and the route family's cases and the
/// site of the command they share stand in `detect_route.rs`. It is `None` for every other
/// family: no site states a search of it whole, so a test of it earns no credit under a step
/// until this table names the files that would state one.
///
/// The table holds no file that gives neither member a value. `dispatch.rs` hands each
/// generator's cases to the listing as the generator made them. `forms.rs` makes a family's
/// typecheck case and the texts and the words of a run. The integer of `crate::json` and the
/// decimal reading of `crate::python` compute a sum and a number from operands that the
/// files of the table give, and hold no value of a case.
fn stating(family: &str) -> Option<Vec<String>> {
    let own: &[&str] = match family {
        "detect" | "route" => &["detect_route.rs"],
        JOIN => &["coverage.rs", "join.rs", "projection.rs"],
        "loss" => &["loss.rs"],
        _ => return None,
    };
    let files = own.iter().chain(&STATED_FOR_ALL);
    Some(files.map(|name| format!("{QUINT_RUNNER}{name}")).collect())
}

/// `stated_gap` says why none of `tests`, the tests of a record that the runner lists as
/// exhaustive checks, earns the credit of a check at `commit`, whose side is `at`. A test that
/// names no step earns it by its declaration alone, so a record with one such test has no
/// gap. Every other test counts by what the head's runner states of its step, which a check
/// at an earlier commit did not read: such a test earns the credit where each file of
/// [`stating`] for its family is a file at the commit and in the working tree `tree`, with
/// the same bytes, so that the runner that made the check stated the case as the head's does.
/// One such test is enough. With none, the reason is the first test's: the first of its
/// files that is absent on a side or differs, or that the rule knows no such file of its
/// family. The comparison holds a declaration; it is no finding that a run searched every
/// state.
///
/// # Errors
///
/// `stated_gap` returns the fault of [`Side::file`](super::pointer_sides::Side::file).
fn stated_gap(
    tests: &[&Listed],
    at: &Registered,
    tree: &Registered,
    commit: &str,
) -> Result<Option<String>, Fault> {
    if tests.iter().any(|test| test.step.is_none()) {
        return Ok(None);
    }
    let mut first = None;
    'tests: for test in tests {
        let case = shown(&test.name);
        let Some(files) = stating(&test.family) else {
            let family = shown(&test.family);
            first.get_or_insert(format!(
                "the rule knows no file of the Quint runner that states the step of the case {case}, of the family {family}"
            ));
            continue;
        };
        for file in files {
            let how = match (at.side.file(&file)?, tree.side.file(&file)?) {
                (None, _) => format!("is no file at the commit {commit} its check names"),
                (_, None) => "is no file of the working tree".to_owned(),
                (was, is) if was == is => continue,
                _ => format!(
                    "at the commit {commit} its check names differs from the working tree's"
                ),
            };
            first.get_or_insert(format!(
                "the file {file}, which states what the Quint runner declares of the step of the case {case}, {how}"
            ));
            continue 'tests;
        }
        return Ok(None);
    }
    Ok(first)
}

/// `held_gap` says why the status of a property that links the Quint record `linked` lacks its
/// evidence form. The property's id gives the name of its record file, one name of a directory
/// that a file's name may be. An `unchecked` property carries no `check`, no `bounds` and
/// nothing at that path. A `held-bounded` one carries the `check` `quint:<record>@<commit>`, its
/// target's `bounds` text and a record file of exactly its `status`, `bounds` and `check`; its
/// record `record`, which its link names as `linked`, holds no case the lane withholds from
/// credit and names a test that the Quint runner lists as an exhaustive check that passes, a
/// `tlc` case that expects `ok`, applies no mutation and follows no recipe, and that names no
/// step or a step of which the runner's listing states no scripted turn, the model's whole
/// `step`, the model's own `init`, unreduced inputs and a depth pinned at the bound plus one; the
/// head reaches the commit, whose ledger is read by its kind and holds the property under its
/// id once, each item [`property_items`] compares equals the working tree's there, and the
/// expected outcome of each case the record names is the entry the lane pins for it. Where
/// each exhaustive test of the record names a step, the files that state one of them stand at
/// the commit as in the working tree, by [`stated_gap`]. Any other
/// status is refused. The exhaustive check is a condition on what the runner declares of the
/// case, and no finding that a run of it searched every state.
fn held_gap<'a>(
    head: &mut Head<'a>,
    ledger: &Ledger,
    (id, property): (&str, &'a Object),
    (linked, record): (&str, &Object),
) -> Result<Option<String>, Fault> {
    let (tree, registered) = (head.tree, head.registered);
    let named = !id.contains('/') && id.len() + ".json".len() <= NAME_MOST;
    let file = named.then(|| ledger.beside(&format!("records/properties/{id}.json")));
    let Some(file) = file.filter(|file| plain(file)) else {
        return gap(format!(
            "its id gives no name of a record file, one word of at most {NAME_MOST} bytes with `.json` behind it, which is no path the rule reads"
        ));
    };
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
    let target = text(property, "target").and_then(|id| entry(&ledger.doc, "targets", id));
    if bounds != target.and_then(|target| target.get("bounds")) {
        return gap("its bounds are not its target's bounds text");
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
    if let Some(reason) = withheld(registered, linked, record)? {
        return gap(reason);
    }
    let tests = record_models(head, record)?.map_or_else(|_| Vec::new(), |cited| cited.exhaustive);
    if tests.is_empty() {
        return gap(format!(
            "its record {linked} names no test that the Quint runner lists as an exhaustive check that passes: a tlc case that expects ok, applies no mutation and follows no recipe, and that names no step or a step of which the runner's listing states no scripted turn, the model's whole step, the model's own init, unreduced inputs and a depth pinned at the bound plus one"
        ));
    }
    let Some(at) = head.side(commit)? else {
        return gap(format!(
            "its check names {commit}, which is no commit the head reaches"
        ));
    };
    let then = shaped(&at.side, &ledger.path)?.filter(|(kind, _)| *kind == Kind::Formal);
    let then = then.map_or(Value::Null, |(_, then)| then);
    let Some(judged) = entry(&then, Kind::Formal.member(), id) else {
        return gap(format!(
            "the commit {commit} its check names holds no such property in this ledger"
        ));
    };
    let was = property_items(at, &then, judged)?;
    let is = property_items(registered, &ledger.doc, property)?;
    let same = |path: &str| Ok(at.side.file(path)? == registered.side.file(path)?);
    if let Some(item) = differing(&was, &is, same)? {
        return gap(format!(
            "{item} at the commit {commit} its check names differs from the working tree's"
        ));
    }
    if let Some(reason) = stated_gap(&tests, at, registered, commit)? {
        return gap(reason);
    }
    registered.unpinned(record, head.quint.cases()?)
}

/// `property_gap` says why the property `id` is refused at the head, and answers [`Gap::Left`]
/// for a property with no link and no `check` of the lane form. A property is held to the lane
/// of the record it links in the working tree's catalog: the Quint lane's target rule and
/// evidence form, and no other lane's until its reading is added.
fn property_gap<'a>(
    head: &mut Head<'a>,
    ledger: &Ledger,
    id: &str,
    property: &'a Object,
) -> Result<Option<Gap>, Fault> {
    let refused = |code, reason: String| Ok(Some(Gap::Refused(code, reason)));
    let Some(named) = linked(property) else {
        if reference(property).is_some_and(names_catalog) {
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
    let registered = head.registered;
    let Some(Value::Object(record)) = registered.record(named)? else {
        let reason = format!("its intent.ref names the record {named}, which {CATALOG} lacks");
        return refused(NO_LINK, reason);
    };
    if text(record, "job") != Some(QUINT) {
        let reason =
            format!("the rule reads no link of a property to the record {named} of its job");
        return refused(LINK, reason);
    }
    if let Some(reason) = quint_target_gap(head, ledger, property, record)? {
        return refused(LINK, reason);
    }
    let held = held_gap(head, ledger, (id, property), (named, record))?;
    Ok(held.map(|reason| Gap::Refused(HELD, reason)))
}

/// `worded` returns a notice for each bare catalog record ID among a row's `assumptions` or in
/// a property's `intent.ref`. Each notice states [`REF_FORM`].
fn worded(
    tree: &Registered,
    ledger: &Ledger,
    id: &str,
    entry: &Object,
) -> Result<Vec<String>, Fault> {
    let (held, lead, form) = match ledger.kind {
        Kind::Verification => (
            texts(entry.get("assumptions")).unwrap_or_default(),
            "its assumptions hold",
            "which names no record to the rule: a row assumes a record as",
        ),
        Kind::Formal => (
            reference(entry)
                .and_then(Text::to_str)
                .into_iter()
                .collect(),
            "its intent.ref is",
            "which links no record: a property links its record as",
        ),
    };
    let mut lines = Vec::new();
    for word in held {
        if valued(word) && tree.record(word)?.is_some() {
            lines.push(format!(
                "{TOOL}: {WORD}: {}: {} {id}: {lead} {}, the id of a record of {CATALOG} in one word, {form} `{REF_FORM}<record id>`",
                ledger.path,
                ledger.kind.word(),
                shown(word)
            ));
        }
    }
    Ok(lines)
}

/// `head` adds the refusals and the notice of `ledger` at the head. A verification ledger is
/// refused where the project file beside it gives no `frozen_paths` that a later comparison
/// against this head could read, and where a project file that the judge of a row names, by
/// [`standing::named_projects`], gives none, whatever the row's status: the command `row` reads
/// that list for every run and gives no verdict on a row whose project file gives none, so the
/// rule passes no row that the command cannot judge and no credit stands over a list the rule
/// cannot read. Each such file is one refusal, and the list is held to no earlier commit here.
fn head<'a>(head: &mut Head<'a>, ledger: &'a Ledger, pointed: &mut Pointed) -> Result<(), Fault> {
    let mut left = Vec::new();
    for (id, held) in entries(&ledger.doc, ledger.kind.member()) {
        let gap = match ledger.kind {
            Kind::Verification => row_gap(head, ledger, id, held)?,
            Kind::Formal => property_gap(head, ledger, id, held)?,
        };
        match gap {
            Some(Gap::Left) => left.push(id),
            Some(Gap::Refused(code, reason)) => {
                pointed.refusals.push(ledger.refused(code, id, &reason));
            }
            None => (),
        }
        let noted = worded(head.registered, ledger, id, held)?;
        pointed.notices.extend(noted);
    }
    let project = project_beside(ledger);
    let named = standing::named_projects(ledger);
    let named = named.iter().map(|(project, _)| *project);
    for project in std::iter::once(project.as_str()).chain(named) {
        if ledger.kind == Kind::Verification
            && let Err(reason) = frozen(&head.tree.side, project, "tree")?
        {
            let reason = format!("{project}: {reason}");
            pointed
                .refusals
                .push(refused(PROJECT_FILE, &ledger.path, &reason));
        }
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
/// head, with `catalog` as the working tree's catalog, `inventory` as its declared test
/// inventory and `quint` as the Quint runner's listing,
/// and against `base`, the merge base of a comparison. `base` also tells a deleted ledger from a
/// path that names none and holds the list to the base's.
///
/// # Errors
///
/// `judgment` returns the fault of a Git child that cannot run, cannot answer or cannot print a
/// file its tree lists, of a file the system refuses to read, of the catalog's reader for the
/// working tree's catalog, of the Quint runner's listing, and of a working tree whose
/// expected-outcome file the rule cannot read where a held status or a credited row asks for it.
pub(super) fn judgment(
    top: &Path,
    environ: &Environ,
    catalog: &Value,
    inventory: &Value,
    quint: &Runner,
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
    let mut judged = Head {
        tree,
        registered: &registered,
        inventory,
        quint,
        sides: Vec::new(),
    };
    let mut rises = Vec::new();
    for ledger in &ledgers {
        let path = Text::from(ledger.path.as_str());
        pointed.read.push(Value::String(path));
        head(&mut judged, ledger, &mut pointed)?;
        if let Some(base) = &base {
            let rise = standing::judgment(&registered, base, ledger, &mut pointed.refusals)?;
            rises.push((ledger, rise));
        }
    }
    standing::beside(&rises, &mut pointed.refusals);
    Ok(pointed)
}
