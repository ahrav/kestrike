//! This module checks the alarm catalog's rows, checks the runbook index entry by entry against that
//! catalog, gives the reasons the runbooks and monitors gates stay open, and gives the digest a
//! rehearsal records for one runbook. The index and catalog checks use the bytes the caller's
//! context holds under their pins. Each check applies its rules in a fixed order and returns the
//! first refusal.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::record;
use super::{
    Context, INPUT_LIMIT, LIVE, PINS, README, SEVERITIES, SHARED, Sections, Seen, bound_sources,
    casefold, check_entry, check_sections, cited_anchors, cited_sections, filled, live_rungs, need,
    need_index, optional_file, read_index, readme_text, rested_digest, runbook_file, runbook_slug,
    unlived, unresolved,
};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text};

const CATALOG: &str = "alarm catalog";

const UNLISTED: &str =
    "malformed alarm catalog: it holds no rows list of {id, severity page or ticket, runbook slug}";

const ABSENT_MONITORS: &str = "the alarm catalog is absent, so the alarm cross-check is skipped";

const ABSENT_RUNBOOKS: &str = "the alarm catalog is absent, so no runbook slug is checked";

const NO_ROW: &str = "the alarm catalog holds no row";

const VERIFIED: [&str; 2] = ["VERIFIED", "VERIFIED WITH LIMITATIONS"];

const ACTION: &str = "- **Action:**";
const UNNAMED: &str = "`TBD - BLOCKS EXECUTION`";

fn listed(row: &Value) -> Option<&Text> {
    let Value::Object(row) = row else {
        return None;
    };
    let severe = matches!(
        row.get("severity"),
        Some(Value::String(severity)) if SEVERITIES.iter().any(|known| *severity == *known)
    );
    let shaped =
        row.get("id").is_some_and(filled) && severe && row.get("runbook").is_some_and(runbook_slug);
    match row.get("id") {
        Some(Value::String(id)) if shaped => Some(id),
        _ => None,
    }
}

fn labelled(row: &Value) -> bool {
    match row {
        Value::Object(row) => match row.get("basis") {
            None | Some(Value::Null) => true,
            Some(Value::Object(basis)) => basis.iter().all(|(_, label)| filled(label)),
            Some(_) => false,
        },
        _ => false,
    }
}

/// `check_alarms` returns the alarm catalog's rows under their ids in document order, or `None` where
/// `ctx.files` holds `None` under the pin `alarms_sha256`.
///
/// # Errors
///
/// `check_alarms` propagates the refusals of [`recovery_packages::parse`] for the subject `alarm
/// catalog`. It then returns [`Refusal::refused`] for the first violated rule: the catalog is an
/// object whose `rows` is a list of objects, each with a [`filled`] `id`, a `severity` of
/// [`SEVERITIES`] and a `runbook` that [`runbook_slug`] admits; the ids are unique; each row's `basis`
/// is absent, null or an object of [`filled`] labels. It returns [`Refusal::fault`] where `ctx.files`
/// holds the pin's key zero times or more than once.
pub fn check_alarms(ctx: &Context) -> Result<Option<Object>, Refusal> {
    let Some(data) = record::pinned_bytes(&ctx.files, "alarms_sha256")? else {
        return Ok(None);
    };
    let rows = match recovery_packages::parse(data, &Text::from(CATALOG))? {
        Value::Object(mut catalog) => catalog.remove("rows"),
        _ => None,
    };
    let Some(Value::Array(rows)) = rows else {
        return Err(Refusal::refused(Text::from(UNLISTED)));
    };
    let Some(ids) = rows
        .iter()
        .map(|row| listed(row).cloned())
        .collect::<Option<Vec<Text>>>()
    else {
        return Err(Refusal::refused(Text::from(UNLISTED)));
    };
    let count = ids.len();
    let mut held = Object::new();
    for (id, row) in ids.into_iter().zip(rows) {
        held.insert(id, row);
    }
    need(
        held.len() == count,
        || Text::from("an alarm id repeats"),
        CATALOG,
    )?;
    need(
        held.iter().all(|(_, row)| labelled(row)),
        || Text::from("a row's basis is neither null nor an object of labels"),
        CATALOG,
    )?;
    Ok(Some(held))
}

