//! [`contract_judgment`] admits a catalog record whose `invariant` differs from the one a base
//! commit holds under the same id when a `contract-change` row new to the register names the
//! record. [`base_contract`] reads the base from the checkout's own repository: each Git child runs
//! under `-C <top>` with `GIT_DIR`, `GIT_COMMON_DIR` and `GIT_OBJECT_DIRECTORY` removed from its
//! environment, with `GIT_NO_REPLACE_OBJECTS=1`, so that a `refs/replace` entry of the repository
//! stands in for no object of a commit, with `GIT_GRAFT_FILE` empty, so that a graft file gives
//! no commit other parents than it stores, with the targets of Git's second tracing off where
//! the caller's environment names none, so that a target of the caller's Git configuration
//! writes no trace, with Git's search for a repository ended at the checkout's top, by
//! [`confined`], so that a checkout with no repository of its own is compared with no commit of
//! a repository above it, and without the variables that set Git's pathspec mode, so
//! those modes change no
//! judgment and end no admission. Both hold each record to the catalog's shape rule through
//! [`malformed`] before
//! they read a member of it, so an `id` and an `invariant` that are compared are texts of a record
//! the rule admits. Each side is judged under the fuzz lanes of its own inventory: the tree's
//! records under the tree's, the base's under those of the merge base.
//! [`base_contract`] uses tree-entry object ids for catalog and inventory reads.

#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Output, Stdio};

#[cfg(target_os = "linux")]
use super::admit::{limited, read_strict};
use super::fault::Fault;
use super::records::{keyed, malformed, records_of};
use super::register::{Files, try_strict_json};
use super::report::Refusal;
use super::shared::{Crash, READ_LIMIT, nonblank};
#[cfg(target_os = "linux")]
use super::values::{member, members};
use crate::environ::{Environ, get, remove, set};
#[cfg(target_os = "linux")]
use crate::json;
use crate::json::{Object, Text, Unfit, Value};
use crate::research_artifacts::{Entry, tree_entries};
use crate::selector::qualified_lanes;
use crate::text::{strip_str, text};
use crate::tools::record_places::top::{CEILING, LEVEL, apart, ceiling};
use crate::{git, python};

