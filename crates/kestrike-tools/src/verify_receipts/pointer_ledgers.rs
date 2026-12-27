//! The ledgers the pointer rule reads for one `admit`, as one value: the paths the command names
//! with `--ledger` or, where it names none, the paths the list file [`LIST`] holds, one a line.
//! [`read`] alone decides the set, so a change of who names the ledgers changes this function
//! and no rule that reads them. The list is read closed: a listed path that is missing or is no
//! ledger is refused by name, and a path the base's list holds stays listed.

use std::collections::HashSet;
use std::ffi::OsString;

use super::fault::Fault;
use super::pointer::{SHOWN, shown};
use super::pointer_links::text;
use super::pointer_sides::{Side, Tree, plain};
use super::report::Refusal;
use crate::json::{Object, Text, Value};

/// The list file's place: each line is the path of one ledger, below the checkout's top.
pub(super) const LIST: &str = "verification/ledgers.txt";
/// A `--ledger` value that names no file of the tree or of the base.
const ARGUMENT: &str = "ledger-argument";
/// A named or listed file that is no ledger, or whose entries cannot be read by id.
const FILE: &str = "ledger-file";
/// A ledger the base holds and the head lacks.
const DELETED: &str = "ledger-deleted";
/// A list that is malformed, names a missing path or drops a path the base's list holds.
const LISTED: &str = "ledger-list";
const NO_LEDGER: &str = "it is no ledger: a verification ledger holds rows, and a formal ledger holds targets and properties";
const NO_PATH: &str = "is no path below the checkout's top: parts joined by `/`, none of them empty, `.`, `..` or `.git`, no white space or control character, and no more than 4,096 bytes";
const NO_FILE: &str = "is no regular file below the top of the tree";
const NO_TEXT: &str =
    "--ledger names a path that is no UTF-8, shown with its unread bytes replaced";
const GONE: &str = "the base holds this ledger and the head holds no file there";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A document with `rows`: the ledger of a verification contract.
    Verification,
    /// A document with `targets` and `properties`: the formal ledger.
    Formal,
}

impl Kind {
    /// The member whose entries the rule judges.
    pub(super) fn member(self) -> &'static str {
        match self {
            Self::Verification => "rows",
            Self::Formal => "properties",
        }
    }

    /// The word a refusal names such an entry by.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Verification => "row",
            Self::Formal => "property",
        }
    }
}

/// One ledger of the set: its path below the checkout's top and its document at the head.
pub(super) struct Ledger {
    pub path: String,
    pub kind: Kind,
    pub doc: Value,
    /// Whether the path enters the list of ledgers with this change: the run reads the list,
    /// a base stands, and the base's list does not name the path to a run, which a list that
    /// the head's reader refuses does for none of its lines. No run that reads the list
    /// read the file the base holds there, so the comparison against the base takes none of
    /// that file's entries as standing and each entry of the ledger enters.
    pub enters: bool,
}

/// `refusal` is a refusal whose record is `record` and whose reason opens with `ledger`: in its
/// quoted form where it holds a control character, so that the reason is one line, and cut as
/// [`shown`] cuts a path where it is longer than that, so that one long path does not grow the
/// refusal of each entry of its ledger.
fn refusal(code: &'static str, record: &str, ledger: &str, reason: &str) -> Refusal {
    let reason = if ledger.contains(char::is_control) || ledger.len() > SHOWN {
        format!("{}: {reason}", shown(ledger))
    } else {
        format!("{ledger}: {reason}")
    };
    Refusal {
        code,
        record: Value::String(Text::from(record)),
        reason: Text::from(reason),
    }
}

/// `refused` is a refusal that names the ledger or the list at `path` as its record.
pub(super) fn refused(code: &'static str, path: &str, reason: &str) -> Refusal {
    refusal(code, path, path, reason)
}

/// `beside` is the path of `name` in the directory of the ledger at `ledger`.
pub(super) fn beside(ledger: &str, name: &str) -> String {
    match ledger.rsplit_once('/') {
        Some((directory, _)) => format!("{directory}/{name}"),
        None => name.to_owned(),
    }
}