fn labels(alarm: &Text, row: &Value) -> Result<Vec<Text>, Refusal> {
    let faulted = |what: &str| Refusal::fault(text!("alarm row ", alarm, " ", what));
    let Value::Object(row) = row else {
        return Err(faulted("is no object"));
    };
    let basis = match row.get("basis") {
        None => return Ok(Vec::new()),
        Some(basis) if !python::truthy(basis) => return Ok(Vec::new()),
        Some(Value::Object(basis)) => basis,
        Some(_) => return Err(faulted("holds a basis that is no object")),
    };
    basis
        .iter()
        .map(|(_, label)| match label {
            Value::String(label) => Ok(casefold(&label.strip())),
            _ => Err(faulted("holds a basis label that is no text")),
        })
        .collect()
}

/// `monitors` returns the monitors gate's reasons from the alarm catalog's rows `alarms`, or the one
/// reason of an absent catalog for `None`. The reasons name, in document order, the rows that hold
/// the label `assumed`, then the rows that hold no label, then a catalog with zero rows.
///
/// # Errors
///
/// `monitors` returns a fault for a row that is no object, for a `basis` that Python reads as true
/// and that is no object, and for a basis label that is no text.
pub fn monitors(alarms: Option<&Object>) -> Result<Vec<Text>, Refusal> {
    let Some(alarms) = alarms else {
        return Ok(vec![Text::from(ABSENT_MONITORS)]);
    };
    let (mut assumed, mut unstated) = (Vec::new(), Vec::new());
    for (alarm, row) in alarms.iter() {
        let labels = labels(alarm, row)?;
        if labels.iter().any(|label| *label == "assumed") {
            assumed.push(alarm);
        }
        if labels.is_empty() {
            unstated.push(alarm);
        }
    }
    let mut reasons = Vec::new();
    if !assumed.is_empty() {
        reasons.push(text!(
            "alarm rows ",
            record::listed(assumed),
            " carry basis assumed"
        ));
    }
    if !unstated.is_empty() {
        reasons.push(text!(
            "alarm rows ",
            record::listed(unstated),
            " state no basis"
        ));
    }
    if alarms.is_empty() {
        reasons.push(Text::from(NO_ROW));
    }
    Ok(reasons)
}

fn member<'e>(entry: &'e Value, key: &str) -> Result<&'e Value, Refusal> {
    match entry {
        Value::Object(entry) => entry
            .get(key)
            .ok_or_else(|| Refusal::fault(text!("the runbook index entry holds no ", key))),
        _ => Err(Refusal::fault(Text::from(
            "the runbook index entry is no object",
        ))),
    }
}

fn word<'e>(entry: &'e Value, key: &str) -> Result<&'e Text, Refusal> {
    match member(entry, key)? {
        Value::String(word) => Ok(word),
        _ => Err(Refusal::fault(text!(
            "the runbook index entry's ",
            key,
            " is no text"
        ))),
    }
}

fn words<'e>(entry: &'e Value, key: &str) -> Result<Vec<&'e Text>, Refusal> {
    let list = match member(entry, key)? {
        Value::Array(list) => list,
        _ => {
            return Err(Refusal::fault(text!(
                "the runbook index entry's ",
                key,
                " is no list"
            )));
        }
    };
    list.iter()
        .map(|item| match item {
            Value::String(item) => Ok(item),
            _ => Err(Refusal::fault(text!(
                "the runbook index entry's ",
                key,
                " holds a member that is no text"
            ))),
        })
        .collect()
}

fn row_member<'r>(alarm: &Text, row: &'r Value, key: &str) -> Result<&'r Value, Refusal> {
    match row {
        Value::Object(row) => row
            .get(key)
            .ok_or_else(|| Refusal::fault(text!("alarm row ", alarm, " holds no ", key))),
        _ => Err(Refusal::fault(text!("alarm row ", alarm, " is no object"))),
    }
}

