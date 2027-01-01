//! The word `decide`: the two decision files of one deploy wave, made from a readiness receipt, or
//! a refusal that says why there are none.
//!
//! [`decided`] makes the texts and [`laid`] writes them. The gate's reader of such a file stands in
//! `crates/kestrike/src/failover/rollout/decision.rs`, whose head states the form.
//!
//! - OWN-RECEIPT: a decision is made from the receipt that the judge gives for the inputs in this
//!   very run, on the day that the inputs name. The receipt of the command line has to hold the same
//!   bytes, and no rule reads it beyond that.
//! - NO-DEFAULT: a null role, budget, age or last day refuses. The word fills none of them.
//! - BOTH-OR-NEITHER: both texts stand in memory ahead of the first write. Each file is put at its name
//!   whole and synced ([`put`]), the rollback's first, in one directory that is opened once and held. A
//!   start that cannot be put takes this run's rollback back. Once the start stands, or may stand,
//!   nothing is removed. An entry that stands is never replaced. A run that is killed between the two
//!   leaves the rollback's file alone, whole. That file starts no wave, and the directory is the
//!   caller's to clear.
//! - ONE-READING: the wall clock is read once, behind the judgment. The day of the inputs, the time of
//!   issue and the ends are held to that reading.
//!
//! # What a made file does not show
//!
//! - That anybody with authority took the decision. The names are what the command line gave. The
//!   launch agent is held to the record's launch role, and nothing proves who ran the command. The
//!   change author is compared and not proved: a reader holds that name against the history.
//! - That the zone's directory names the decision. The word prints each file's SHA-256 and writes no
//!   directory file: whoever holds that file names the digests in it.
//! - That the build record came from the tool `build-record`. The record holds no signature, so its
//!   commit is the word of whoever handed it over. The rollback's target is held to no commit: the
//!   evidence for that release is that it ran.

use std::ffi::OsStr;
use std::fs::File;
use std::path::Path;
use std::str::FromStr;

use super::release::{Release, Schema};
use super::{same_person, verdict};
use crate::args::Values;
use crate::gameday::unknown_outcome;
use crate::hit_gate::{self, Form, Refusal};
use crate::host_stop::{Links, RecordFiles, Unput, civil_from_days, posix_seconds, put};
use crate::json::{Object, Value};
use crate::plants::files::strerror;
use crate::python::{hexdigest, str_of};
use crate::text::{Text, text};
use crate::tools::build_record::{OWNER, owner_line};

/// The seconds of one day.
const DAY: u64 = 86_400;

/// The names of the two files, in the order in which they are put: no run leaves a start decision
/// without the rollback decision whose SHA-256 it states.
pub const NAMES: [&str; 2] = ["rollback.txt", "start.txt"];

/// The open gates that a refusal names.
const SHOWN: usize = 3;

fn refused<T>(sentence: impl Into<Text>) -> Result<T, Refusal> {
    Err(Refusal::refused(sentence.into()))
}

fn member<'a>(object: &'a Object, key: &str) -> Result<&'a Value, Refusal> {
    let absent = || Refusal::fault(text!("the judgment holds no member ", key));
    object.get(key).ok_or_else(absent)
}

fn object<'a>(holder: &'a Object, key: &str) -> Result<&'a Object, Refusal> {
    match member(holder, key)? {
        Value::Object(found) => Ok(found),
        _ => Err(Refusal::fault(text!(
            "the judgment's ",
            key,
            " is no object"
        ))),
    }
}