impl Ledger {
    /// `beside` is the path of `name` in the ledger's directory.
    pub(super) fn beside(&self, name: &str) -> String {
        beside(&self.path, name)
    }

    /// `refused` is a refusal of the entry `id` of the member the rule judges; the entry's id is
    /// the refusal's record.
    pub(super) fn refused(&self, code: &'static str, id: &str, reason: &str) -> Refusal {
        let word = self.kind.word();
        refusal(code, id, &self.path, &format!("{word} {id}: {reason}"))
    }
}

/// `each` lends each object of the array `member` of `doc` that holds a text `id`, under that id
/// and in the array's order.
fn each<'a>(doc: &'a Value, member: &str) -> impl Iterator<Item = (&'a str, &'a Object)> {
    let held = match doc {
        Value::Object(doc) => doc.get(member),
        _ => None,
    };
    let held = match held {
        Some(Value::Array(held)) => held.as_slice(),
        _ => &[],
    };
    held.iter().filter_map(|entry| match entry {
        Value::Object(entry) => Some((text(entry, "id")?, entry)),
        _ => None,
    })
}

/// `entries` is the list of [`each`] entry of `member` in `doc`.
pub(super) fn entries<'a>(doc: &'a Value, member: &str) -> Vec<(&'a str, &'a Object)> {
    each(doc, member).collect()
}

/// `entry` is the entry of `member` in `doc` whose id is `id`, found with no list made, and none
/// where `doc` holds the id more than once: a base's document, which is read by its kind alone,
/// may hold an id twice, and no one of two entries is the entry the id names.
pub(super) fn entry<'a>(doc: &'a Value, member: &str, id: &str) -> Option<&'a Object> {
    let mut found = each(doc, member).filter(|(held, _)| *held == id);
    let (_, first) = found.next()?;
    found.next().is_none().then_some(first)
}

/// `olds` lends each entry of `member` in `then`, a base's document, whose id is `id`: more than
/// one where the base holds the id more than once, so a rule that asks whether an id stood at
/// the base reads every entry of it and its answer rests on no order of the base's entries.
pub(super) fn olds<'a>(
    then: &'a Value,
    member: &'a str,
    id: &'a str,
) -> impl Iterator<Item = &'a Object> {
    let held = each(then, member).filter(move |(held, _)| *held == id);
    held.map(|(_, old)| old)
}

/// `kind_of` reads `bytes`, the bytes of the ledger at `path` of `side`, through
/// [`Side::parsed`] and tells its kind by its members: strict JSON that holds `rows` alone of
/// the members `rows`, `targets` and `properties`, or the other two alone. The inner error is
/// the reason the bytes are no ledger.
///
/// # Errors
///
/// `kind_of` returns the crash of [`Side::parsed`]: a parse that found no room is a fault of
/// the run and no reason that the file is no ledger.
fn kind_of(side: &Side, path: &str, bytes: &[u8]) -> Result<Result<(Kind, Value), String>, Fault> {
    let doc = match side.parsed(path, bytes)? {
        Ok(doc) => doc,
        Err(reason) => return Ok(Err(format!("it is no strict JSON: {reason}"))),
    };
    let held = |name: &str| matches!(&doc, Value::Object(doc) if doc.get(name).is_some());
    let kind = match (held("rows"), held("targets"), held("properties")) {
        (true, false, false) => Kind::Verification,
        (false, true, true) => Kind::Formal,
        _ => return Ok(Err(NO_LEDGER.into())),
    };
    Ok(Ok((kind, doc)))
}

