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
//! - BOTH-OR-NEITHER: both texts stand in memory ahead of the first write, and a write that fails
//!   takes away what this run made. An entry that stands is never replaced. A run that is killed
//!   between the two writes leaves the rollback's file alone. That file starts no wave, and the
//!   directory is the caller's to clear.
//! - ONE-READING: the wall clock is read once, by the caller. The day of the inputs, the time of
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

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use super::release::{Release, number};
use super::{same_person, verdict};
use crate::args::Values;
use crate::hit_gate::{self, Form, Refusal};
use crate::host_stop::{civil_from_days, posix_seconds};
use crate::json::{Object, Value};
use crate::plants::files::strerror;
use crate::python::{hexdigest, str_of};
use crate::text::{Text, text};
use crate::tools::build_record::{OWNER, owner_line};

/// The seconds of one day.
const DAY: u64 = 86_400;

/// The names of the two files, in the order of their writes: a start decision never stands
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

/// A check of an option's value: a number of the type `T` in its one spelling.
pub fn spelled<T: std::str::FromStr + ToString>(text: &Text) -> Result<(), String> {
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

/// What the command line asks for, with the files that it names read.
#[derive(Clone, Debug)]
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
    /// Reads what `values` name, each file once. The reader of the command line has held each
    /// number and name to its check.
    ///
    /// # Errors
    ///
    /// The refusal of a command line that names a rollback release without its end, an end without
    /// its release, either beside `--no-way-back`, or none of the three; of a file that does not
    /// read; and of a release's text that is not in its one form.
    pub fn read(values: &Values) -> Result<Self, Refusal> {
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
        let release = |option, what| Release::read(&bytes(option, what)?, what);
        let rollback = match back {
            Some(until) => Some((
                release("--rollback-release", "rollback release file")?,
                until,
            )),
            None => None,
        };
        let build = bytes("--build-record", "build record")?;
        Ok(Self {
            zone: number(required("--zone")).expect("the reader checks it"),
            color: number(required("--color")).expect("the reader checks it"),
            launch_agent: required("--launch-agent").to_owned(),
            change_author: required("--change-author").to_owned(),
            release: release("--release", "release file")?,
            build: String::from_utf8_lossy(&build).into_owned(),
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

/// Holds `asked` to what the receipt judges: the build of the target, the color and the ends.
fn fits(asked: &Asked, receipt: &Object, now: u64) -> Result<(), Refusal> {
    let Asked { release, until, .. } = asked;
    let revision = member(receipt, "revision")?;
    let Some((built, owner)) = owner_line(&asked.build) else {
        return refused(text!(
            "the build record names no revision with one line of the output ",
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

/// Writes each text of `decisions` to a new file of its name in `directory` and returns one line for
/// each, `<SHA-256>  <path>`, the form that `sha256sum -c` reads (BOTH-OR-NEITHER).
///
/// # Errors
///
/// A fault for a file that cannot be created, where an entry stands at its name among the causes, or
/// that cannot be written or synced. The files that this call made are then removed, and the sentence
/// names one that could not be.
pub fn laid(directory: &Path, decisions: &[(&str, String)]) -> Result<String, Refusal> {
    let shown = |path: &Path| Text::from_os(path.as_os_str()).repr();
    let (mut made, mut lines) = (Vec::new(), String::new());
    for (name, text) in decisions {
        let path = directory.join(name);
        let written = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            made.push(path.clone());
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })();
        if let Err(error) = written {
            let mut sentence = text!(shown(&path), " is not written: ", strerror(&error));
            for path in &made {
                if let Err(error) = fs::remove_file(path) {
                    let why = strerror(&error);
                    sentence.push_text(&text!("; ", shown(path), " is not removed: ", why));
                }
            }
            return Err(Refusal::fault(sentence));
        }
        lines.push_str(&format!(
            "{}  {}\n",
            hexdigest(text.as_bytes()),
            path.display()
        ));
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "decide_tests.rs"]
mod tests;