/// `linked` maps each runbook the rows of `alarms` name to the sorted ids of those rows. The rows whose
/// runbook is a number, a boolean or null share the key NUL, which no slug equals, so those rows link
/// no entry and their ids still count among the catalog's alarms.
fn linked(alarms: &Object) -> Result<BTreeMap<Text, Vec<Text>>, Refusal> {
    let mut linked: BTreeMap<Text, Vec<Text>> = BTreeMap::new();
    for (alarm, row) in alarms.iter() {
        let key = match row_member(alarm, row, "runbook")? {
            Value::String(runbook) => runbook.clone(),
            Value::Array(_) | Value::Object(_) => {
                return Err(Refusal::fault(text!(
                    "alarm row ",
                    alarm,
                    " names its runbook by a list or an object"
                )));
            }
            _ => Text::from("\0"),
        };
        linked.entry(key).or_default().push(alarm.clone());
    }
    for ids in linked.values_mut() {
        ids.sort();
    }
    Ok(linked)
}

fn kept<T: Clone>(
    cache: &mut Option<T>,
    fill: impl FnOnce() -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    if let Some(held) = cache {
        return Ok(held.clone());
    }
    let held = fill()?;
    *cache = Some(held.clone());
    Ok(held)
}

/// `check_runbooks` returns each runbook index entry's status by id, the alarm cross-check's state and
/// the runbooks gate's reasons under `runbooks`, for the index `ctx.files` holds under the pin
/// `runbooks_sha256` and the alarm catalog's rows `alarms`, the rows [`check_alarms`] returns for
/// `ctx`, `None` while the catalog is absent. Each entry of [`read_index`], whose parse bounds its
/// nesting, passes through
/// [`check_entry`] in list order with one [`Seen`] and `sources`. `ctx.root` and the root of `sources`
/// are one absolute, resolved path, which the caller keeps. `sources` can start Git, Cargo and the lister
/// on the conditions [`check_entry`] and [`check_sections`] state.
/// [`readme_text`] reads the README at `ctx.root` and [`check_sections`] checks the index's sections
/// list, each at most once: on first request or after entry processing for an index that holds an
/// entry or a section. An entry with a stale reason reads `STALE`. The reasons are each stale reason,
/// each `DRAFT` entry, each entry with no stale reason verified with limitations, each entry with no
/// stale reason, other than `DRAFT`, that holds no rung of [`LIVE`] where [`live_rungs`] asks for one,
/// an empty entry list, then the catalog's absence, its null pin, its zero rows and each ticket row
/// whose runbook has no entry. `check_runbooks` formats the row's `severity` with `python::str_of`.
/// The JSON reader enforces [`crate::json::MAX_DEPTH`] when parsing input.
///
/// # Errors
///
/// `check_runbooks` propagates the refusals and faults of [`read_index`], [`check_entry`],
/// [`readme_text`], [`check_sections`] and [`live_rungs`]. After those checks succeed,
/// `check_runbooks` returns [`Refusal::refused`] under the runbook index for a repeated runbook id,
/// for two entries of one file that differ in a member of [`SHARED`], and for the page rows whose
/// runbook has no entry, their sentences joined by `; `. It returns [`Refusal::fault`] where
/// `ctx.files` holds the pin's key zero times or more than once, where `record` holds no `pins`
/// object with the member `alarms_sha256` while `alarms` is `Some`, and where an alarm row is no
/// object, holds no `runbook`, names its runbook by a list or an object, or holds no `severity`.
///
/// # Panics
///
/// With debug assertions on, `check_runbooks` panics where the root of `sources` differs from
/// `ctx.root` as a path.
pub fn check_runbooks(
    record: &Object,
    ctx: &Context,
    alarms: Option<&Object>,
    sources: &mut Sources,
) -> Result<(Object, Text, Object), Refusal> {
    runbooks_with(
        record,
        ctx,
        alarms,
        sources,
        || readme_text(&ctx.root, INPUT_LIMIT),
        check_sections,
    )
}

