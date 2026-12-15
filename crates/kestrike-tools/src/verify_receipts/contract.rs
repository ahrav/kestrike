//! [`contract_judgment`] admits a catalog record whose `invariant` differs from the one a base
//! commit holds under the same id when a `contract-change` row new to the register names the
//! record. [`base_contract`] reads the base from the checkout's own repository: each Git child runs
//! under `-C <top>` with `GIT_DIR`, `GIT_COMMON_DIR` and `GIT_OBJECT_DIRECTORY` removed from its
//! environment. Both hold each record to the catalog's shape rule through [`malformed`] before
//! they read a member of it, so an `id` and an `invariant` that are compared are texts of a record
//! the rule admits.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Stdio};

use super::fault::Fault;
use super::records::{malformed, records_of};
use super::register::{Files, register_rows, strict_json};
use super::report::Refusal;
use super::shared::{Crash, READ_LIMIT};
use crate::environ::{Environ, remove};
use crate::json::{Object, Text, Value};
use crate::text::{strip_str, text};
use crate::{git, python};

const CODE: &str = "contract-change";
const GIT_PLACES: [&str; 3] = ["GIT_DIR", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY"];
const CATALOG: &str = "verification/obligations.json";
const REGISTER: &str = "verification/intake";

/// The caller writes `UNCOMPARED` to standard error when [`contract_command`] returns it as the
/// notice.
pub const UNCOMPARED: &str = "verify-receipts: no --base names a commit, so no invariant is compared with an earlier text and a contract change without its row is admitted";

fn beside(byte: Option<&u8>) -> bool {
    byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

/// `names_record` returns `true` when the `property_action` of `row` is an object whose `reference`
/// equals `name` by [`python::equal`]. Otherwise it returns whether the `changed` text of `row`
/// holds `name` at a code point boundary with no ASCII letter, ASCII digit or `-` in the byte
/// before the match or in the byte after it.
#[must_use]
pub fn names_record(row: &Object, name: &Text) -> bool {
    let named = Value::String(name.clone());
    if let Some(Value::Object(action)) = row.get("property_action")
        && action
            .get("reference")
            .is_some_and(|reference| python::equal(reference, &named))
    {
        return true;
    }
    let Some(Value::String(changed)) = row.get("changed") else {
        return false;
    };
    let (changed, name) = (changed.as_bytes(), name.as_bytes());
    let starts = |at: usize| changed.get(at).is_none_or(|byte| byte & 0xc0 != 0x80);
    (0..=changed.len().saturating_sub(name.len())).any(|at| {
        changed[at..].starts_with(name)
            && starts(at)
            && !beside(at.checked_sub(1).and_then(|ahead| changed.get(ahead)))
            && !beside(changed.get(at + name.len()))
    })
}

/// `Change` holds the id of a catalog record whose `invariant` differs from the base's and the
/// names of the rows that name it, in [`Text`] order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub record: Text,
    pub rows: Vec<Text>,
}

/// `contract_judgment` returns the refusal of [`malformed`] for each `catalog` record that the
/// catalog's shape rule fails under the lanes of `fuzz`, and compares no member of such a record.
/// It compares the `invariant` of each other record to the value `invariants` holds under the
/// record's `id`, by [`python::equal`], and skips records whose `id` is absent from `invariants`.
/// For each differing invariant, it returns a [`Change`] listing the names of rows whose `kind` is
/// `contract-change`, whose names are absent from `held`, and for which [`names_record`] holds. If
/// no row qualifies, `contract_judgment` also returns a [`Refusal`] with code `contract-change`
/// and the record's id.
///
/// # Errors
///
/// `contract_judgment` propagates a [`Fault`] from [`records_of`] for `catalog`.
pub fn contract_judgment(
    catalog: &Value,
    rows: &Files,
    invariants: &HashMap<Text, Value>,
    held: &HashSet<Text>,
    fuzz: &[Text],
) -> Result<(Vec<Refusal>, Vec<Change>), Fault> {
    let added: Vec<(&Text, &Object)> = rows
        .iter()
        .filter(|(name, row)| {
            matches!(row.get("kind"), Some(Value::String(kind)) if *kind == CODE)
                && !held.contains(*name)
        })
        .collect();
    let (mut refusals, mut changes) = (Vec::new(), Vec::new());
    for (index, record) in records_of(catalog)?.iter().enumerate() {
        if let Some(refused) = malformed(index, record, fuzz) {
            refusals.push(refused);
            continue;
        }
        // The shape rule admits an object alone, whose `id` and `invariant` are texts.
        let Value::Object(record) = record else {
            continue;
        };
        let (Some(Value::String(name)), Some(invariant)) =
            (record.get("id"), record.get("invariant"))
        else {
            continue;
        };
        let Some(base) = invariants.get(name) else {
            continue;
        };
        if python::equal(invariant, base) {
            continue;
        }
        let mut naming: Vec<Text> = added
            .iter()
            .filter(|(_, row)| names_record(row, name))
            .map(|(row, _)| (*row).clone())
            .collect();
        naming.sort_unstable();
        if naming.is_empty() {
            refusals.push(Refusal {
                code: CODE,
                record: Value::String(name.clone()),
                reason: text!(
                    "the invariant of ",
                    name,
                    " differs from the base's, and no contract-change row that the base lacks names the record: add one under verification/intake/ whose property_action holds the record's id as its reference or whose changed text holds it"
                ),
            });
        }
        changes.push(Change {
            record: name.clone(),
            rows: naming,
        });
    }
    Ok((refusals, changes))
}

/// `Base` holds what [`base_contract`] read: the whole id of the commit compared, the `invariant`
/// of each record of that commit's catalog under its id, and the stems of the `*.json` names
/// directly under that commit's register.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    pub commit: Text,
    pub invariants: HashMap<Text, Value>,
    pub rows: HashSet<Text>,
}

