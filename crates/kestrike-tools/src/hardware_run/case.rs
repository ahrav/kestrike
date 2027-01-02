//! [`Execution::run_case`] runs one case of a role: its two listings, the checks of its inputs and
//! its predecessor's readiness, its start under supervision, its end, and the verdicts that decide
//! whether the case fails the role.
//!
//! The case reads the mappings file its inputs name once ahead of its start and, where the
//! supervision of a started case returns with no error, once behind it, each through the host
//! module's bounded reader. A file that reader refuses ahead of the start leaves the case
//! unstarted. One it refuses behind the case fails the role and records a null digest, and its
//! sentence is the role's first failure only where no earlier failure stands. An error of
//! supervision behind the start leaves the case's entry without `mappings_after`. The lane keeps
//! no descriptor between the two reads: the two digests it records compare the bytes the two
//! reads returned, and what the path held between them is not the lane's to show.
//!
//! Where the entry records a mappings file ahead of the case and the read behind it gives no
//! digest, the entry says why in `mappings_unread`: `absent` where the reader found no entry at
//! the path, as an unlink of the file leaves it, `refused` where the reader refused the file,
//! and `failed` for every other read that gave no facts. The lane judges none of the three
//! beyond the refusal: the judge's pass (`hardware_lane/defects.rs`) reads the member, and takes
//! a null digest behind a case only under `absent`. The case's exit event, which the lane appends
//! to the observer's log behind that read, holds the same member with the same word, and no such
//! member where the entry holds none: the judge's reads of a run's files
//! (`hardware_lane/judge/run_files.rs`) hold the entry's word to the event's. Where the read
//! behind the case gives another digest than the read ahead of it, the lane fails nothing for it
//! and the exit event holds that second digest as `mappings_changed`; where both reads give one
//! digest, the event holds it as `mappings_unchanged`; and the event of a case with no digest
//! ahead of it or none behind it holds neither member. The judge's reads refuse a case whose
//! exit event holds the first member, and one whose entry records another digest than the
//! second, so the
//! entry's two digests, which are the receipt's own, do not decide alone.
//!
//! The lane's memory does not follow the length of a file that a case's profile or its inputs
//! name, or that its executable writes ahead of the case's start. The digest of the abrupt-death
//! evidence is taken over a streamed read through a block of fixed size, so the entry's `evidence`
//! holds the SHA-256 of every byte of a file of any length, up to the length the file's
//! descriptor reported when the digest began: the read takes no byte past that length, faults
//! the role where the file ended short of it, and asks the role's interrupt ahead of each block,
//! so a recorded signal ends the digest and the case stays unstarted. Each listing is read
//! through the host
//! module's reader with a bound, which stops one byte past [`LISTING_BYTES`], and a longer one
//! fails the role and leaves the case unstarted, with neither count recorded. So does a listing
//! that the reader does not return: the lane records no count of a file it did not read. A case's two
//! transcripts are read behind the start, each within the host module's budget of a transcript,
//! and a longer one fails the role as an unread one does, with no part of it read as the case's
//! output. The observer's log is read ahead of the start and behind it, within the observer's
//! budget of a log.
//!
//! The entry's `summary`, `executed`, `witness_counts`, `missing_witnesses` and `closed` are read
//! from the case's two transcripts. A transcript that the host module's reader does not return
//! fails the role, and the entry then holds none of the five: an unread stream is not recorded
//! as one that printed nothing. So does a transcript whose name holds another file than the one
//! the lane made for the case: the lane keeps a handle of each of the two files from ahead of the
//! case's start, and the read behind the case holds the file it opens by name to that handle's
//! device and inode, so what a case put at a transcript's name is not read as what it printed.
//! The failure's sentence names the transcript's path and is the
//! role's first failure only where no earlier failure stands. In either case the entry shows
//! it: one that holds `end` and no `summary` is of a case whose transcript the lane did not
//! read. The two transcripts are read each for itself, so what the lane read of one stands
//! beside the other's failure: the entry of such a case holds `transcripts`, with the
//! `test result:` lines of each stream the lane read and a null for each it did not, and the
//! fault controller reads a failed test there.
//!
//! The abrupt-death evidence is opened only at the path the environment holds under the name of
//! the profile's `evidence`. With that variable unset or empty the case is unrun, as where the path
//! names no regular file, and the lane opens no path for it: an empty value names no path. A
//! relative path under that name fails the
//! role by the words of a relative path input, ahead of any open: the entry would record a path
//! that names no file without the lane's directory.
//!
//! A case whose entry records a mappings file starts with [`RECORD_SHA256`] set to the digest of
//! the read ahead of its start, the `sha256` of the entry's `mappings`, so the case can hold the
//! record it acts on to the one the lane read. The lane sets the variable itself, as it sets
//! `KESTRIKE_EPISODE`: the value is no input of the case, the entry's `inputs` do not hold it, and
//! a case with no mappings file starts without the variable whatever the lane's own environment
//! holds under the name.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::entry::object;
use super::lane::{Case, recorded};
use super::role::{Execution, Halt};
use crate::environ::Environ;
use crate::hardware_host::{self as hh, MappingsRead, MappingsRefusal};
use crate::hardware_lane::{self as hl, CHANNEL, MAPPINGS_FORMAT, PATH_INPUTS};
use crate::host_stop::{Delivered, Record};
use crate::json::{Integer, Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::process::Interrupt;
use crate::python::{repr, truthy};
use crate::selector::parse_summaries;
use crate::test_run::{LISTING_BYTES, Supervised, supervise};
use crate::text::{Text, text};

/// The variable under which a case gets the SHA-256 the lane recorded of its mappings file ahead
/// of its start, as 64 lowercase hexadecimal digits. The hardware release case reads it under this
/// name (`crates/kestrike/src/bind/group_hardware_tests.rs`), and the manifest check refuses a case
/// or a role's `env` that names it.
const RECORD_SHA256: &str = "KESTRIKE_RECORD_SHA256";

fn string(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        _ => Text::new(),
    }
}

