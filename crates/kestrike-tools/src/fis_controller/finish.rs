//! [`Episode::finish`] ends the case and judges the lane receipt. [`Episode::complete`] runs the
//! watch and then [`Episode::finish`].

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use super::deadline::duration;
use super::episode::{Episode, field};
use super::failure::{Failure, SystemError};
use super::judge::{self, Judged};
use super::marks::Marks;
use super::seam::{Case, Seam};
use super::seconds::{Seconds, whole_float};
use super::section::Verdict;
use crate::hardware_lane::HELD;
use crate::host_stop::{Files, Record};
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::python::{hexdigest, iterated, str_of, truthy};
use crate::text::{Text, newlines, text};

const RECEIPT_LINE: &str = "receipt: ";

const FAILED_LINE: &str = "test result: FAILED";

struct Reading {
    /// `lane_receipt_sha256` and the judge's input both come from these bytes.
    data: Vec<u8>,
    hardware: Object,
    credited: Value,
    failed: bool,
    died: Option<Integer>,
}

enum Judgment {
    Settled,
    Rejected,
}

impl<C: Case> Episode<'_, C> {
    /// For an episode without an acknowledged experiment, [`Episode::complete`] preserves the case
    /// and returns `Ok`.
    ///
    /// # Errors
    ///
    /// The errors of [`Episode::watch`] and [`Episode::finish`].
    pub fn complete<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        if self.experiment_id.is_none() {
            return Ok(());
        }
        self.watch(seam, files, record)?;
        let abandon = self.section.get("first_failure") != Some(&Value::Null);
        self.finish(seam, files, record, abandon)
    }

    /// # Errors
    ///
    /// [`Failure::Refused`] for a section that holds `case_exit`; the system error of a wait, a
    /// signal or a mark; [`Failure::Interrupted`] from a wait, the judge or a read of `record`;
    /// [`Failure::Unreadable`] for a credited receipt without `manifest_sha256`; the error of the
    /// observer log's read.
    pub fn finish<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon: bool,
    ) -> Result<(), Failure> {
        if self.case.is_none() {
            return Ok(());
        }
        if self.section.contains("case_exit") {
            return Err(Failure::Refused(Text::from(
                "the episode's case has already been ended",
            )));
        }
        let code = self.end_case(files, record, abandon)?;
        self.insert("case_exit", Value::Integer(whole(i64::from(code))));
        if code < 0 && !self.section.contains("custody_unknown") {
            let reason = text!(
                "the lane's supervisor died by signal ",
                whole(-i64::from(code)),
                "; its case group may still hold the devices"
            );
            self.insert("custody_unknown", Value::String(reason));
        }
        unmark(self.marks.started())?;
        if !self.section.contains("custody_unknown") {
            unmark(self.marks.abandoned())?;
        }
        let receipt = self.case_log.as_deref().and_then(receipt_line);
        self.insert(
            "lane_receipt",
            receipt.clone().map_or(Value::Null, Value::String),
        );
        let reading = read_receipt(receipt.as_ref());
        match self.credit(seam, record, code, reading)? {
            Judgment::Rejected => Ok(()),
            Judgment::Settled => self.witness(seam, record),
        }
    }

    fn end_case(
        &mut self,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon_first: bool,
    ) -> Result<i32, Failure> {
        let close = duration(self.close_seconds);
        let effect = self.operator.effect_timeout_seconds();
        let Some(case) = self.case.as_mut() else {
            return Err(Failure::Refused(Text::from("the episode started no case")));
        };
        if abandon_first {
            if case.ended().map_err(system)?.is_none() {
                abandon(case, &self.marks, files, record, effect)?;
            }
        } else {
            let seconds = Seconds::of(field(self.profile, "case_seconds")?)
                .ok_or_else(|| {
                    Failure::Unreadable(Text::from("the profile's case_seconds is no number"))
                })?
                .float()
                .map_err(past)?;
            if let Some(code) = case.wait(record, duration(seconds))? {
                return Ok(code);
            }
            abandon(case, &self.marks, files, record, effect)?;
        }
        if let Some(code) = case.wait(record, close)? {
            return Ok(code);
        }
        let code = case.kill(record)?;
        let reason = "the lane was killed; its case may still hold the devices";
        self.insert("custody_unknown", Value::String(Text::from(reason)));
        Ok(code)
    }

    fn credit<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        code: i32,
        reading: Option<Reading>,
    ) -> Result<Judgment, Failure> {
        let inconclusive = Verdict::Inconclusive;
        if code == i32::from(HELD) || self.section.contains("custody_unknown") {
            self.fail_read(record, inconclusive, "the case left custody held", None)?;
            return Ok(Judgment::Settled);
        }
        let Some(reading) = reading.filter(|reading| reading.credited != Value::Null) else {
            let reason = "the case wrote no readable lane receipt";
            self.fail_read(record, inconclusive, reason, None)?;
            return Ok(Judgment::Settled);
        };
        if !truthy(&reading.credited) {
            record.read()?;
            if reading.failed {
                let reason = "the case's lane receipt is uncredited and its test failed";
                self.section.disprove(Text::from(reason));
            } else if let Some(died) = &reading.died {
                let signal = died.to_string();
                self.section.disprove(text!(
                    "the case's lane receipt is uncredited and its case died by signal ",
                    signal.trim_start_matches('-')
                ));
            } else {
                let first = reading.hardware.get("first_failure");
                let reason = text!(
                    "the case's lane receipt is uncredited with its test passing: ",
                    str_of(first.unwrap_or(&Value::Null))
                );
                self.section.fail(inconclusive, reason, None);
            }
            return Ok(Judgment::Settled);
        }
        let manifest = self.invocation.hardware_manifest;
        let judgment = judge::Judgment {
            top: self.invocation.top,
            hardware_manifest: manifest,
            identity: self.launch_identity.as_ref().unwrap_or(&Value::Null),
            receipt: &reading.data,
            limit: duration(self.invocation.aws_seconds),
            environ: self.invocation.environ,
        };
        let judged = seam.judge(record, &judgment)?;
        record.read()?;
        let defect = match judged {
            Judged::Reasons(reasons) => reasons.into_iter().next(),
            Judged::Unjudged(why) => Some(text!(
                "the case's lane receipt cannot be judged against the hardware manifest ",
                manifest,
                ": ",
                why
            )),
        };
        if let Some(defect) = defect {
            let reason = text!(
                "the hardware judge rejects the case's lane receipt: ",
                defect
            );
            self.section.fail(inconclusive, reason, None);
            return Ok(Judgment::Rejected);
        }
        let Some(digest) = reading.hardware.get("manifest_sha256") else {
            return Err(Failure::Unreadable(Text::from(
                "the credited lane receipt holds no manifest_sha256",
            )));
        };
        let resolved = paths::resolve(manifest).map_err(system)?;
        let mut named = Object::new();
        named.insert("path", Value::String(Text::from_os(resolved.as_os_str())));
        named.insert("sha256", digest.clone());
        self.insert("hardware_manifest", Value::Object(named));
        self.insert("lane_receipt_sha256", string(&hexdigest(&reading.data)));
        let profiles = self.invocation.profiles_sha256;
        self.insert("fis_profiles_sha256", profiles.map_or(Value::Null, string));
        let row = json::text_sorted(self.profile);
        self.insert("profile_sha256", string(&hexdigest(row.as_bytes())));
        Ok(Judgment::Settled)
    }

    fn witness<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        if !self.section.get("first_timeout").is_some_and(truthy) {
            return Ok(());
        }
        let ended = match self.section.get("effect_window") {
            Some(Value::Object(window)) => window.get("end_ordinal").filter(|end| truthy(end)),
            _ => None,
        }
        .cloned();
        let proven = self.section.contains("stop_under_fault")
            || match &ended {
                Some(ended) => self
                    .case_event(seam, record, "restored", ended)?
                    .is_some_and(|event| !event.is_empty()),
                None => false,
            };
        if proven {
            self.insert("release_proof", Value::Bool(true));
            return Ok(());
        }
        let reason =
            "the case observed no restored bytes after the fault ended or proven stop under it";
        self.fail_read(record, Verdict::Inconclusive, reason, None)
    }
}

