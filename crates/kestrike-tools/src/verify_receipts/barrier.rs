//! The barrier lane's receipt is derived from the lane's evidence: the site verdicts come from
//! the scan judged again over the lane's `extents.json` and the committed declaration, and the
//! revision and the run come from the build identity the scan's report embeds. A refusal names
//! each way the saved report, the build identity or the declared callers' run fails to support
//! that receipt. The receipt binds the digests of the exact `report.json`, `extents.json`,
//! `identity.json` and declaration bytes used to judge it.

use std::ffi::OsString;
use std::io;
use std::path::Path;

use super::credit::Refused;
use super::domains::BARRIERS;
use super::evidence::{named, opened, read_open};
use super::fault::Fault;
use super::lane_end::end_gap;
use super::receipt::recorded_commit;
use super::shared::{Crash, NUMBER_BYTES, READ_LIMIT, json_of, same_json, unopened, unreadable};
use super::starts::{Limit, Starts};
use super::values::{listed, member, members, said};
use crate::json::{self, Integer, Object, Text, Value};
use crate::scan_barriers::{self, Class, End, Malformed, Site};
use crate::text::text;
use crate::{ownership, python};

const HASHED: [&str; 3] = ["pins.txt", "callers.txt", "exit.txt"];

/// The members of the scan's report that the judgment derives from the extents record.
const SCAN_FIELDS: [&str; 4] = ["credited", "sha256", "sites", "machine"];

/// The bounds of the start that reads the declared callers' run: 60 seconds and 1 MiB.
const CALLERS: Limit = Limit::new(std::num::NonZeroU32::new(60).unwrap(), 1 << 20);

/// The reader of the lane's run of the declared callers: it takes the callers' names and
/// returns the gaps of the run, as [`callers_gaps`] does for one evidence directory.
pub type Callers<'a> = dyn Fn(&[Text]) -> Result<Vec<Text>, Crash> + 'a;

/// `callers_gaps` starts `scan-tag-compare callers-gaps` over `evidence` for the caller `names`
/// and returns the gaps it prints: why the lane's run of the declared callers does not show each
/// caller passing once.
///
/// # Errors
///
/// `callers_gaps` returns the crashes of [`Starts::json`], and a crash where the tool prints
/// anything other than one JSON array of texts. A parse of the tool's output that finds no
/// room is the crash of [`Starts::json`] that names the reservation: such a read says nothing
/// of the gaps, so it is no list of another form.
pub fn callers_gaps(starts: &Starts, evidence: &Path, names: &[Text]) -> Result<Vec<Text>, Crash> {
    let mut option = OsString::from("--evidence=");
    option.push(evidence);
    let mut words = vec![OsString::from("callers-gaps"), option, OsString::from("--")];
    for name in names {
        words.push(
            name.to_os()
                .ok_or_else(|| Crash::new(text!("the caller ", name.repr(), " is no argument")))?,
        );
    }
    let unread = || {
        Crash::new(Text::from(
            "scan-tag-compare callers-gaps printed no list of gaps",
        ))
    };
    let Ok(Value::Array(gaps)) = starts.json("scan-tag-compare", &words, CALLERS, &[])? else {
        return Err(unread());
    };
    gaps.into_iter()
        .map(|gap| match gap {
            Value::String(gap) => Ok(gap),
            _ => Err(unread()),
        })
        .collect()
}

/// `Record` ties the digest and parse result to the same bytes.
struct Record {
    /// The SHA-256 of the bytes read from a regular file. A JSON parse failure preserves it.
    digest: Option<Text>,
    value: Result<Value, Crash>,
}