fn names(values: &[Text]) -> Value {
    Value::Array(values.iter().cloned().map(Value::String).collect())
}

pub(super) fn integer(value: i64) -> Value {
    let digits = value.unsigned_abs().to_string();
    Value::Integer(Integer::from_digits(value < 0, &digits).expect("decimal digits"))
}

impl Execution<'_> {
    pub(super) fn run_case(&mut self, executable: &Path, case: &Object) -> Result<(), Halt> {
        let id = string(case.get("id").expect("checked id"));
        let mut entry = Object::new();
        entry.insert("id", Value::String(id.clone()));
        for key in ["expected", "restoration"] {
            entry.insert(key, case.get(key).cloned().unwrap_or(Value::Null));
        }
        let ran = self.case_body(executable, case, &id, &mut entry);
        if let Some(Value::Array(cases)) = self.section().get_mut("cases") {
            cases.push(Value::Object(entry));
        }
        ran
    }

    fn case_body(
        &mut self,
        executable: &Path,
        case: &Object,
        id: &Text,
        entry: &mut Object,
    ) -> Result<(), Halt> {
        let cause = match self.rows.get_text(id) {
            Some(Value::Object(row)) => match row.get("cause") {
                Some(cause) => cause.clone(),
                None => return Err(self.faulted(Text::from("KeyError: 'cause'"))),
            },
            _ => return Err(self.faulted(text!("KeyError: ", id.repr()))),
        };
        entry.insert("registry_cause", cause);
        let stem = hl::artifact_name(id);
        let dir = self
            .prepared
            .run
            .dir()
            .expect("the run directory stands behind the build")
            .to_owned();
        let package_root = self
            .prepared
            .run
            .package_root()
            .and_then(Text::to_os)
            .map(PathBuf::from);
        let expected = case.get("expected").cloned().unwrap_or(Value::Null);
        let mut counts = Vec::new();
        for (name, flag) in [("listed", None), ("ignored", Some("--ignored"))] {
            let out = dir.join(format!("{stem}.{name}"));
            let err = dir.join(format!("{stem}.{name}.stderr"));
            let mut argv: Vec<OsString> =
                vec![executable.into(), "--list".into(), "--exact".into()];
            argv.extend(flag.map(OsString::from));
            argv.push(id.to_os().unwrap_or_default());
            let status = match supervise(
                self.interrupt,
                &argv,
                &out,
                &err,
                package_root.as_deref(),
                self.prepared.run_environ,
            ) {
                Ok(Supervised::Exited(status)) => status,
                Ok(Supervised::Unstarted(error)) => {
                    let reason =
                        text!("the listing of ", id, " did not start: ", error.to_string());
                    return Err(self.faulted(reason));
                }
                Err(stop) => return Err(self.halted(stop)),
            };
            let wanted = text!(id, ": test");
            let listed = if status == 0 {
                let Ok(lines) = hh::read_within(&out, LISTING_BYTES) else {
                    self.fail(text!(
                        id,
                        " has a listing at ",
                        Text::from_os(out.as_os_str()).repr(),
                        " that is longer than ",
                        LISTING_BYTES,
                        " bytes"
                    ));
                    return Ok(());
                };
                let Some(lines) = lines else {
                    let at = Text::from_os(out.as_os_str()).repr();
                    self.fail(text!(id, " has a listing at ", at, " that cannot be read"));
                    return Ok(());
                };
                let count = lines
                    .splitlines()
                    .iter()
                    .filter(|line| **line == wanted)
                    .count();
                i64::try_from(count).unwrap_or(i64::MAX)
            } else {
                -1
            };
            counts.push(integer(listed));
        }
        entry.insert("listed", counts[0].clone());
        entry.insert("ignored", counts[1].clone());
        if counts
            .iter()
            .any(|count| !crate::python::equal(count, &expected))
        {
            self.fail(text!(
                id,
                " listed ",
                repr(&counts[0]),
                " and ignored ",
                repr(&counts[1]),
                ", declared ",
                repr(&expected)
            ));
            return Ok(());
        }
        let inputs: Vec<Text> = case
            .get("inputs")
            .and_then(crate::python::iterated)
            .map(|names| names.iter().map(string).collect())
            .unwrap_or_default();
        let value_of = |environment: &Environ, name: &Text| {
            let name = name.to_os()?;
            let found = environment.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| Text::from_os(value))
        };
        let environment = self.prepared.environment.clone();
        let missing: Vec<Text> = inputs
            .iter()
            .filter(|name| {
                value_of(&environment, name).is_none() && !CHANNEL.iter().any(|c| **name == *c)
            })
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.fail(text!(id, " lacks inputs ", repr(&names(&missing))));
            return Ok(());
        }
        if let Some(Value::String(evidence)) = self.profile().get("evidence").cloned()
            && !evidence.is_empty()
        {
            let path = value_of(&environment, &evidence).filter(|path| !path.is_empty());
            if let Some(path) = path
                .as_ref()
                .filter(|path| !path.as_bytes().starts_with(b"/"))
            {
                self.fail(text!(
                    id,
                    " names a relative ",
                    &evidence,
                    " ",
                    path.repr(),
                    "; the lane takes an absolute path"
                ));
                return Ok(());
            }
            let (path, file) = match (path.as_ref().map_or(Ok(None), evidence_file), path) {
                (Ok(Some(file)), Some(path)) => (path, file),
                (Err(error), Some(path)) => return Err(self.faulted(unread(&path, &error))),
                // No variable or an empty one, which names no path to open, or no regular file
                // at its path.
                _ => {
                    let unrun = text!("no abrupt-death evidence named by ", &evidence);
                    entry.insert("unrun", Value::String(unrun.clone()));
                    self.fail(text!(id, " unrun: ", unrun));
                    return Ok(());
                }
            };
            let digest = match evidence_digest(&file, self.interrupt) {
                Ok(Ok(digest)) => digest,
                Ok(Err(signal)) => {
                    self.fail(text!(
                        "interrupted by signal ",
                        signal,
                        " before ",
                        id,
                        " started"
                    ));
                    return Ok(());
                }
                Err(error) => return Err(self.faulted(unread(&path, &error))),
            };
            let mut named = Object::new();
            named.insert("path", Value::String(path));
            named.insert("sha256", Value::String(Text::from(digest)));
            entry.insert("evidence", Value::Object(named));
        }
        let channel = inputs.iter().any(|name| *name == CHANNEL[0]);
        if channel && self.args.controller.as_ref().is_none_or(Text::is_empty) {
            let unrun = Text::from(
                "no containment controller to fence the endpoint and contain the device and host",
            );
            entry.insert("unrun", Value::String(unrun.clone()));
            self.fail(text!(id, " unrun: ", unrun));
            return Ok(());
        }
        let role = self.role().clone();
        let mut declared: Vec<Text> = inputs.clone();
        if let Some(Value::Object(env)) = role.get("env") {
            declared.extend(env.iter().map(|(name, _)| name.clone()));
        }
        declared.sort_by(|a, b| a.code_points().cmp(b.code_points()));
        declared.dedup();
        // A path input selects the case's mappings file whichever of the case and its role's `env`
        // names it, since the case is given the names of both.
        let selectors: Vec<&str> = PATH_INPUTS
            .into_iter()
            .filter(|name| declared.iter().any(|input| *input == *name))
            .collect();
        for name in &selectors {
            let value = value_of(&environment, &Text::from(*name)).unwrap_or_default();
            if !value.as_bytes().starts_with(b"/") {
                self.fail(text!(
                    id,
                    " names a relative ",
                    *name,
                    " ",
                    value.repr(),
                    "; the lane takes an absolute path"
                ));
                return Ok(());
            }
        }
        let mut given = Object::new();
        for name in &declared {
            if let Some(value) = value_of(&environment, name) {
                given.insert(name.clone(), Value::String(value));
            }
        }
        entry.insert("inputs", Value::Object(given.clone()));
        let path = match hl::mappings_path(&given) {
            Ok(path) => path,
            Err(fault) => return Err(self.faulted(fault)),
        };
        let facts = match named_mappings(&path) {
            Ok(read) => read.facts(),
            Err(refused) => {
                entry.insert("mappings", Value::Null);
                self.fail(text!(
                    id,
                    " names a mappings file at ",
                    repr(&path),
                    " that ",
                    refused.to_string()
                ));
                return Ok(());
            }
        };
        entry.insert("mappings", facts.map_or(Value::Null, Value::Object));
        if !selectors.is_empty() {
            match hl::mappings_identity(entry) {
                Ok(true) => {}
                Ok(false) => {
                    self.fail(text!(
                        id,
                        " names no readable mappings file of format ",
                        MAPPINGS_FORMAT.join(" or ").as_str(),
                        " at ",
                        repr(&path)
                    ));
                    return Ok(());
                }
                Err(fault) => return Err(self.faulted(fault)),
            }
            let platform = match self.section().get("platform") {
                Some(Value::Object(platform)) => platform.clone(),
                _ => Object::new(),
            };
            let name = self.args.platform.clone().unwrap_or_default();
            match hl::function_gap(&name, &platform, entry) {
                Ok(None) => {}
                Ok(Some(gap)) => {
                    self.fail(text!(id, " ", gap));
                    return Ok(());
                }
                Err(fault) => return Err(self.faulted(fault)),
            }
        }
        let differing = match hl::declared_inputs_differ(&role, &Value::Object(given.clone())) {
            Ok(differing) => differing,
            Err(fault) => return Err(self.faulted(fault)),
        };
        if !differing.is_empty() {
            let env = role.get("env").cloned().unwrap_or(Value::Null);
            self.fail(text!(
                id,
                " inputs ",
                repr(&Value::Object(differing)),
                " differ from the role's declared ",
                repr(&env)
            ));
            return Ok(());
        }
        let checked = match Case::new(case) {
            Ok(checked) => checked,
            Err(error) => return Err(self.faulted(Text::from(error.to_string()))),
        };
        if let Some(Value::String(after)) = role.get("after")
            && !after.is_empty()
        {
            let wait = std::time::Duration::try_from_secs_f64(self.prepared.wait)
                .unwrap_or(std::time::Duration::MAX);
            let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
            let ack = match lane.wait_after(&checked, wait) {
                Ok(ack) => ack,
                Err(error) => return Err(self.faulted(Text::from(error.to_string()))),
            };
            entry.insert("ack", ack.clone().map_or(Value::Null, Value::Object));
            if ack.is_none() {
                self.fail(text!(
                    id,
                    " started without the ",
                    after,
                    " role's readiness"
                ));
                return Ok(());
            }
        }
        let mut env: Environ = environment
            .iter()
            .filter(|(name, _)| {
                name != "RUNNER_TRACKING_ID" && !name.as_bytes().starts_with(b"KESTRIKE_")
            })
            .cloned()
            .collect();
        for (name, value) in given.iter() {
            if let (Some(name), Some(value)) = (name.to_os(), string(value).to_os()) {
                env.retain(|(key, _)| *key != name);
                env.push((name, value));
            }
        }
        crate::environ::set(&mut env, "KESTRIKE_EPISODE", self.args.episode.clone());
        if let Some(Value::Object(facts)) = entry.get("mappings")
            && let Some(Value::String(digest)) = facts.get("sha256")
            && let Some(digest) = digest.to_os()
        {
            crate::environ::set(&mut env, RECORD_SHA256, digest);
        }
        let arguments = match hl::case_arguments(case) {
            Ok(arguments) => arguments,
            Err(fault) => return Err(self.faulted(fault)),
        };
        let mut command = vec![Value::String(Text::from_os(executable.as_os_str()))];
        command.extend(arguments);
        entry.insert("command", Value::Array(command.clone()));
        let argv: Vec<OsString> = command
            .iter()
            .map(|word| string(word).to_os().unwrap_or_default())
            .collect();
        let stdout = dir.join(format!("{stem}.stdout"));
        let stderr = dir.join(format!("{stem}.stderr"));
        if let Some(signal) = self.terminated() {
            self.fail(text!(
                "interrupted by signal ",
                signal,
                " before ",
                id,
                " started"
            ));
            return Ok(());
        }
        let opened = if channel {
            match self.open_channel(
                &checked, &dir, &stem, &mut given, &mut env, &stdout, &stderr,
            ) {
                Ok(opened) => Some(opened),
                Err(error) => {
                    let reason = text!(
                        "the containment channel of ",
                        id,
                        " cannot be made: ",
                        error.to_string()
                    );
                    return Err(self.faulted(reason));
                }
            }
        } else {
            None
        };
        if opened.is_some() {
            entry.insert("inputs", Value::Object(given.clone()));
        }
        let started = self.supervised_case(
            &checked,
            entry,
            &argv,
            &env,
            package_root.as_deref(),
            &stdout,
            &stderr,
        );
        if matches!(started, Ok(Some(_))) {
            let (digest, unread) = match named_mappings(&path) {
                Ok(MappingsRead::Facts(facts)) => (facts.get("sha256").cloned(), None),
                Ok(MappingsRead::Absent) => (None, Some("absent")),
                Ok(MappingsRead::Failed) => (None, Some("failed")),
                Err(refused) => {
                    self.fail(text!(
                        id,
                        " ended with a mappings file at ",
                        repr(&path),
                        " that ",
                        refused.to_string()
                    ));
                    (None, Some("refused"))
                }
            };
            entry.insert("mappings_after", digest.unwrap_or(Value::Null));
            // The word stands only beside a reading ahead of the case: a case with no mappings
            // file has no reading for the judge to hold the one behind it to.
            if let Some(word) = unread
                && matches!(entry.get("mappings"), Some(Value::Object(_)))
            {
                entry.insert("mappings_unread", Value::String(Text::from(word)));
            }
        }
        if let Some(opened) = opened {
            let exchanges = self.close_channel(opened);
            entry.insert("channel", Value::Array(exchanges));
        }
        match started? {
            None => Ok(()),
            Some(status) => self.after_case(case, id, entry, status, &stdout, &stderr, channel),
        }
    }

    /// `after_case` records the case's exit and its exit event, then what its two transcripts
    /// print. The entry's `end` is the exit event that the log holds: the event of an append
    /// that returned, and the event of one whose unlock or close failed behind its whole line,
    /// as [`recorded`] reads it. An append error other than `Written` ends the role as a
    /// fault, with `exit` and no `end` in the entry and no transcript read, and a lane with
    /// no observer log, whose append is no error, stores a null `end`. It reads each transcript
    /// by its name and holds the file it opens there to the
    /// handle the lane kept of the file it made for the case: a transcript that the host module's
    /// reader does not return, one longer than the budget of a transcript, and one whose name
    /// holds another file than that one, each fail the
    /// role ahead of
    /// every verdict, by a sentence with its path that is the role's first failure where no
    /// earlier one stands, and the entry then holds none of `summary`, `executed`,
    /// `witness_counts`, `missing_witnesses` and `closed`. Each transcript is read for itself,
    /// so one that is not read hides nothing of the other: such an entry holds `transcripts`,
    /// an object with `stdout` and `stderr`, each the `test result:` lines of that stream where
    /// the lane read it and a null where it did not. A role that declares a kill fails, by
    /// the words of a case that was not killed at its declared point, where the entry holds no
    /// `killed`, where the case's status is not -9, and where what the lane stored of its kill
    /// holds `ended`: the leader had then ended ahead of the lane's send, as by a SIGKILL of its
    /// own, and the kill at the declared point did not end it. An entry that holds custody
    /// beside its `killed` fails by its group's outliving the kill, in those words' place, and
    /// the words are the role's first failure only where no earlier one stands, as a kill that
    /// the lane stored as `unrecorded` leaves one.
    #[expect(clippy::too_many_arguments)]
    fn after_case(
        &mut self,
        case: &Object,
        id: &Text,
        entry: &mut Object,
        status: Option<i32>,
        stdout: &Path,
        stderr: &Path,
        channel: bool,
    ) -> Result<(), Halt> {
        let status_value = status.map_or(Value::Null, |status| integer(i64::from(status)));
        entry.insert("exit", status_value.clone());
        let mut fields = Object::new();
        fields.insert("case", Value::String(id.clone()));
        fields.insert("status", status_value);
        // The word of an unread path stands in the exit event as in the entry, so the log holds
        // what the lane said of that read and the judge's reads hold the receipt's copy to it.
        if let Some(word) = entry.get("mappings_unread") {
            fields.insert("mappings_unread", word.clone());
        }
        // So does the digest of that read: the entry's two digests are the receipt's own, so the
        // event names the one digest both reads gave, or the second where it is another, and the
        // judge's reads hold the entry to the first and refuse on the second.
        let before = match entry.get("mappings") {
            Some(Value::Object(facts)) => facts.get("sha256"),
            _ => None,
        };
        if let (Some(Value::String(before)), Some(Value::String(after))) =
            (before, entry.get("mappings_after"))
        {
            let member = match before == after {
                true => "mappings_unchanged",
                false => "mappings_changed",
            };
            fields.insert(member, Value::String(after.clone()));
        }
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        // `supervise` stores the handles of the two transcripts at every start it reports as
        // started, and this step runs only behind such a start.
        let made = lane.transcripts.take();
        let made = made.expect("a started case's transcripts are held until this read");
        let delivered = Delivered::new();
        let appended = lane.observer.append(
            &mut lane.clocks,
            &mut Record::new(&delivered),
            "exit",
            fields,
        );
        match recorded(appended) {
            Ok(event) => entry.insert("end", event.map_or(Value::Null, Value::Object)),
            Err(error) => return Err(self.faulted(Text::from(error.to_string()))),
        }
        // Each transcript is read for itself, so one that the lane cannot read hides nothing of
        // the other: every unread one fails the role, by its own path.
        let mut read = [None, None];
        for ((path, made), slot) in [stdout, stderr].into_iter().zip(&made).zip(&mut read) {
            match hh::read_made(path, made, hh::TRANSCRIPT_BYTES) {
                Ok(Some(transcript)) => *slot = Some(transcript),
                unread => {
                    let why = match unread {
                        Err(hh::Refused::Replaced) => {
                            Text::from(" that is not the file the lane gave the case")
                        }
                        Err(hh::Refused::TooLong) => {
                            text!(" that is longer than ", hh::TRANSCRIPT_BYTES, " bytes")
                        }
                        _ => Text::from(" that cannot be read"),
                    };
                    let at = Text::from_os(path.as_os_str()).repr();
                    self.fail(text!(id, " has a transcript at ", at, why));
                }
            }
        }
        let prefix = Text::from("test result:");
        let results = |transcript: &Text| -> Vec<Text> {
            let lines = transcript.splitlines().into_iter();
            lines.filter(|line| line.starts_with(&prefix)).collect()
        };
        let [Some(out), Some(err)] = &read else {
            let mut transcripts = Object::new();
            for (stream, transcript) in ["stdout", "stderr"].into_iter().zip(&read) {
                let lines = transcript
                    .as_ref()
                    .map(|transcript| names(&results(transcript)));
                transcripts.insert(stream, lines.unwrap_or(Value::Null));
            }
            entry.insert("transcripts", Value::Object(transcripts));
            return Ok(());
        };
        let mut output = Text::new();
        output.push_text(out);
        output.push_str("\n");
        output.push_text(err);
        let summary = results(&output);
        entry.insert("summary", names(&summary));
        let parsed = match parse_summaries(&Text::join("\n", &summary)) {
            Ok(parsed) => parsed,
            Err(crate::selector::Error::Refused(_)) => Vec::new(),
            Err(crate::selector::Error::Fault(fault)) => return Err(self.faulted(fault)),
        };
        let counts = match parsed.as_slice() {
            [(_, only)] if only.lines() == 1 => Some(only),
            _ => None,
        };
        let executed = counts.and_then(|counts| Integer::sum([counts.passed(), counts.failed()]));
        entry.insert(
            "executed",
            match (counts, executed) {
                (None, _) => Value::Null,
                (Some(_), Some(sum)) => Value::Integer(sum),
                (Some(_), None) => {
                    return Err(
                        self.faulted(Text::from("the executed count passes the integer bound"))
                    );
                }
            },
        );
        let declared = case.get("witnesses").and_then(crate::python::iterated);
        let texts =
            declared.filter(|items| items.iter().all(|item| matches!(item, Value::String(_))));
        let witnesses: Vec<Text> = match texts {
            Some(items) => items.iter().map(string).collect(),
            None => {
                return Err(self.faulted(text!("the witnesses of ", id, " are no texts")));
            }
        };
        let mut witness_counts = Object::new();
        let mut missing = Vec::new();
        for witness in &witnesses {
            let seen = count(&output, witness);
            if seen == 0 {
                missing.push(witness.clone());
            }
            witness_counts.insert(
                witness.clone(),
                integer(i64::try_from(seen).unwrap_or(i64::MAX)),
            );
        }
        entry.insert("witness_counts", Value::Object(witness_counts));
        entry.insert("missing_witnesses", names(&missing));
        let role = self.role().clone();
        let closed = match role.get("closing") {
            Some(Value::String(closing)) if !closing.is_empty() && output.contains(closing) => {
                Value::String(closing.clone())
            }
            _ => Value::Null,
        };
        entry.insert("closed", closed.clone());
        // The lane's hold writes `stopped` where the census of the ending step finds a member in
        // the group of a leader that has ended. Where the group is gone behind the hold's stop,
        // the entry gains no `custody`. The judge turns down each entry that holds `stopped`, so
        // a case that would pass with it fails the role here, in either kind of role.
        let halted = entry.get("stopped").map(|proof| {
            text!(
                id,
                "'s process group was stopped by the lane: ",
                string(proof)
            )
        });
        if role.get("kill").is_some() {
            // A stored kill that holds `ended` found the leader ended ahead of the lane's send.
            let ended = |killed: &Value| match killed {
                Value::Object(kill) => kill.get("ended").is_some(),
                _ => false,
            };
            if entry.get("custody").is_some() && entry.get("killed").is_some() {
                self.fail(text!(id, "'s process group outlived its scheduled SIGKILL"));
            } else if entry.get("killed").is_none_or(ended) || status != Some(-libc::SIGKILL) {
                let shown = status.map_or_else(|| "None".to_owned(), |status| status.to_string());
                self.fail(text!(
                    id,
                    " was not killed at its declared point; exit ",
                    shown
                ));
            } else if let Some(halted) = halted {
                self.fail(halted);
            } else if !missing.is_empty() {
                self.fail(text!(id, " lacks witnesses ", repr(&names(&missing))));
            }
            return Ok(());
        }
        let Some(status) = status else {
            let stop = entry.get("stop").map(string).unwrap_or_default();
            self.fail(text!(id, " stopped by ", stop, "; its output is cut off"));
            return Ok(());
        };
        if truthy(&closed) {
            self.fail(text!(
                id,
                " closed on a SIGTERM the lane did not send; its run was cut short"
            ));
            return Ok(());
        }
        let expected = case.get("expected").cloned().unwrap_or(Value::Null);
        let passing = counts.is_some_and(|counts| {
            counts.failed().to_string() == "0"
                && crate::python::equal(&Value::Integer(counts.passed().clone()), &expected)
        });
        if status != 0 || !passing {
            self.fail(text!(
                id,
                " exited ",
                status,
                " with ",
                repr(&names(&summary))
            ));
            return Ok(());
        }
        if entry.get("descendants").is_some() {
            self.fail(text!(id, " left descendants running"));
            return Ok(());
        }
        if let Some(halted) = halted {
            self.fail(halted);
            return Ok(());
        }
        if !missing.is_empty() {
            self.fail(text!(id, " lacks witnesses ", repr(&names(&missing))));
            return Ok(());
        }
        if channel {
            let exchanges = match entry.get("channel") {
                Some(Value::Array(exchanges)) => exchanges.clone(),
                _ => Vec::new(),
            };
            let one = exchanges.len() == 1
                && exchanges.iter().all(|exchange| {
                    let exchange = object(exchange);
                    matches!(exchange.get("acknowledged"), Some(Value::Bool(true)))
                        && matches!(exchange.get("census"), Some(Value::Array(census)) if !census.is_empty())
                });
            if !one {
                self.fail(text!(
                    id,
                    " made ",
                    exchanges.len(),
                    " containment exchanges, not one acknowledged with a census"
                ));
            }
        }
        Ok(())
    }
}