fn runbooks_with(
    record: &Object,
    ctx: &Context,
    alarms: Option<&Object>,
    sources: &mut Sources,
    mut read_readme: impl FnMut() -> Result<Option<String>, Refusal>,
    mut check: impl FnMut(&Value, Option<&str>, &mut Seen, &mut Sources) -> Result<Sections, Refusal>,
) -> Result<(Object, Text, Object), Refusal> {
    debug_assert_eq!(
        sources.root(),
        ctx.root.as_path(),
        "sources is built over ctx.root"
    );
    let (entries, sections) = read_index(record::pinned_bytes(&ctx.files, "runbooks_sha256")?)?;
    let linked = alarms.map(linked).transpose()?;
    let listing = !entries.is_empty() || !sections.is_empty();
    let sections = Value::Array(sections);
    let (mut readme, mut held): (Option<Option<String>>, Option<Sections>) = (None, None);
    let mut seen = Seen::default();
    let mut checked: Vec<(&Value, Option<Text>)> = Vec::with_capacity(entries.len());
    let mut by_file = BTreeMap::new();
    for entry in &entries {
        let (why, content) = check_entry(
            entry,
            linked.as_ref(),
            &ctx.root,
            || kept(&mut readme, &mut read_readme),
            |text: Option<&str>, seen: &mut Seen, sources: &mut Sources| {
                kept(&mut held, || check(&sections, text, seen, sources))
            },
            &mut seen,
            sources,
        )?;
        by_file.insert(word(entry, "file")?.clone(), content);
        checked.push((entry, why));
    }
    if listing && held.is_none() {
        let text = match readme {
            Some(text) => text,
            None => read_readme()?,
        };
        check(&sections, text.as_deref(), &mut seen, sources)?;
    }
    let needs = live_rungs(&entries, &by_file, alarms)?;
    let mut statuses = Object::new();
    for (entry, why) in &checked {
        let status = match why {
            Some(_) => Value::String(Text::from("STALE")),
            None => member(entry, "status")?.clone(),
        };
        statuses.insert(word(entry, "id")?.clone(), status);
    }
    need_index(statuses.len() == entries.len(), || {
        Text::from("a runbook id repeats")
    })?;
    shared(&entries)?;
    let open_reasons = reasons(&checked, &needs, &by_file)?;
    let (cross_check, open_reasons) =
        crossed(record, alarms, &statuses, entries.len(), open_reasons)?;
    let mut open = Object::new();
    open.insert(
        "runbooks",
        Value::Array(open_reasons.into_iter().map(Value::String).collect()),
    );
    Ok((statuses, cross_check, open))
}

pub fn unstaged(
    ctx: &Context,
    statuses: &Object,
    gamedays: &Object,
) -> Result<Vec<Value>, Refusal> {
    let packages = ctx.packages.as_ref().map(Object::iter);
    let mut staged = BTreeSet::new();
    for (name, package) in packages.into_iter().flatten() {
        let judged = gamedays.get_text(name);
        let held = |key| judged.map(|judged| member(judged, key)).transpose();
        let injects = held("mode")?
            .is_some_and(|mode| !python::equal(mode, &Value::String(Text::from("tabletop"))));
        let free = held("blocked")?.is_some_and(|blocked| !python::truthy(blocked));
        if injects && free {
            staged.extend(words(package, "runbooks")?);
        }
    }
    let (entries, _) = read_index(record::pinned_bytes(&ctx.files, "runbooks_sha256")?)?;
    let mut unstaged = Vec::new();
    for entry in &entries {
        let id = word(entry, "id")?;
        let verified = (VERIFIED.iter())
            .any(|word| statuses.get_text(id) == Some(&Value::String(Text::from(*word))));
        let climbed = words(entry, "rungs")?
            .iter()
            .any(|rung| **rung == "game-day");
        if verified && climbed && !staged.contains(id) {
            unstaged.push(Value::String(text!(
                "runbook ",
                id,
                " lists the game-day rung, and no package of the game-day catalog that injects a fault and is not ",
                "blocked lists the runbook"
            )));
        }
    }
    Ok(unstaged)
}