/// `document` holds each member of the kind of `doc`, a ledger that [`kind_of`] read, to
/// an array of objects with a text `id`. The document holds an id once, across its members as a
/// formal ledger's schema asks, so that an entry read by its id is the one entry of that id, and
/// an id holds a character and no control character, so that a refusal or a notice that names it
/// is one line.
fn document((kind, doc): (Kind, Value)) -> Result<(Kind, Value), String> {
    let member = |name: &str| match &doc {
        Value::Object(doc) => doc.get(name),
        _ => None,
    };
    let members: &[&str] = match kind {
        Kind::Verification => &["rows"],
        Kind::Formal => &["targets", "properties"],
    };
    let mut ids = HashSet::new();
    for name in members {
        let read = entries(&doc, name);
        if !matches!(member(name), Some(Value::Array(held)) if held.len() == read.len()) {
            return Err(format!(
                "its {name} are no array of objects with a text id each"
            ));
        }
        let odd = |(id, _): &&(&str, &Object)| id.is_empty() || id.contains(char::is_control);
        if let Some((id, _)) = read.iter().find(odd) {
            return Err(format!(
                "its entries hold the id {id:?}, empty or with a control character"
            ));
        }
        if let Some((id, _)) = read.iter().find(|(id, _)| !ids.insert(id.to_string())) {
            return Err(format!("its entries hold the id {id} twice"));
        }
    }
    Ok((kind, doc))
}

/// `shaped` reads the file at `path` of `side` as a ledger by its kind alone, through
/// [`kind_of`]: a base's ledger that holds an entry with no id, or an id twice, still holds its
/// other entries, which [`entries`] reads, so the credit of none of them is shed with it. It
/// returns `None` for a file the side lacks and for one that is no ledger.
///
/// # Errors
///
/// `shaped` returns the crash of [`Side::file`] and of [`kind_of`], so a ledger whose parse
/// found no room is never read as a side with no ledger.
pub(super) fn shaped(side: &Side, path: &str) -> Result<Option<(Kind, Value)>, Fault> {
    match side.file(path)? {
        Some(bytes) => Ok(kind_of(side, path, &bytes)?.ok()),
        None => Ok(None),
    }
}

/// `held` reads the file at `path` of `side` as the head's reader takes a ledger, through
/// [`kind_of`] and [`document`], with its kind: the command `row` judges a row of a ledger
/// whose every entry holds its id once. It returns `None` for a file the side lacks and for one
/// that is no such ledger.
///
/// # Errors
///
/// `held` returns the crash of [`Side::file`] and of [`kind_of`].
pub(super) fn held(side: &Side, path: &str) -> Result<Option<(Kind, Value)>, Fault> {
    match side.file(path)? {
        Some(bytes) => Ok(kind_of(side, path, &bytes)?.and_then(document).ok()),
        None => Ok(None),
    }
}

/// `lines` reads a list file's bytes: each line is one [`plain`] path, ended by a line feed and
/// held once.
fn lines(bytes: &[u8]) -> Result<Vec<String>, String> {
    let text = str::from_utf8(bytes).map_err(|error| format!("it is no UTF-8: {error}"))?;
    if !(text.is_empty() || text.ends_with('\n')) {
        return Err("its last line ends with no line feed".into());
    }
    let mut paths = Vec::new();
    let mut held = HashSet::new();
    for line in text.split_terminator('\n') {
        if !plain(line) {
            return Err(format!("its line {line:?} {NO_PATH}"));
        }
        if !held.insert(line) {
            return Err(format!("it names {line} twice"));
        }
        paths.push(line.to_owned());
    }
    Ok(paths)
}

/// `named` lends each path a base's list names, once: each run of its bytes between two line
/// feeds that is UTF-8 and a [`plain`] path, as it is written. A line of another form names no
/// path, whatever a reading that replaces its bytes or drops a carriage return would make of it.
fn named(bytes: &[u8]) -> impl Iterator<Item = &str> {
    let mut held = HashSet::new();
    let lines = bytes.split(|&byte| byte == b'\n');
    let paths = lines.filter_map(|line| str::from_utf8(line).ok());
    paths.filter(move |path| plain(path) && held.insert(*path))
}