/// `git_read` starts `git -C <top> <args>` through [`git::spawned`] in `environ` without the
/// `GIT_PLACES` variables, with piped standard output and standard error and the caller's standard
/// input, waits for it once and returns its standard output when it exits 0, and `None` for any
/// other end.
///
/// # Errors
///
/// `git_read` returns the crash `git <first argument> cannot run: <error>` when the start or the
/// wait for the output fails.
fn git_read(top: &Path, environ: &Environ, args: &[&OsStr]) -> Result<Option<Vec<u8>>, Crash> {
    let mut given = environ.clone();
    for name in GIT_PLACES {
        remove(&mut given, name);
    }
    let started = git::spawned(&given, "git", |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let done = started.and_then(Child::wait_with_output).map_err(|error| {
        let word = Text::from_os(args.first().copied().unwrap_or_default());
        Crash::new(text!(
            "git ",
            word,
            " cannot run: ",
            Fault::system(Path::new("git"), &error).reason()
        ))
    })?;
    Ok(done.status.success().then_some(done.stdout))
}

fn commit_of(answer: &[u8]) -> Result<&str, Fault> {
    str::from_utf8(answer)
        .map(strip_str)
        .map_err(|error| Fault::new("UnicodeDecodeError", error.to_string()))
}

/// `base_invariants` reads `held`, the bytes of a base's catalog, and returns the `invariant` of
/// each record under its `id`. Its error is the reason the catalog is unreadable; for the first
/// record the catalog's shape rule fails under the lanes of `fuzz` the reason is `record`, the
/// record's name in the refusal of [`malformed`] as [`python::repr_3_9`] writes it, `: ` and the
/// sentence of the failed rule.
fn base_invariants(held: &[u8], fuzz: &[Text]) -> Result<HashMap<Text, Value>, String> {
    if held.len() as u64 > READ_LIMIT {
        return Err(format!("it holds more than {READ_LIMIT} bytes"));
    }
    let text = str::from_utf8(held).map_err(|error| error.to_string())?;
    let catalog = strict_json(text)?;
    let records = records_of(&catalog).map_err(|fault| fault.reason().to_string())?;
    let mut invariants = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        if let Some(refused) = malformed(index, record, fuzz) {
            let named = python::repr_3_9(&refused.record);
            return Err(format!("record {named}: {}", refused.reason));
        }
        // The shape rule admits an object alone, whose `id` and `invariant` are texts.
        if let Value::Object(record) = record
            && let (Some(Value::String(id)), Some(invariant)) =
                (record.get("id"), record.get("invariant"))
        {
            invariants.insert(id.clone(), invariant.clone());
        }
    }
    Ok(invariants)
}