fn shared(entries: &[Value]) -> Result<(), Refusal> {
    let mut first: BTreeMap<&Text, &Value> = BTreeMap::new();
    for entry in entries {
        let file = word(entry, "file")?;
        let held = *first.entry(file).or_insert(entry);
        let mut agree = true;
        for key in SHARED {
            agree &= python::same(member(held, key)?, member(entry, key)?);
        }
        let (first_id, id) = (word(held, "id")?, word(entry, "id")?);
        need_index(agree, || {
            text!(
                "runbook entries ",
                first_id,
                " and ",
                id,
                " of ",
                file,
                " differ in ",
                record::listed(SHARED),
                ": one file has one list of actions, one verification and one rehearsal"
            )
        })?;
    }
    Ok(())
}

fn reasons(
    checked: &[(&Value, Option<Text>)],
    needs: &BTreeMap<Text, Text>,
    by_file: &BTreeMap<Text, String>,
) -> Result<Vec<Text>, Refusal> {
    let mut reasons: Vec<Text> = checked.iter().filter_map(|(_, why)| why.clone()).collect();
    for (entry, _) in checked {
        if *word(entry, "status")? == "DRAFT" {
            reasons.push(text!("runbook ", word(entry, "id")?, " is DRAFT"));
        }
    }
    for (entry, why) in checked {
        if *word(entry, "status")? == "VERIFIED WITH LIMITATIONS" && why.is_none() {
            reasons.push(text!(
                "runbook ",
                word(entry, "id")?,
                " reads VERIFIED WITH LIMITATIONS, so it holds the gate until a later rehearsal lets it read VERIFIED: ",
                Text::join("; ", words(entry, "limitations")?)
            ));
        }
    }
    for (entry, why) in checked {
        let (id, status) = (word(entry, "id")?, word(entry, "status")?);
        if *status == "DRAFT" || why.is_some() {
            continue;
        }
        let Some(asked) = needs.get(id) else {
            continue;
        };
        let rungs = words(entry, "rungs")?;
        if LIVE
            .iter()
            .any(|live| rungs.iter().any(|rung| **rung == *live))
        {
            continue;
        }
        reasons.push(text!(
            unlived(id, status),
            ", which ",
            asked,
            " before the first writable wave"
        ));
    }
    for (entry, why) in checked {
        let rungs = words(entry, "rungs")?;
        let live = |rung: &&Text| LIVE.iter().any(|live| **rung == *live);
        if *word(entry, "status")? != "VERIFIED" || why.is_some() || !rungs.iter().any(live) {
            continue;
        }
        let unnamed = |line: &str| line.starts_with(ACTION) && line.contains(UNNAMED);
        if by_file[word(entry, "file")?].lines().any(unnamed) {
            reasons.push(text!(
                "runbook ",
                word(entry, "id")?,
                " reads VERIFIED at a live rung over a step whose Action holds TBD - BLOCKS EXECUTION in its first line"
            ));
        }
    }
    if checked.is_empty() {
        reasons.push(Text::from("the runbook index holds no entry"));
    }
    Ok(reasons)
}