/// The number that `text` spells in decimal digits, with no sign and no leading zero.
fn number<T: FromStr + ToString>(text: &str) -> Option<T> {
    let number: T = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

/// A check of an option's value: a number of the type `T` in its one spelling.
pub fn spelled<T: FromStr + ToString>(text: &Text) -> Result<(), String> {
    let found = text.to_str().and_then(number::<T>);
    let words = "is no number in its one spelling, or is past the field's bound";
    found
        .map(drop)
        .ok_or_else(|| format!("{} {words}", text.repr()))
}

/// A check of an option's value: a name as a decision file holds it.
pub fn named(text: &Text) -> Result<(), String> {
    let name = text.to_str().unwrap_or_default();
    let printable = name.bytes().all(|byte| byte.is_ascii_graphic());
    let words = "is not 1 to 128 printable ASCII characters with no space";
    ((1..=128).contains(&name.len()) && printable)
        .then_some(())
        .ok_or_else(|| format!("{} {words}", text.repr()))
}

/// A check of an option's value: a directory whose path one line of the print holds as it is.
pub fn printable(text: &Text) -> Result<(), String> {
    let held = (text.to_str()).is_some_and(|path| !path.is_empty() && !path.contains('\n'));
    let words = "is empty, or holds a line feed or a byte that is no UTF-8 text";
    held.then_some(())
        .ok_or_else(|| format!("{} {words}", text.repr()))
}

/// What the command line asks for, with the files that it names read.
pub struct Asked {
    pub zone: u16,
    pub color: u16,
    pub launch_agent: String,
    pub change_author: String,
    pub release: Release,
    /// The text of the build record.
    pub build: String,
    /// The end of the start decision, in seconds since 1970. The decision does not hold at it.
    pub until: u64,
    /// The release of the way back with the end of its decision, or none for a release that the
    /// command line says has no way back.
    pub rollback: Option<(Release, u64)>,
    /// The bytes of the receipt.
    pub receipt: Vec<u8>,
}

impl Asked {
    /// Reads what `values` name, each file once, and the checkout at `root` for what the gate's sources
    /// declare of a release. The reader of the command line has held each number and name to its check.
    ///
    /// # Errors
    ///
    /// The refusal of a command line that names a rollback release without its end, an end without
    /// its release, either beside `--no-way-back`, or none of the three; of a file that does not
    /// read; of a release's text that is not in its one form; and of a build record that is no text.
    pub fn read(values: &Values, root: &Path) -> Result<Self, Refusal> {
        let stated = |option: &str| values.get(option).and_then(|value| value.to_str());
        let required = |option: &str| stated(option).expect("the reader requires and checks it");
        let seconds = |text: &str| number(text).expect("the reader checks it");
        let bytes = |option: &str, what: &str| {
            let path = values.get(option).expect("the caller found the option");
            hit_gate::read_file(Path::new(path), Form::Text, &Text::from(what), None)
        };
        let given = values.get("--rollback-release").is_some();
        let back = match (
            given,
            stated("--rollback-until"),
            values.flag("--no-way-back"),
        ) {
            (true, Some(until), false) => Some(seconds(until)),
            (false, None, true) => None,
            _ => {
                return refused(
                    "a decision needs --rollback-release with --rollback-until, or --no-way-back \
                     alone for a release that has no way back",
                );
            }
        };
        let schema = Schema::read(root)?;
        let release = |option, what| Release::read(&bytes(option, what)?, what, &schema);
        let rollback = match back {
            Some(until) => Some((
                release("--rollback-release", "rollback release file")?,
                until,
            )),
            None => None,
        };
        let Ok(build) = String::from_utf8(bytes("--build-record", "build record")?) else {
            return refused("the build record is no UTF-8 text");
        };
        Ok(Self {
            zone: number(required("--zone")).expect("the reader checks it"),
            color: number(required("--color")).expect("the reader checks it"),
            launch_agent: required("--launch-agent").to_owned(),
            change_author: required("--change-author").to_owned(),
            release: release("--release", "release file")?,
            build,
            until: seconds(required("--until")),
            rollback,
            receipt: bytes("--receipt", "receipt")?,
        })
    }
}

/// The UTC day of `seconds` since 1970, as `YYYY-MM-DD`.
fn day(seconds: u64) -> String {
    let days = i64::try_from(seconds / DAY).expect("the days of a u64 of seconds fit an i64");
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Refuses a receipt with a gate open, and names the first [`SHOWN`] with the first reason of each.
fn closed(gates: &Object) -> Result<(), Refusal> {
    if gates.is_empty() {
        return Ok(());
    }
    let first = |(name, gate): &(Text, Value)| {
        let reasons = match gate {
            Value::Object(gate) => gate.get("reasons"),
            _ => None,
        };
        let first = match reasons {
            Some(Value::Array(reasons)) => reasons.first().map(str_of),
            _ => None,
        };
        let first = first.unwrap_or_else(|| Text::from("the record does not lift it"));
        text!(name, ": ", first)
    };
    let shown: Vec<Text> = gates.iter().take(SHOWN).map(first).collect();
    let opening = text!("open gates, ", gates.len(), " in all: ");
    refused(text!(opening, Text::join("; ", &shown)))
}

/// Holds `asked` to what the receipt judges, the build of the target, the color and the ends, and the
/// release of the way back to an ID of its own: a gate that holds the start's release refuses another
/// release under its ID.
fn fits(asked: &Asked, receipt: &Object, now: u64) -> Result<(), Refusal> {
    let Asked { release, until, .. } = asked;
    let revision = member(receipt, "revision")?;
    let Some((built, owner)) = owner_line(&asked.build) else {
        return refused(text!(
            "the build record is not one whole record of a build with the output ",
            OWNER
        ));
    };
    if owner != release.target {
        return refused(text!(
            "the release's target is ",
            release.target.as_str(),
            " and the build record's ",
            OWNER,
            " is ",
            owner
        ));
    }
    if *revision != Value::String(Text::from(built)) {
        return refused(text!(
            "the release's target was built from ",
            built,
            " and the receipt judges ",
            str_of(revision)
        ));
    }
    let way_back = asked.rollback.as_ref().map(|(release, _)| release);
    if way_back.is_some_and(|back| back.id == release.id) {
        return refused(format!(
            "the release of the way back has the start's release ID, {}",
            release.id
        ));
    }
    for ordered in [Some(release), way_back].into_iter().flatten() {
        if !ordered.colors.contains(&asked.color) {
            return refused(format!(
                "release {} orders no color {}",
                ordered.id, asked.color
            ));
        }
    }
    if *until <= now {
        return refused(format!("the start decision ends at {until}, which is past"));
    }
    let last = member(receipt, "valid_until")?;
    let midnight = match last {
        Value::String(last) => posix_seconds(&format!("{last}T00:00:00")),
        _ => None,
    };
    let bound = midnight.and_then(|at| u64::try_from(at).ok()?.checked_add(DAY));
    if bound.is_none_or(|bound| *until > bound) {
        return refused(format!(
            "the start decision ends at {until}, past the receipt's last day, {}",
            str_of(last)
        ));
    }
    match asked.rollback {
        Some((_, back)) if back < *until => refused(format!(
            "the rollback decision ends at {back}, ahead of the start decision's end at {until}"
        )),
        _ => Ok(()),
    }
}

/// The texts of the decision files under their names, in the order of [`NAMES`]: the rollback's and
/// the start's, or the start's alone where `asked` names no way back. `receipt` is the receipt that
/// this run's judge gave under `record`, `own` its text, and `now` the wall clock in seconds since
/// 1970.
///
/// The launch agent is one person with the record's launch role. [`same_person`] compares folded
/// names for equality, and the check of the record refuses a lifted authority gate whose two roles
/// are one person, so the launch agent is not the risk role either.
///
/// # Errors
///
/// The first refusal, in this order: inputs of another day than that of `now`; a given receipt of
/// other bytes than `own`; an open gate; a lifted gate that the evidence contradicts; each reason for
/// which [`verdict`] reads a judgment not ready, a stale item and a null role among them; a launch
/// agent that is not the record's; a change author who is the launch agent; and what [`fits`]
/// refuses.
pub fn decided(
    asked: &Asked,
    record: &Object,
    receipt: &Object,
    own: &str,
    now: u64,
) -> Result<Vec<(&'static str, String)>, Refusal> {
    let (date, today) = (member(receipt, "date")?, day(now));
    if *date != Value::String(Text::from(today.as_str())) {
        return refused(text!(
            "the inputs are of the day ",
            str_of(date),
            ", and today is ",
            today
        ));
    }
    if asked.receipt != own.as_bytes() {
        return refused(
            "the receipt holds other bytes than the one that this run gives for the inputs",
        );
    }
    closed(object(receipt, "gates")?)?;
    let contradicted = object(receipt, "contradicted")?;
    if let Some((_, why)) = contradicted.iter().next() {
        return refused(str_of(why));
    }
    let Value::Array(exceptions) = member(receipt, "exceptions")? else {
        return Err(Refusal::fault(Text::from("the exceptions are no list")));
    };
    if let ("NOT READY", reasons) = verdict(record, object(receipt, "items")?, exceptions)? {
        return refused(Text::join("; ", &reasons));
    }
    let Value::String(launch) = member(object(record, "authority")?, "launch")? else {
        return Err(Refusal::fault(Text::from("the launch role is no text")));
    };
    let agent = Text::from(asked.launch_agent.as_str());
    if !same_person(&agent, launch) {
        return refused(text!(
            "the launch agent ",
            agent,
            " is not the record's launch role, ",
            launch
        ));
    }
    let author = Text::from(asked.change_author.as_str());
    if same_person(&author, &agent) {
        return refused(text!(
            "the change author ",
            author,
            " is the launch agent ",
            agent
        ));
    }
    fits(asked, receipt, now)?;
    let register = str_of(member(receipt, "exception_register_sha256")?);
    let receipt = hexdigest(own.as_bytes());
    let text = |kind: &str, color: &str, release: &Release, rollback: &str, until: u64| {
        format!(
            "wave-decision=1\nkind={kind}\nzone={}\ncolor={color}\nrelease={}\ntarget={}\n\
             release-sha256={}\nrollback={rollback}\nreceipt-sha256={receipt}\n\
             register-sha256={register}\nlaunch-agent={agent}\nchange-author={author}\n\
             issued={now}\nuntil={until}\n",
            asked.zone, release.id, release.target, release.sha256,
        )
    };
    let back = (asked.rollback.as_ref())
        .map(|(release, until)| text("rollback", "any", release, "none", *until));
    let named = back
        .as_ref()
        .map_or_else(|| "none".to_owned(), |back| hexdigest(back.as_bytes()));
    let color = asked.color.to_string();
    let start = text("start", &color, &asked.release, &named, asked.until);
    let texts = [back, Some(start)];
    Ok(NAMES
        .into_iter()
        .zip(texts)
        .filter_map(|(name, text)| Some((name, text?)))
        .collect())
}

/// Opens the directory that `--output` names. Each file is put in the directory that is held here,
/// whatever its name is turned to.
///
/// # Errors
///
/// A fault for a path that opens as no directory.
pub fn opened(files: &impl RecordFiles, path: &Path) -> Result<File, Refusal> {
    files.open_directory(path, Links::Follow).map_err(|error| {
        let shown = Text::from_os(path.as_os_str()).repr();
        let why = strerror(&error);
        Refusal::fault(text!("the directory ", shown, " cannot be opened: ", why))
    })
}

/// Puts each text of `decisions` at its name in the open `directory`, syncs the directory and returns
/// one line for each, `<SHA-256>  <path>`, the form that `sha256sum -c` reads (BOTH-OR-NEITHER).
/// `path` is the directory's path, which [`printable`] holds.
///
/// # Errors
///
/// A fault, whose sentence says what stands:
///
/// - A file that cannot be put, another entry at its name among the causes. The file ahead of it is
///   then removed, and the sentence names one that could not be.
/// - A file whose link failed and that may stand all the same. Nothing is removed.
/// - The directory's failed sync, behind both files. Nothing is removed.
pub fn laid(
    files: &impl RecordFiles,
    directory: &File,
    path: &Path,
    decisions: &[(&str, String)],
) -> Result<String, Refusal> {
    let shown = |name: &str| Text::from_os(path.join(name).as_os_str()).repr();
    let stand = |made: &[(&str, String)]| {
        let stands = |(name, _): &(&str, String)| Text::from(format!("{} stands", shown(name)));
        Text::join(" and ", &made.iter().map(stands).collect::<Vec<_>>())
    };
    let mut lines = String::new();
    for (at, (name, text)) in decisions.iter().enumerate() {
        let why = match put(files, directory, OsStr::new(name), text.as_bytes()) {
            Ok(()) => {
                let digest = hexdigest(text.as_bytes());
                lines.push_str(&format!("{digest}  {}\n", path.join(name).display()));
                continue;
            }
            Err(Unput::MayStand { link, look }) => {
                let look = unknown_outcome(&look, "this run wrote");
                let why = text!("its link failed (", strerror(&link), ") and ", look);
                let mut sentence = text!(shown(name), " may stand: ", why);
                if at > 0 {
                    sentence.push_text(&text!("; ", stand(&decisions[..at])));
                }
                return Err(Refusal::fault(sentence));
            }
            Err(Unput::Taken) => "another entry stands at its name".to_owned(),
            Err(Unput::Undrawn(error) | Unput::Unmade(error) | Unput::Unwritten(error)) => {
                strerror(&error)
            }
        };
        let mut sentence = text!(shown(name), " is not written: ", why);
        for (name, _) in &decisions[..at] {
            if let Err(error) = files.unlink(directory, OsStr::new(name)) {
                let why = strerror(&error);
                sentence.push_text(&text!("; ", shown(name), " is not removed: ", why));
            }
        }
        return Err(Refusal::fault(sentence));
    }
    files.fsync_directory(directory).map_err(|error| {
        let why = strerror(&error);
        let stand = stand(decisions);
        Refusal::fault(text!(stand, ", and their directory is not synced: ", why))
    })?;
    Ok(lines)
}

/// Makes the decisions of `asked` at the one reading of `clock`, the wall clock in seconds since 1970
/// or none ahead of that year, and puts them in `directory` as [`laid`] does. The caller has the
/// judgment of `receipt` behind it.
///
/// # Errors
///
/// The refusal of a clock that stands ahead of 1970, and what [`decided`] and [`laid`] refuse.
pub fn issued(
    files: &impl RecordFiles,
    (directory, path): (&File, &Path),
    asked: &Asked,
    (record, receipt, own): (&Object, &Object, &str),
    clock: &dyn Fn() -> Option<u64>,
) -> Result<String, Refusal> {
    let Some(now) = clock() else {
        return refused("the wall clock stands ahead of 1970");
    };
    laid(
        files,
        directory,
        path,
        &decided(asked, record, receipt, own, now)?,
    )
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