/// `base_contract` asks the repository of `top` for the commit `<base>^{commit}`, for the merge
/// base of that commit and `HEAD`, for the names of the catalog and of the register's entries in
/// the merge base's tree and, where the tree holds the catalog, for the catalog's bytes there. It
/// reads those bytes as UTF-8 through [`strict_json`] with the [`READ_LIMIT`] bound and holds each
/// record to the catalog's shape rule under the lanes of `fuzz`, the caller's fuzz lanes. A later
/// record of one id replaces the earlier one's invariant.
///
/// # Errors
///
/// `base_contract` returns a `Crash` [`Fault`] when a Git child cannot run, when `base` names no
/// commit, when the commit shares no history with `HEAD`, when the tree or the catalog cannot be
/// read, and when the catalog exceeds [`READ_LIMIT`] bytes, contains invalid UTF-8, fails
/// [`strict_json`], fails [`records_of`] or holds a record the shape rule fails: that crash ends in
/// `record`, the record's name and the sentence of the failed rule. It returns a
/// `UnicodeDecodeError` [`Fault`] when Git prints a commit id containing invalid UTF-8.
pub fn base_contract(
    top: &Path,
    base: &OsStr,
    environ: &Environ,
    fuzz: &[Text],
) -> Result<Base, Fault> {
    let shown = || python::repr_3_9(&Value::String(Text::from_os(base)));
    let mut word = base.to_owned();
    word.push("^{commit}");
    let options = ["--verify", "--quiet", "--end-of-options"].map(OsStr::new);
    let [verify, quiet, end] = options;
    let named = git_read(
        top,
        environ,
        &[OsStr::new("rev-parse"), verify, quiet, end, &word],
    )?
    .ok_or_else(|| {
        Crash::new(text!(
            "--base ",
            shown(),
            " names no commit of this checkout"
        ))
    })?;
    let named = commit_of(&named)?;
    let fork = git_read(top, environ, &["merge-base", named, "HEAD"].map(OsStr::new))?
        .ok_or_else(|| Crash::new(text!("--base ", shown(), " shares no history with HEAD")))?;
    let commit = commit_of(&fork)?;
    let register = format!("{REGISTER}/");
    let listed = git_read(
        top,
        environ,
        &[
            "ls-tree",
            "-z",
            "--full-tree",
            "--name-only",
            commit,
            "--",
            CATALOG,
            &register,
        ]
        .map(OsStr::new),
    )?
    .ok_or_else(|| Crash::new(text!("unreadable tree of ", commit)))?;
    let names: Vec<&[u8]> = listed.split(|&byte| byte == 0).collect();
    let mut invariants = HashMap::new();
    if names.contains(&CATALOG.as_bytes()) {
        let unreadable = || text!("unreadable ", CATALOG, " at ", commit);
        let mut blob = OsString::from(commit);
        blob.push(":");
        blob.push(CATALOG);
        let held = git_read(top, environ, &[OsStr::new("show"), &blob])?
            .ok_or_else(|| Crash::new(unreadable()))?;
        invariants = base_invariants(&held, fuzz)
            .map_err(|reason| Crash::new(text!(unreadable(), ": ", reason)))?;
    }
    let rows = names
        .iter()
        .filter_map(|name| {
            name.strip_prefix(register.as_bytes())?
                .strip_suffix(b".json")
        })
        .map(|stem| Text::from_os(OsStr::from_bytes(stem)))
        .collect();
    Ok(Base {
        commit: Text::from(commit),
        invariants,
        rows,
    })
}

/// `Compared` holds the refusals of [`contract_command`], the report members `contract_base` and
/// `contract_changes`, and [`UNCOMPARED`] as the notice when the call had no base.
pub struct Compared {
    pub refusals: Vec<Refusal>,
    pub extra: Object,
    pub notice: Option<&'static str>,
}

/// `contract_command` returns no refusal, null report members and the notice when `base` is
/// `None`. With a base it reads [`base_contract`], reads the register `verification/intake` under
/// `top` through [`register_rows`] with a sink that drops each refusal, and returns the refusals
/// and changes of [`contract_judgment`] with the commit compared. `fuzz` names the lanes whose
/// records the catalog's shape rule admits with no test and no control, for the catalog and for
/// the base's alike.
///
/// # Errors
///
/// `contract_command` propagates a [`Fault`] from [`base_contract`] and from
/// [`contract_judgment`].
pub fn contract_command(
    top: &Path,
    catalog: &Value,
    base: Option<&OsStr>,
    environ: &Environ,
    fuzz: &[Text],
) -> Result<Compared, Fault> {
    let mut extra = Object::new();
    let Some(base) = base else {
        extra.insert("contract_base", Value::Null);
        extra.insert("contract_changes", Value::Null);
        return Ok(Compared {
            refusals: Vec::new(),
            extra,
            notice: Some(UNCOMPARED),
        });
    };
    let base = base_contract(top, base, environ, fuzz)?;
    let (rows, _) = register_rows(&top.join(REGISTER), &mut |_, _| {});
    let (refusals, changes) =
        contract_judgment(catalog, &rows, &base.invariants, &base.rows, fuzz)?;
    let changes = changes
        .into_iter()
        .map(|change| {
            let mut row = Object::new();
            row.insert("record", Value::String(change.record));
            let rows = change.rows.into_iter().map(Value::String).collect();
            row.insert("rows", Value::Array(rows));
            Value::Object(row)
        })
        .collect();
    extra.insert("contract_base", Value::String(base.commit));
    extra.insert("contract_changes", Value::Array(changes));
    Ok(Compared {
        refusals,
        extra,
        notice: None,
    })
}