fn crossed(
    record: &Object,
    alarms: Option<&Object>,
    statuses: &Object,
    entries: usize,
    mut reasons: Vec<Text>,
) -> Result<(Text, Vec<Text>), Refusal> {
    let Some(alarms) = alarms else {
        reasons.push(Text::from(ABSENT_RUNBOOKS));
        return Ok((Text::from("skipped: the alarm catalog is absent"), reasons));
    };
    let pin = match record.get("pins") {
        Some(Value::Object(pins)) => pins.get("alarms_sha256"),
        _ => None,
    };
    let Some(pin) = pin else {
        return Err(Refusal::fault(Text::from(
            "the readiness record holds no pins object with the member alarms_sha256",
        )));
    };
    if *pin == Value::Null {
        reasons.push(Text::from(
            "pin alarms_sha256 is null, so the rows these entries answer are unpinned",
        ));
    }
    if alarms.is_empty() {
        reasons.push(Text::from(NO_ROW));
    }
    let ids: BTreeSet<&Text> = statuses.iter().map(|(id, _)| id).collect();
    let mut missing = Vec::new();
    for (alarm, row) in alarms.iter() {
        let runbook = row_member(alarm, row, "runbook")?;
        let entered = match runbook {
            Value::String(runbook) => ids.contains(runbook),
            _ => false,
        };
        if !entered {
            let severity = row_member(alarm, row, "severity")?;
            missing.push((
                severity,
                text!(
                    python::str_of(severity),
                    " alarm ",
                    alarm,
                    " names runbook ",
                    python::str_of(runbook),
                    ", which has no index entry"
                ),
            ));
        }
    }
    let paged: Vec<&Text> = missing
        .iter()
        .filter(|(severity, _)| matches!(severity, Value::String(severity) if *severity == "page"))
        .map(|(_, why)| why)
        .collect();
    need_index(paged.is_empty(), || Text::join("; ", paged.iter().copied()))?;
    reasons.extend(missing.into_iter().map(|(_, why)| why));
    Ok((
        text!(
            "checked: ",
            alarms.len(),
            " alarm rows against ",
            entries,
            " index entries"
        ),
        reasons,
    ))
}

/// `entry_digest` returns the digest a rehearsal records for the runbook at the repository path `path`
/// under `root`: [`rested_digest`] over the runbook's bytes alone where it cites no README anchor, and
/// otherwise over its bytes, the README sections it links and the sources [`bound_sources`] binds to
/// them. The sources come from [`check_sections`] over the sections list of the index at the path of
/// the pin `runbooks_sha256`, which [`optional_file`] reads under [`INPUT_LIMIT`], with a new
/// [`Seen`]. After reading the runbook, `entry_digest` reads the README only if the runbook cites
/// anchors. It reads the index only after all cited anchors resolve. `root` and the root of `sources`
/// are one absolute, resolved path, which the caller keeps. `sources` can start Git, Cargo and the lister
/// on the conditions [`check_sections`] states.
///
/// # Errors
///
/// `entry_digest` propagates the refusals and faults of [`runbook_file`], [`cited_anchors`],
/// [`readme_text`], [`optional_file`], [`read_index`], [`check_sections`] and [`rested_digest`]. It
/// returns [`Refusal::refused`] naming the missing anchors where a cited README anchor is missing.
///
/// # Panics
///
/// With debug assertions on, `entry_digest` panics where the root of `sources` differs from `root`
/// as a path.
pub fn entry_digest(path: &Text, root: &Path, sources: &mut Sources) -> Result<String, Refusal> {
    debug_assert_eq!(sources.root(), root, "sources is built over root");
    let (data, content) = runbook_file(path, path, root, INPUT_LIMIT)?;
    let cited = cited_anchors(&content)?;
    if cited.is_empty() {
        return rested_digest(&data, &[], &[]);
    }
    let readme = readme_text(root, INPUT_LIMIT)?;
    let (parts, missing) = cited_sections(&cited, readme.as_deref());
    if !missing.is_empty() {
        return Err(Refusal::refused(text!(
            "runbook ",
            path,
            " links ",
            README,
            " sections ",
            record::listed(&missing),
            ", which ",
            unresolved(readme.as_deref(), "the README does not hold")
        )));
    }
    let &(_, index_path, _) = PINS
        .iter()
        .find(|(key, _, _)| *key == "runbooks_sha256")
        .expect("PINS holds the pin runbooks_sha256");
    let index = optional_file(root, index_path, INPUT_LIMIT)?;
    let (_, sections) = read_index(index.as_deref())?;
    let found = check_sections(
        &Value::Array(sections),
        readme.as_deref(),
        &mut Seen::default(),
        sources,
    )?;
    rested_digest(
        &data,
        &parts,
        &bound_sources(&cited, readme.as_deref(), &found),
    )
}

#[cfg(test)]
#[path = "runbooks_tests.rs"]
pub(crate) mod tests;