const CODE: &str = "contract-change";
const GIT_PLACES: [&str; 3] = ["GIT_DIR", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY"];
/// The variable that names Git's graft file. Set and empty it names no file, so a Git child
/// reads each commit's stored parents whatever graft file the repository holds.
const GRAFTS: &str = "GIT_GRAFT_FILE";
/// The targets of Git's second tracing, which the caller's Git configuration can set as well.
/// The value `0` turns a target off, and a target of the configuration does not override it;
/// a variable that is set and empty leaves the configuration's target in force.
const TRACE_TARGETS: [&str; 3] = ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"];
const CATALOG: &str = "verification/obligations.json";
const INVENTORY: &str = "scripts/test-inventory.json";
const REGISTER: &str = "verification/intake";
/// `NUMBERED` lists the host report and reconciler status contracts that [`schema_judgment`] compares.
const NUMBERED: [&str; 2] = [
    "crates/kestrike/src/failover/report/contract.json",
    "crates/kestrike/src/failover/report/status_contract.json",
];

/// The caller writes `UNCOMPARED` to standard error when [`contract_command`] returns it as the
/// notice.
pub const UNCOMPARED: &str = "verify-receipts: no --base names a commit, so no invariant is compared with an earlier text and a contract change without its row is admitted";

fn beside(byte: Option<&u8>) -> bool {
    byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
}

/// `names_record` requires a nonblank `changed` string for either kind of match.
/// `names_record` returns `true` when the `property_action` of `row` is an object whose `reference`
/// equals `name` by [`python::equal`]. Otherwise it returns whether the `changed` text of `row`
/// holds `name` at a code point boundary with no ASCII letter, ASCII digit or `-` in the byte
/// before the match or in the byte after it.
#[must_use]
pub fn names_record(row: &Object, name: &Text) -> bool {
    let Some(Value::String(changed)) = row.get("changed").filter(|changed| nonblank(changed))
    else {
        return false;
    };
    let named = Value::String(name.clone());
    if let Some(Value::Object(action)) = row.get("property_action")
        && action
            .get("reference")
            .is_some_and(|reference| python::equal(reference, &named))
    {
        return true;
    }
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

/// `contract_judgment` returns the refusals of [`keyed`] for a `records` object or text, then the
/// refusal of [`malformed`] for each `catalog` record that the catalog's shape rule fails under
/// the lanes of `fuzz`, and compares no member of such a record.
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
    let records = records_of(catalog)?;
    let (mut refusals, mut changes) = (keyed(catalog, fuzz).collect::<Vec<_>>(), Vec::new());
    for (index, record) in records.iter().enumerate() {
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

#[cfg(target_os = "linux")]
fn coded(contract: &Object) -> BTreeSet<String> {
    let mut rows = BTreeSet::new();
    for member in ["labels", "label_first_code", "wire"] {
        let Some(Value::Object(tables)) = contract.get(member) else {
            continue;
        };
        for (name, table) in tables.iter() {
            let items = match table {
                Value::Array(items) => &items[..],
                Value::Integer(_) => std::slice::from_ref(table),
                _ => &[],
            };
            let row = |(at, item)| format!("{member}.{name}[{at}] {}", json::line_sorted(item));
            rows.extend(items.iter().enumerate().map(row));
        }
    }
    rows
}

/// Changes to [`coded`] rows require `tree.schema > base.schema`. A violation produces a
/// `contract-schema` [`Refusal`].
#[cfg(target_os = "linux")]
fn schema_judgment(name: &str, base: &Value, tree: &Value) -> Result<Option<Refusal>, Fault> {
    let (from, to) = (member(base, "schema")?, member(tree, "schema")?);
    let (held, now) = (coded(members(base)?), coded(members(tree)?));
    if held == now || python::less(from, to) == Some(true) {
        return Ok(None);
    }
    let gone = held.difference(&now).map(|row| format!(" -{row}"));
    let new = now.difference(&held).map(|row| format!(" +{row}"));
    let (rows, from, to) = (
        gone.chain(new).collect::<String>(),
        json::line(from),
        json::line(to),
    );
    Ok(Some(Refusal {
        code: "contract-schema",
        record: Value::String(name.into()),
        reason: format!(
            "{name} states schema {to}, no number above the base's {from}, and differs in{rows}"
        )
        .into(),
    }))
}

/// `Base` holds what [`base_contract`] read: the whole id of the commit compared, the `invariant`
/// of each record of that commit's catalog under its id, the stems of the `*.json` names
/// directly under that commit's register, and each contract of [`NUMBERED`] that the commit holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    pub commit: Text,
    pub invariants: HashMap<Text, Value>,
    pub rows: HashSet<Text>,
    contracts: Vec<(&'static str, Value)>,
}

/// `untraced` sets each of [`TRACE_TARGETS`] that `environ` leaves unset or empty to `0`: a
/// Git process started in `environ`, or in an environment that inherits those three
/// variables from it, writes no trace to a target that a Git configuration names. A target
/// that `environ` names stays as it is.
pub(super) fn untraced(environ: &mut Environ) {
    for name in TRACE_TARGETS {
        if get(environ, name).is_none_or(|target| target.is_empty()) {
            set(environ, name, "0".into());
        }
    }
}

/// `git_ended` starts `git -C <top> <args>` through [`git::git_spawned`] in `environ` without the
/// `GIT_PLACES` variables, with piped standard output and standard error and the caller's standard
/// input, waits for it once and returns its end: its exit status and both streams. That starter
/// sets `GIT_NO_REPLACE_OBJECTS=1`, so the child reads each object as the repository stores it:
/// the admission and the pointer rule compare a head with the base's own project files, entries
/// and blobs, whatever `refs/replace` entry the caller's repository holds. The child runs with
/// [`GRAFTS`] set and empty, so a merge base and an ancestry follow each commit's stored
/// parents whatever graft file the caller's repository holds or the caller's environment
/// names. [`untraced`] sets the targets of Git's second tracing off where `environ` leaves
/// them unset or empty, so a target of that tracing in the caller's Git configuration writes
/// no trace of a child; a target that the caller's environment names stays the caller's, and
/// the variables of Git's first tracing, which no configuration sets, stay as `environ` has
/// them.
///
/// # Errors
///
/// `git_ended` returns the crash `git <first argument> cannot run: <error>` when the start or the
/// wait for the output fails.
pub(super) fn git_ended(top: &Path, environ: &Environ, args: &[&OsStr]) -> Result<Output, Crash> {
    let mut given = environ.clone();
    for name in GIT_PLACES {
        remove(&mut given, name);
    }
    set(&mut given, GRAFTS, OsString::new());
    untraced(&mut given);
    let started = git::git_spawned(&given, |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    started.and_then(Child::wait_with_output).map_err(|error| {
        let word = Text::from_os(args.first().copied().unwrap_or_default());
        Crash::new(text!(
            "git ",
            word,
            " cannot run: ",
            Fault::system(Path::new("git"), &error).reason()
        ))
    })
}

/// `git_read` returns the standard output of [`git_ended`] when Git exits 0, and `None` for any
/// other end. The pointer rule reads each commit through it.
///
/// # Errors
///
/// `git_read` returns the crash of [`git_ended`].
pub(super) fn git_read(
    top: &Path,
    environ: &Environ,
    args: &[&OsStr],
) -> Result<Option<Vec<u8>>, Crash> {
    let done = git_ended(top, environ, args)?;
    Ok(done.status.success().then_some(done.stdout))
}

/// `confined` is `environ` with Git's search for a repository ended at `top`, so a checkout that
/// holds no repository of its own is read through none that stands above it, and without the
/// variables that set Git's pathspec mode, which Git refuses beside the literal mode the pointer
/// rule's children ask for and for a listing of a tree by its paths. Where the directory above
/// `top` holds a
/// colon, which the variable that ends
/// the search cannot state, Git is asked which repository it finds from `top`, and the search
/// stays open where that repository is the checkout's own: its top level is `top` itself, and
/// its Git directory is the one that the `.git` entry at `top` names, a directory or the file of
/// a linked work tree. The top level alone shows no such thing: a repository above the checkout
/// whose `core.worktree` names the checkout prints the checkout's path as its own.
///
/// # Errors
///
/// `confined` returns a crash where `top` does not resolve, and where the directory above it
/// holds a colon and Git finds no repository whose top level is `top` and whose Git directory
/// the `.git` entry at `top` names, or a Git child that is asked cannot run.
pub(super) fn confined(top: &Path, environ: &Environ) -> Result<Environ, Fault> {
    let mut given = git::without_pathspec_modes(environ.clone());
    match ceiling(top, environ) {
        Ok(Some(value)) => set(&mut given, CEILING, value),
        Ok(None) => (),
        Err(reason) => {
            let mut found = given.clone();
            for name in git::REPOSITORY_VARIABLES {
                remove(&mut found, name);
            }
            let level = git_ended(top, &found, &LEVEL.map(OsStr::new))?;
            let level = level.status.success() && apart(top, &level.stdout).is_none();
            if !(level && own_repository(top, &found)?) {
                return Err(Crash::new(Text::from(reason)).into());
            }
        }
    }
    Ok(given)
}

/// The words that ask Git for the absolute path of the Git directory of the repository it reads.
const GIT_DIRECTORY: [&str; 2] = ["rev-parse", "--absolute-git-dir"];
/// The word that names the `.git` entry of the directory a Git child runs in as its repository,
/// with no search: a directory, or the file by which a linked work tree names its own.
const OWN: &str = "--git-dir=.git";

/// `own_repository` tells whether the repository Git finds from `top` under an open search, in
/// `found`, is the one that the `.git` entry at `top` names: Git answers the question of its Git
/// directory both ways, and the two answers resolve to one path. A checkout with no `.git`
/// entry has no second answer, whatever repository above it claims its directory as a work
/// tree.
///
/// # Errors
///
/// `own_repository` returns the crash of a Git child that cannot run.
fn own_repository(top: &Path, found: &Environ) -> Result<bool, Fault> {
    let asked = |words: &[&str]| -> Result<Option<std::path::PathBuf>, Fault> {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let printed = git_read(top, found, &words)?;
        Ok(printed.and_then(|printed| {
            let printed = printed.strip_suffix(b"\n").unwrap_or(&printed);
            let named = Path::new(OsStr::from_bytes(printed));
            let whole = named.is_absolute();
            whole.then(|| crate::paths::resolve(named).ok()).flatten()
        }))
    };
    let open = asked(&GIT_DIRECTORY)?;
    let own = asked(&[&[OWN][..], &GIT_DIRECTORY[..]].concat())?;
    Ok(open.is_some() && open == own)
}

fn commit_of(answer: &[u8]) -> Result<&str, Fault> {
    str::from_utf8(answer)
        .map(strip_str)
        .map_err(|error| Fault::new("UnicodeDecodeError", error.to_string()))
}

fn oversize() -> String {
    format!("it holds more than {READ_LIMIT} bytes")
}

/// `listed_blob` returns the object id from a base-tree entry for a regular file of at most
/// [`READ_LIMIT`] bytes. Its error is the reason the file is unreadable. A symbolic link's blob
/// stores the target path.
fn listed_blob(entry: &Entry) -> Result<&[u8], String> {
    if !entry.regular {
        return Err("it is no regular file".to_owned());
    }
    match (&entry.id, entry.size) {
        (Some(id), Some(size)) if size <= READ_LIMIT => Ok(id),
        (Some(_), Some(_)) => Err(oversize()),
        _ => Err("its entry in the tree lists no size".to_owned()),
    }
}

/// Why a path that a commit's tree lists twice is unreadable.
pub(super) const LISTED_TWICE: &str = "the tree lists it twice";

/// `bound_blob` returns the bytes of the blob that `entry` lists for the path `name` of `commit`,
/// read only as the one object the path names: a regular file of at most [`READ_LIMIT`] bytes
/// whose listed id `rev-parse` gives for the path and `cat-file -t` calls a blob. A listing of
/// another object, and an id that Git would peel to a blob, are therefore no file.
///
/// # Errors
///
/// `bound_blob` returns the crash `unreadable <name> at <commit>: <reason>` for an entry that
/// fails one of those tests, `unreadable <name> at <commit>` where Git cannot print the blob, and
/// the crash of [`git_read`].
pub(super) fn bound_blob(
    top: &Path,
    environ: &Environ,
    commit: &str,
    name: &str,
    entry: &Entry,
) -> Result<Vec<u8>, Crash> {
    let unreadable = || text!("unreadable ", name, " at ", commit);
    let refused = |reason: &str| Crash::new(text!(unreadable(), ": ", reason));
    let id = OsStr::from_bytes(listed_blob(entry).map_err(|reason| refused(&reason))?);
    let answers = |words: &[&OsStr], answer: &[u8]| -> Result<bool, Crash> {
        let said = git_read(top, environ, words)?;
        Ok(said.as_deref().map(<[u8]>::trim_ascii) == Some(answer))
    };
    let path = format!("{commit}:{name}");
    let named = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &path,
    ]
    .map(OsStr::new);
    if !answers(&named, id.as_bytes())? {
        return Err(refused(
            "its path names another object than its listed entry",
        ));
    }
    if !answers(&[OsStr::new("cat-file"), OsStr::new("-t"), id], b"blob")? {
        return Err(refused("its listed object is no blob"));
    }
    let printed = git_read(
        top,
        environ,
        &[OsStr::new("cat-file"), OsStr::new("blob"), id],
    )?;
    printed.ok_or_else(|| Crash::new(unreadable()))
}

/// `try_held_json` reads `held`, the bytes of a file of a commit's tree or of the working tree,
/// as UTF-8 through [`try_strict_json`] with the [`READ_LIMIT`] bound, in one parse. The inner
/// error is the reason the file is no such document.
///
/// # Errors
///
/// The outer error is the reader's refused reservation, which says nothing of what the file
/// holds. The pointer rule reads a file that is no strict JSON as a document its side lacks,
/// and passes this error on as a fault of the run.
pub(super) fn try_held_json(held: &[u8]) -> Result<Result<Value, String>, Unfit> {
    if held.len() as u64 > READ_LIMIT {
        return Ok(Err(oversize()));
    }
    match str::from_utf8(held) {
        Ok(text) => try_strict_json(text),
        Err(error) => Ok(Err(error.to_string())),
    }
}

/// `base_invariants` returns the `invariant` of each record of `catalog`, a base's catalog, under
/// its `id`. Its error is the reason the catalog is unreadable. For the first item the catalog's
/// shape rule fails under the lanes of `fuzz`, a key of a `records` object or a code point of a
/// `records` text ahead of a record, the reason is `record`, the item's name in the refusal of
/// [`malformed`] as [`python::repr_3_9`] writes it, `: ` and the sentence of the failed rule.
fn base_invariants(catalog: &Value, fuzz: &[Text]) -> Result<HashMap<Text, Value>, String> {
    let records = records_of(catalog).map_err(|fault| fault.reason().to_string())?;
    let failed = |refused: Refusal| {
        let named = python::repr_3_9(&refused.record);
        format!("record {named}: {}", refused.reason)
    };
    if let Some(refused) = keyed(catalog, fuzz).next() {
        return Err(failed(refused));
    }
    let mut invariants = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        if let Some(refused) = malformed(index, record, fuzz) {
            return Err(failed(refused));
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

/// `base_contract` reads the contract of the merge base of `base` and `HEAD`. Its Git children
/// run in `environ` as [`confined`] gives it: with Git's search for a repository ended at
/// `top`, so that the base is a commit of the checkout's own repository and a checkout that
/// holds none is compared with no commit of a repository above it, and without the variables
/// that set Git's pathspec mode: Git refuses the listing
/// of a tree by its paths under the glob mode and under the mode that folds case, and each path
/// the listing names is one the tool wrote, to be read as it is written.
///
/// # Errors
///
/// `base_contract` returns a `Crash` [`Fault`] when a Git child cannot run, when `base` names no
/// commit of the checkout's own repository, a `base` that only a repository above the checkout
/// holds among them, when the commit shares no history with
/// `HEAD`, when the tree, the catalog or the
/// inventory cannot be read, when either file exceeds [`READ_LIMIT`] bytes, contains invalid
/// UTF-8 or is no strict JSON, when the parse of either finds no room, which the crash says
/// with the reservation, and when the catalog fails [`records_of`] or holds an item
/// the shape rule fails: that crash ends in `record`, the item's name and the sentence of the
/// failed rule. It returns a `UnicodeDecodeError` [`Fault`] when Git prints a commit id
/// containing invalid UTF-8. It returns the crash of [`confined`] as well.
pub fn base_contract(top: &Path, base: &OsStr, environ: &Environ) -> Result<Base, Fault> {
    let environ = &confined(top, environ)?;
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
    let unlisted = || Crash::new(text!("unreadable tree of ", commit));
    let files = ["ls-tree", "-z", "-l", "--full-tree", commit, "--"];
    let files: Vec<&OsStr> = files
        .into_iter()
        .chain([CATALOG, INVENTORY])
        .chain(NUMBERED)
        .map(OsStr::new)
        .collect();
    let entries = tree_entries(&git_read(top, environ, &files)?.ok_or_else(unlisted)?);
    let register = format!("{REGISTER}/");
    let rows = ["ls-tree", "-z", "--full-tree", "--name-only", commit, "--"];
    let rows: Vec<&OsStr> = rows
        .into_iter()
        .chain([register.as_str()])
        .map(OsStr::new)
        .collect();
    let listed = git_read(top, environ, &rows)?.ok_or_else(unlisted)?;
    let unreadable = |name: &str| text!("unreadable ", name, " at ", commit);
    let held = |name: &str| -> Result<Option<Value>, Crash> {
        let mut found = entries.iter().filter(|entry| entry.path == name.as_bytes());
        let Some(entry) = found.next() else {
            return Ok(None);
        };
        let refused = |reason: String| Crash::new(text!(unreadable(name), ": ", reason));
        if found.next().is_some() {
            return Err(refused(LISTED_TWICE.to_owned()));
        }
        let bytes = bound_blob(top, environ, commit, name, entry)?;
        match try_held_json(&bytes) {
            Ok(read) => read.map(Some).map_err(refused),
            Err(unfit) => Err(refused(unfit.to_string())),
        }
    };
    let mut invariants = HashMap::new();
    if let Some(catalog) = held(CATALOG)? {
        let fuzz = held(INVENTORY)?.map_or_else(Vec::new, |held| qualified_lanes(&held).fuzz);
        invariants = base_invariants(&catalog, &fuzz)
            .map_err(|reason| Crash::new(text!(unreadable(CATALOG), ": ", reason)))?;
    }
    let mut contracts = Vec::new();
    for name in NUMBERED {
        contracts.extend(held(name)?.map(|contract| (name, contract)));
    }
    let rows = listed
        .split(|&byte| byte == 0)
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
        contracts,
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
/// `None`. With a base, `contract_command` calls [`base_contract`] and returns the refusals
/// and changes from [`contract_judgment`] for the caller's register snapshot `rows`, along with the compared commit. `fuzz` names the fuzz lanes of
/// the tree's inventory, under which the shape rule judges the records of `catalog`; the base's
/// records are judged under the base's own.
///
/// # Errors
///
/// `contract_command` propagates a [`Fault`] from [`base_contract`], from [`contract_judgment`]
/// and from [`read_strict`] for a contract of [`NUMBERED`] that the base holds.
#[cfg(target_os = "linux")]
pub fn contract_command(
    top: &Path,
    catalog: &Value,
    base: Option<&OsStr>,
    environ: &Environ,
    fuzz: &[Text],
    rows: &Files,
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
    let base = base_contract(top, base, environ)?;
    let (mut refusals, changes) =
        contract_judgment(catalog, rows, &base.invariants, &base.rows, fuzz)?;
    for (name, held) in &base.contracts {
        let tree = read_strict(top, name, limited)?;
        refusals.extend(schema_judgment(name, held, &tree)?);
    }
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