fn record(evidence: &Path, name: &str) -> Result<Record, Fault> {
    let path = named(evidence, name);
    let unread = |crash| Record {
        digest: None,
        value: Err(crash),
    };
    let stands = |code| unopened(&path, &io::Error::from_raw_os_error(code));
    let Some(file) = opened(evidence, name)? else {
        return Ok(unread(stands(libc::ENOENT)));
    };
    let status = file
        .metadata()
        .map_err(|error| Fault::system(&path, &error))?;
    if status.is_dir() {
        return Ok(unread(stands(libc::EISDIR)));
    }
    if !status.is_file() {
        return Ok(unread(unreadable(&path, "it is no regular file")));
    }
    let bytes = read_open(file, &path, READ_LIMIT)?;
    Ok(Record {
        digest: Some(python::hexdigest(&bytes).into()),
        value: json_of(&path, &bytes, NUMBER_BYTES, json::try_parse),
    })
}

/// `barrier_scan` judges the lane's `extents.json` against the committed declaration and
/// returns the scan's members of [`SCAN_FIELDS`], or the reason no judgment ran: an extents
/// record that cannot be read, or one the judge finds malformed.
///
/// # Errors
///
/// `barrier_scan` returns the crash of an extents record whose read found no room
/// ([`Crash::found_no_room`]): such a read says nothing of the record, so it is no record that
/// cannot be read. It returns a `RecursionError` fault for a record the judge cannot walk and
/// a fault for a record that lacks `sha256` or `machine`.
fn barrier_scan(
    sites: &[Site],
    extents: &Result<Value, Crash>,
) -> Result<Result<Object, Text>, Fault> {
    let extents = match extents {
        Ok(extents) => extents,
        Err(crash) if crash.found_no_room() => return Err(crash.clone().into()),
        Err(crash) => {
            return Ok(Err(text!(
                "the lane holds no extents.json to judge its scan from: ",
                crash.sentence()
            )));
        }
    };
    let judgment = match scan_barriers::judge(extents, sites) {
        Ok(judgment) => judgment,
        Err(Malformed::Raised(Class::RecursionError, statement)) => {
            return Err(Fault::new("RecursionError", statement));
        }
        Err(malformed) => {
            return Ok(Err(text!(
                "extents.json is malformed: ",
                malformed.class().name(),
                "(",
                Text::from(malformed.to_string()).repr(),
                ")"
            )));
        }
    };
    let mut scan = Object::new();
    scan.insert("credited", Value::Bool(judgment.credited()));
    scan.insert("sha256", member(extents, "sha256")?.clone());
    scan.insert("sites", Value::Array(judgment.entries().to_vec()));
    scan.insert("machine", member(extents, "machine")?.clone());
    Ok(Ok(scan))
}

fn scan_fault(end: End) -> Fault {
    match end {
        End::Refused(refusal) => Fault::new("Crash", refusal.sentence().clone()),
        End::Fault(fault) => Fault::new(fault.class().name(), fault.statement().clone()),
    }
}

/// `refused` is a refusal that names no record.
pub(super) fn refused(code: &'static str, reason: Value) -> Refused {
    Refused {
        code,
        record: Value::Null,
        reason,
    }
}

fn held<'a>(members: &'a Object, name: &str) -> &'a Value {
    members.get(name).unwrap_or(&Value::Null)
}