/// `named_mappings` reads the mappings file that `path` names through [`hh::mappings_read`]. It
/// returns [`MappingsRead::Failed`] where `path` is no text or names no path the system can
/// spell, and else the reader's answer: the file's facts, [`MappingsRead::Absent`] for a path
/// with no entry, [`MappingsRead::Failed`] for a file the reader cannot read or that is no
/// regular file, or the reader's refusal of a file longer than the format's byte limit or of a
/// read that returns another count of bytes than the size reported ahead of it.
fn named_mappings(path: &Value) -> Result<MappingsRead, MappingsRefusal> {
    match path {
        Value::String(path) => path
            .to_os()
            .map_or(Ok(MappingsRead::Failed), |path| hh::mappings_read(&path)),
        _ => Ok(MappingsRead::Failed),
    }
}

/// `evidence_file` returns `Ok(None)` if `path.to_os()` fails. Otherwise it opens the path's pure
/// form once through the crate's opener, [`open_regular`], and the digest reads through the
/// returned descriptor. `evidence_file` returns `Ok(None)` for a path that holds no entry and
/// for an entry that is no regular file; the opener waits for no writer of a FIFO. After an
/// error of the opener, `evidence_file` returns `Ok(None)` if the metadata lookup by path
/// fails or identifies a nonregular file.
///
/// # Errors
///
/// `evidence_file` returns the opener's error, of its lookup, its open or its read of the
/// opened file's status, if metadata by path identifies a regular file.
fn evidence_file(path: &Text) -> io::Result<Option<File>> {
    let Some(path) = path.to_os() else {
        return Ok(None);
    };
    let path = PathBuf::from(OsString::from_vec(crate::paths::pure_bytes(
        path.as_bytes(),
    )));
    match open_regular(&path) {
        Ok(Opened::File(file)) => Ok(Some(file)),
        Ok(Opened::Absent | Opened::Other) => Ok(None),
        Err(error) if std::fs::metadata(&path).is_ok_and(|status| status.is_file()) => {
            Err(error.into_error())
        }
        Err(_) => Ok(None),
    }
}