fn abandon<C: Case>(
    case: &mut C,
    marks: &Marks,
    files: &impl Files,
    record: &mut Record<'_>,
    effect: &Integer,
) -> Result<(), Failure> {
    record.read()?;
    marks.abandon(files)?;
    let effect = duration(whole_float(effect).map_err(past)?);
    if case.wait(record, effect)?.is_none() {
        case.terminate().map_err(system)?;
    }
    Ok(())
}

fn past(_: super::error::Error) -> Failure {
    Failure::Refused(Text::from("a wait's seconds pass the largest float"))
}

fn unmark(mark: &Path) -> Result<(), Failure> {
    match fs::remove_file(mark) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(Failure::System(SystemError::of(&error, &[mark])))
        }
        _ => Ok(()),
    }
}

fn receipt_line(log: &Path) -> Option<Text> {
    let mut lines = BufReader::new(File::open(log).ok()?);
    let mut receipt = None;
    let mut chunk = Vec::new();
    loop {
        chunk.clear();
        if lines.read_until(b'\n', &mut chunk).ok()? == 0 {
            return receipt;
        }
        let decoded = newlines(String::from_utf8_lossy(&chunk).into_owned());
        for line in decoded.split('\n') {
            if let Some(path) = line.strip_prefix(RECEIPT_LINE) {
                receipt = Some(Text::from(path));
            }
        }
    }
}

fn read_receipt(receipt: Option<&Text>) -> Option<Reading> {
    let data = fs::read(receipt.filter(|receipt| !receipt.is_empty())?.to_os()?).ok()?;
    let Value::Object(document) = json::parse(std::str::from_utf8(&data).ok()?).ok()? else {
        return None;
    };
    let Some(Value::Object(hardware)) = document.get("hardware") else {
        return None;
    };
    let credited = hardware.get("credited")?.clone();
    let cases = match hardware.get("cases").filter(|cases| truthy(cases)) {
        Some(cases) => iterated(cases)?,
        None => Default::default(),
    };
    let prefix = Text::from(FAILED_LINE);
    let mut failed = false;
    'cases: for entry in cases.iter() {
        let Value::Object(entry) = entry else {
            return None;
        };
        let Some(summary) = entry.get("summary").filter(|summary| truthy(summary)) else {
            continue;
        };
        for line in iterated(summary)?.iter() {
            let Value::String(line) = line else {
                return None;
            };
            if line.starts_with(&prefix) {
                failed = true;
                break 'cases;
            }
        }
    }
    let zero = Integer::from(0u64);
    let mut died = None;
    for entry in cases.iter() {
        let Value::Object(entry) = entry else {
            return None;
        };
        if let Some(Value::Integer(exit)) = entry.get("exit")
            && *exit < zero
        {
            died = Some(exit.clone());
            break;
        }
    }
    let hardware = hardware.clone();
    Some(Reading {
        data,
        hardware,
        credited,
        failed,
        died,
    })
}

fn whole(number: i64) -> Integer {
    Integer::from_digits(number < 0, &number.unsigned_abs().to_string())
        .expect("an i64 has fewer digits than an integer holds")
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn system(error: io::Error) -> Failure {
    Failure::System(SystemError::of(&error, &[]))
}

#[cfg(test)]
#[path = "finish_tests.rs"]
mod tests;