/// `barrier_receipt` returns the barrier lane's receipt and the refusals of its scan.
///
/// The receipt's executed names are the sites the judged scan passes, its `ci` and `revision`
/// are the build identity's, and its completion is `completed` where the judged scan, or the
/// saved report where no judgment ran, holds a site, and `tool failure` otherwise. `callers`
/// returns the gaps of the lane's run of the declared callers, for the names the declaration
/// lists.
///
/// The refusals, in order: `raw-failed` for a gap of the callers' run; then the first of
/// `raw-failed` for a saved report that is not credited, `unbound-input` where no judgment ran,
/// and `raw-scan-mismatch` naming the [`SCAN_FIELDS`] in which the saved report differs from
/// the judged scan; then `identity` for each of a report whose `ci` differs from its build
/// identity's, an `identity.json` that cannot be read or differs from the report's identity, a
/// build identity whose `sha256` is null or differs from the extents record's, and a build
/// identity that names another executable than the report.
///
/// # Errors
///
/// `barrier_receipt` returns a fault for a `report.json` that cannot be read or holds no
/// object, for a declaration the scan refuses, for the callers' crash and for a member of a
/// kind its rule cannot read. An `extents.json` or an `identity.json` whose read found no room
/// ([`Crash::found_no_room`]) is that read's crash and earns no refusal.
pub fn barrier_receipt(
    top: &Path,
    evidence: &Path,
    callers: &Callers<'_>,
) -> Result<(Value, Vec<Refused>), Fault> {
    let report_path = named(evidence, "report.json");
    let saved = record(evidence, "report.json")?;
    let Value::Object(report) = saved.value? else {
        return Err(Fault::new(
            "Crash",
            text!(report_path, " holds no JSON object"),
        ));
    };
    let empty = Value::Object(Object::new());
    let truthy_or_empty = |value: &'_ Value| -> Value {
        if python::truthy(value) {
            value.clone()
        } else {
            empty.clone()
        }
    };
    let identity = truthy_or_empty(held(&report, "identity"));
    let identity = members(&identity)?;
    let declared = top.join(BARRIERS);
    let declaration = scan_barriers::read_declaration(&declared).map_err(scan_fault)?;
    let sites = scan_barriers::declared_in(&declared, &declaration).map_err(scan_fault)?;
    let extents = record(evidence, "extents.json")?;
    let scan = barrier_scan(&sites, &extents.value)?;
    let judged = scan.as_ref().ok();
    let no_scan = Object::new();
    let judged_or_empty = judged.unwrap_or(&no_scan);
    let mut passed = Vec::new();
    if let Some(Value::Array(sites)) = judged_or_empty.get("sites") {
        for site in sites {
            let site = members(site)?;
            if python::equal(held(site, "verdict"), &Value::String("pass".into())) {
                let Value::String(name) = held(site, "site") else {
                    return Err(Fault::new("TypeError", "a judged site's name is no text"));
                };
                passed.push(name.clone());
            }
        }
    }
    passed.sort();
    let digest = python::hexdigest(&declaration);
    let declaration = json_of(&declared, &declaration, NUMBER_BYTES, json::try_parse)?;
    let Value::Array(names) = member(&declaration, "callers")? else {
        return Err(Fault::new("TypeError", "the declared callers are no list"));
    };
    let names = names
        .iter()
        .map(|name| match name {
            Value::String(name) => Ok(name.clone()),
            _ => Err(Fault::new("TypeError", "a declared caller is no text")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut refusals: Vec<Refused> = Vec::new();
    let gaps = callers(&names)?;
    if !gaps.is_empty() {
        let reason = text!("the declared callers' run: ", Text::join("; ", &gaps));
        refusals.push(refused("raw-failed", Value::String(reason)));
    }
    if !python::truthy(held(&report, "credited")) {
        let reason = held(&report, "reason");
        let reason = if python::truthy(reason) {
            reason.clone()
        } else {
            Value::String("a declared site lacks a sufficient barrier".into())
        };
        refusals.push(refused("raw-failed", reason));
    } else if let Err(unbound) = &scan {
        refusals.push(refused("unbound-input", Value::String(unbound.clone())));
    } else {
        let differs: Vec<Text> = SCAN_FIELDS
            .into_iter()
            .filter(|name| !same_json(held(judged_or_empty, name), held(&report, name)))
            .map(Text::from)
            .collect();
        if !differs.is_empty() {
            let reason = text!(
                "report.json differs from the scan judged again from extents.json in ",
                listed(&differs)
            );
            refusals.push(refused("raw-scan-mismatch", Value::String(reason)));
        }
    }
    let mut refuse = |reason: Text| refusals.push(refused("identity", Value::String(reason)));
    let scan_ci = truthy_or_empty(held(&report, "ci"));
    let built_ci = truthy_or_empty(held(identity, "ci"));
    if !python::equal(&scan_ci, &built_ci) {
        refuse(text!(
            "the scan records CI ",
            said(held(&report, "ci")),
            ", its build identity ",
            said(held(identity, "ci"))
        ));
    }
    let built = record(evidence, "identity.json")?;
    match &built.value {
        Err(crash) if crash.found_no_room() => return Err(crash.clone().into()),
        Err(crash) => refuse(text!(
            "the lane left no build identity to read: ",
            crash.sentence()
        )),
        Ok(recorded) => {
            if !python::equal(recorded, held(&report, "identity")) {
                refuse(Text::from(
                    "the report's build identity differs from identity.json",
                ));
            }
        }
    }
    let hashed = held(identity, "sha256");
    let extent = held(judged_or_empty, "sha256");
    if matches!(hashed, Value::Null) || !python::equal(hashed, extent) {
        refuse(text!(
            "the build identity hashed ",
            python::repr_3_9(hashed),
            ", the extents record ",
            python::repr_3_9(extent)
        ));
    }
    let (named_by, scanned) = (held(identity, "executable"), held(&report, "executable"));
    if !python::equal(named_by, scanned) {
        refuse(text!(
            "the build identity names ",
            python::repr_3_9(named_by),
            ", the scan ",
            python::repr_3_9(scanned)
        ));
    }
    let mut inputs = Object::new();
    let read = [
        ("report.json", saved.digest),
        ("identity.json", built.digest),
        ("extents.json", extents.digest),
    ];
    for (name, digest) in read {
        if let Some(digest) = digest {
            inputs.insert(name, Value::String(digest));
        }
    }
    for name in HASHED {
        let path = named(evidence, name);
        if ownership::is_file(&path)?
            && let Some(file) = opened(evidence, name)?
        {
            let bytes = read_open(file, &path, READ_LIMIT)?;
            inputs.insert(name, Value::String(python::hexdigest(&bytes).into()));
        }
    }
    inputs.insert(BARRIERS, Value::String(digest.into()));
    let sited = python::truthy(held(judged.unwrap_or(&report), "sites"));
    let mut receipt = Object::new();
    receipt.insert("job", Value::String("barriers".into()));
    receipt.insert("module", Value::Null);
    let completion = if sited { "completed" } else { "tool failure" };
    receipt.insert("completion", Value::String(completion.into()));
    receipt.insert("executions", Value::Integer(Integer::from(passed.len())));
    receipt.insert(
        "executed",
        Value::Array(passed.into_iter().map(Value::String).collect()),
    );
    receipt.insert("ci", built_ci);
    receipt.insert("revision", held(identity, "revision").clone());
    receipt.insert("inputs", Value::Object(inputs));
    Ok((Value::Object(receipt), refusals))
}

/// `barrier_judgment` returns the receipt [`barrier_receipt`] derives and the refusals credit
/// gives it.
///
/// # Errors
///
/// `barrier_judgment` returns the faults of [`barrier_receipt`].
pub fn barrier_judgment(
    top: &Path,
    evidence: &Path,
    revision: &Text,
    saved: Option<&Value>,
    callers: &Callers<'_>,
) -> Result<(Value, Vec<Refused>), Fault> {
    let (derived, mut refusals) = barrier_receipt(top, evidence, callers)?;
    if refusals.is_empty()
        && let Some(why) = end_gap("barriers", false, evidence)?
    {
        refusals.push(refused("tool-failure", Value::String(why.into())));
    }
    if saved.is_some_and(|saved| !same_json(saved, &derived)) {
        let reason = "the receipt differs from the receipt derived from the evidence";
        refusals.push(refused("unbound-input", Value::String(reason.into())));
    }
    let scanned = held(members(&derived)?, "revision");
    if !python::equal(scanned, &Value::String(revision.clone())) {
        let reason = text!(
            "the scan's revision ",
            python::repr_3_9(scanned),
            ", expected ",
            revision
        );
        refusals.push(refused("unbound-revision", Value::String(reason)));
    }
    if let Err(why) = recorded_commit(evidence, revision.as_bytes())? {
        let reason = text!("the lane run is held to no commit it ran on: ", why);
        refusals.push(refused("unbound-revision", Value::String(reason)));
    }
    Ok((derived, refusals))
}

#[cfg(test)]
#[path = "barrier_tests.rs"]
pub(crate) mod tests;