/// `listed` returns the paths of the head's list file, and none where the tree holds no list.
/// It refuses a list that is no regular file or that [`lines`] cannot read, and reads no ledger
/// from it. With a base it refuses each path the base's list names that the head's list lacks,
/// so that a listed ledger leaves the list by no change the admission passes; the base's list is
/// held by each path that [`named`] reads of it, whatever the form of its other lines. Beside
/// each path it tells whether the path enters the list, as [`Ledger::enters`] reads it: a base
/// stands, and its list does not name the path to a run. A base's list names a path to a run
/// only where [`lines`], the head's reader, takes the whole list: a run at the base refused any
/// other list and read no ledger from it, so a path that [`named`] recovers from such a list
/// stood in no list a run read, and the head that repairs the list has each such ledger enter.
fn listed(
    tree: &Tree,
    base: Option<&Side>,
    refusals: &mut Vec<Refusal>,
) -> Result<Vec<(String, bool)>, Fault> {
    let read = match tree.side.file(LIST)? {
        Some(bytes) => lines(&bytes),
        None if tree.holds(LIST) => Err("it is no regular file of the tree".into()),
        None => Ok(Vec::new()),
    };
    let head = match read {
        Ok(paths) => paths,
        Err(reason) => {
            refusals.push(refused(LISTED, LIST, &reason));
            return Ok(Vec::new());
        }
    };
    let before = match base {
        Some(base) => base.file(LIST)?,
        None => None,
    };
    let listed: HashSet<&str> = head.iter().map(String::as_str).collect();
    let before = before.as_deref().unwrap_or_default();
    let read = lines(before).is_ok();
    let mut stood = HashSet::new();
    for path in named(before) {
        if read {
            stood.insert(path);
        }
        if !listed.contains(path) {
            let reason = format!("the base's list names {path} and the head's does not");
            refusals.push(refused(LISTED, LIST, &reason));
        }
    }
    let enters = |path: &String| base.is_some() && !stood.contains(path.as_str());
    let entering: Vec<bool> = head.iter().map(enters).collect();
    Ok(head.into_iter().zip(entering).collect())
}

/// `read` decides the set of ledgers and reads each at the head: the paths of `named`, the
/// command's `--ledger` values, or the list's where `named` is empty, each once. A path the head
/// lacks is refused as a deleted ledger where `base` holds a ledger there by its kind, whatever
/// the form of its entries, as a listed path that
/// is missing where the list names it, and as an argument otherwise, as is a value that is no
/// UTF-8. It returns the ledgers read and adds the refusals of reading them to `refusals`. A
/// ledger the command names enters no list, so the base's file at its path is its baseline.
///
/// # Errors
///
/// `read` returns the crash of a file the rule cannot read and of [`kind_of`]: a ledger whose
/// parse found no room is refused under no code, since nothing was read of what it holds.
pub(super) fn read(
    tree: &Tree,
    base: Option<&Side>,
    named: &[OsString],
    refusals: &mut Vec<Refusal>,
) -> Result<Vec<Ledger>, Fault> {
    let listing = named.is_empty();
    let mut paths = if listing {
        listed(tree, base, refusals)?
    } else {
        Vec::new()
    };
    for path in named {
        match path.to_str() {
            Some(path) if plain(path) => paths.push((path.to_owned(), false)),
            Some(path) => {
                let reason = format!("--ledger names it, and it {NO_PATH}");
                refusals.push(refused(ARGUMENT, path, &reason));
            }
            None => refusals.push(refused(ARGUMENT, &path.to_string_lossy(), NO_TEXT)),
        }
    }
    let mut taken = HashSet::new();
    paths.retain(|(path, _)| taken.insert(path.clone()));
    let mut ledgers = Vec::new();
    for (path, enters) in paths {
        let found = tree.side.file(&path)?;
        let deleted = match base {
            Some(base) if found.is_none() => shaped(base, &path)?.is_some(),
            _ => false,
        };
        let read = match found.as_deref() {
            Some(bytes) => Some(kind_of(&tree.side, &path, bytes)?.and_then(document)),
            None => None,
        };
        let (code, reason) = match read {
            Some(Ok((kind, doc))) => {
                let ledger = Ledger {
                    path,
                    kind,
                    doc,
                    enters,
                };
                ledgers.push(ledger);
                continue;
            }
            Some(Err(reason)) => (FILE, reason),
            None if deleted => (DELETED, GONE.into()),
            None if listing => (LISTED, format!("{LIST} names it, and it {NO_FILE}")),
            None if base.is_none() => (ARGUMENT, format!("--ledger names it, and it {NO_FILE}")),
            None => (
                ARGUMENT,
                format!("--ledger names it, and it {NO_FILE} and no ledger of the base"),
            ),
        };
        refusals.push(refused(code, &path, &reason));
    }
    Ok(ledgers)
}