fn unread(path: &Text, error: &io::Error) -> Text {
    text!(
        "the evidence file ",
        path.repr(),
        " cannot be read: ",
        error.to_string()
    )
}

/// The SHA-256 of the evidence file behind `file`, over the bytes up to the length the descriptor
/// reports ahead of the read, or the signal that `interrupt` held at the start of a block. The
/// digest reads no byte past that length, so a file that grows under the read does not hold the
/// case from its start, and it asks the interrupt ahead of each block of the digest's reader.
///
/// # Errors
///
/// `evidence_digest` returns the error of the status read or of a read, and an error of the kind
/// `UnexpectedEof` where the file ended short of the reported length: such a digest would be of
/// bytes that no reading of the file's length held together.
fn evidence_digest(file: &File, interrupt: &Interrupt) -> io::Result<Result<String, i32>> {
    let length = file.metadata()?.len();
    let mut captured = Captured {
        file,
        left: length,
        interrupt,
        stopped: None,
    };
    let digest = crate::guest_binder::sha256(&mut captured);
    if let Some(signal) = captured.stopped {
        return Ok(Err(signal));
    }
    let digest = digest?;
    if captured.left != 0 {
        let read = length - captured.left;
        let short = format!("it ended at {read} of {length} bytes");
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, short));
    }
    Ok(Ok(digest))
}

/// The reader of [`evidence_digest`]: `left` is what remains of the captured length, and
/// `stopped` the signal that ended the read.
struct Captured<'a> {
    file: &'a File,
    left: u64,
    interrupt: &'a Interrupt,
    stopped: Option<i32>,
}

impl Read for Captured<'_> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        if let Some(signal) = self.interrupt.recorded() {
            self.stopped = Some(signal);
            return Err(io::Error::other("a recorded signal ended the read"));
        }
        let most = usize::try_from(self.left).map_or(block.len(), |left| left.min(block.len()));
        let mut file = self.file;
        let count = file.read(&mut block[..most])?;
        self.left -= u64::try_from(count).unwrap_or(self.left).min(self.left);
        Ok(count)
    }
}

fn count(text: &Text, needle: &Text) -> usize {
    if needle.is_empty() {
        return text.code_points().count() + 1;
    }
    let (haystack, needle) = (text.as_bytes(), needle.as_bytes());
    let (mut seen, mut at) = (0, 0);
    while let Some(found) = haystack[at..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        seen += 1;
        at += found + needle.len();
    }
    seen
}

#[cfg(test)]
#[path = "case_tests.rs"]
pub(super) mod tests;
