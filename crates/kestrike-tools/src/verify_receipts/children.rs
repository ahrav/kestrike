//! The aggregate's bounded children are starts of this tool's own image under one of two
//! internal words: [`READ`] reads one lane artifact and [`JUDGE`] judges one lane again. Each
//! child bounds its own address space, prints one document of [`child_document`] and exits.
//! [`Started`] starts a child through [`Starts`], under the limit the aggregate gives it, and
//! reads the document with [`child_value`].
//!
//! A judging child rereads the lane's `receipt.json`. It runs judges only if the receipt's
//! digest matches the digest of the receipt the aggregate read and the receipt passes
//! [`receipt_shape_gap`], so the child judges the same receipt the aggregate read.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use super::aggregate::Children;
use super::barrier::callers_gaps;
use super::contained::{child_document, child_value, ran_past, returned_more};
use super::credit::Refused;
use super::evidence::named;
use super::fault::Fault;
use super::ingest::{Reading, ingest};
use super::rejudge::{Expectation, LaneJudges, recredit};
use super::shapes::{Expected, receipt_shape_gap};
use super::shared::{Crash, read_json};
use super::starts::{Limit, SLACK, Starts};
use crate::json::{self, Object, Text, Value};
use crate::text::text;
use crate::tools::verify_receipts_child::NAME as CHILD_TOOL;
use crate::{python, selector};

/// The internal word of the child that reads one artifact: `read-artifact <evidence>
/// <revision> <selected> <judge>`, the last two the words of [`Reading::words`].
pub const READ: &str = "read-artifact";

/// The internal word of the child that judges one lane again: `judge-lane <evidence>
/// <revision> <run> <attempt> <digest>`.
pub const JUDGE: &str = "judge-lane";

/// The address space a child may map beyond what it holds at its start.
const REJUDGE_BYTES: u64 = 4 << 30;

/// The exit of a child whose document could not be written.
const STREAM_FAILED: u8 = 120;

/// `receipt_digest` is the SHA-256 of `receipt` written with sorted names, the form in which a
/// judging child and the aggregate compare the receipt they hold.
fn receipt_digest(receipt: &Value) -> String {
    python::hexdigest(json::text_sorted(receipt).as_bytes())
}

/// The aggregate's children as starts of this tool, for one expected revision, run and attempt.
#[derive(Debug)]
pub struct Started<'a> {
    starts: &'a Starts,
    began: Instant,
    revision: &'a Text,
    run: &'a Text,
    attempt: &'a Text,
}

impl<'a> Started<'a> {
    /// `new` takes the starts of the tool's image and the expected revision, run and attempt,
    /// each a text, and reads its clock from the call on.
    ///
    /// # Errors
    ///
    /// `new` returns a `TypeError` fault for an expected member that is no text.
    pub fn new(starts: &'a Starts, expected: Expected<'a>) -> Result<Self, Fault> {
        let text = |value: &'a Value| match value {
            Value::String(text) => Ok(text),
            other => Err(Fault::new(
                "TypeError",
                format!(
                    "the expected run names a {}, no text",
                    python::type_name(other)
                ),
            )),
        };
        Ok(Self {
            starts,
            began: Instant::now(),
            revision: text(expected.revision)?,
            run: text(expected.run)?,
            attempt: text(expected.attempt)?,
        })
    }

    /// `started` starts the tool with `words` under `limit` and returns the value of the
    /// document it prints.
    fn started(&self, what: &Text, words: &[&Text], limit: Limit) -> Result<Value, Crash> {
        let words = words
            .iter()
            .map(|word| word.to_os())
            .collect::<Option<Vec<OsString>>>()
            .ok_or_else(|| Crash::new(text!(what, " names a word that is no argument")))?;
        match self.starts.run(CHILD_TOOL, &words, limit, &[]) {
            Ok(ended) => child_value(what, ended.code(), ended.stdout()),
            Err(crash) => Err(stopped(what, limit, &crash)),
        }
    }
}

/// `stopped` is the crash of a child whose start returned `crash`: [`ran_past`] for a start
/// stopped at the limit's seconds, whether its supervisor then ended at the close of its standard
/// input or at the SIGKILL, [`returned_more`] for one stopped at the limit's bytes, and
/// otherwise `<what> returned no result: <crash>`.
fn stopped(what: &Text, limit: Limit, crash: &Crash) -> Crash {
    let sentence = crash.sentence();
    let ends = |tail: String| sentence.ends_with(&Text::from(tail));
    let (seconds, bytes) = (limit.seconds(), limit.bytes());
    let late = Text::from(format!(
        " ran past its {seconds} s and its supervisor past {} s more; its supervisor ended at ",
        SLACK.as_secs()
    ));
    if ends(format!(
        " was stopped: the limit of {seconds} seconds passed"
    )) || sentence.contains(&late)
    {
        return ran_past(what, limit);
    }
    if ends(format!(
        " was stopped: standard output passed {bytes} bytes"
    )) || ends(format!(
        " has no end: its supervisor passed on more than {bytes} bytes"
    )) {
        return returned_more(what, limit);
    }
    Crash::new(text!(what, " returned no result: ", sentence))
}

fn name_of(evidence: &Path) -> Text {
    Text::from_os(evidence.file_name().unwrap_or_default())
}

impl Children for Started<'_> {
    fn elapsed(&mut self) -> Duration {
        self.began.elapsed()
    }

    fn read(&mut self, evidence: &Path, reading: Reading, limit: Limit) -> Result<Value, Crash> {
        let what = text!("reading ", name_of(evidence));
        let path = Text::from_os(evidence.as_os_str());
        let [selected, judge] = reading.words().map(Text::from);
        let words = [&Text::from(READ), &path, self.revision, &selected, &judge];
        self.started(&what, &words, limit)
    }

    fn judge(&mut self, receipt: &Object, evidence: &Path, limit: Limit) -> Result<Value, Crash> {
        let what = text!("judging ", name_of(evidence));
        let path = Text::from_os(evidence.as_os_str());
        let digest = Text::from(receipt_digest(&Value::Object(receipt.clone())));
        let words = [
            &Text::from(JUDGE),
            &path,
            self.revision,
            self.run,
            self.attempt,
            &digest,
        ];
        self.started(&what, &words, limit)
    }
}

/// `bound_address_space` sets the soft limit of this process's address space to the pages it
/// maps now and [`REJUDGE_BYTES`] more, or to the hard limit where that is lower.
fn bound_address_space() -> io::Result<()> {
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    let statm = fs::read_to_string("/proc/self/statm")?;
    let pages: u64 = statm
        .split(' ')
        .next()
        .and_then(|pages| pages.parse().ok())
        .ok_or_else(|| invalid("/proc/self/statm names no page count"))?;
    // SAFETY: `sysconf` reads its integer argument and touches no memory.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page = u64::try_from(page).map_err(|_| io::Error::last_os_error())?;
    let wanted = pages
        .checked_mul(page)
        .and_then(|mapped| mapped.checked_add(REJUDGE_BYTES))
        .ok_or_else(|| invalid("the address space bound passes the integer range"))?;
    let mut limit = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `&raw mut limit` supplies writable storage for one `rlimit64` throughout the call.
    if unsafe { libc::getrlimit64(libc::RLIMIT_AS, &raw mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    limit.rlim_cur = wanted.min(limit.rlim_max);
    // SAFETY: `&raw const limit` supplies one initialized `rlimit64` throughout the call.
    if unsafe { libc::setrlimit64(libc::RLIMIT_AS, &raw const limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn rows(refusals: &[Refused]) -> Value {
    Value::Array(refusals.iter().map(Refused::row).collect())
}

/// `judged` is the result of the child that `words` name: the artifact's document for
/// [`READ`], and the lane's refusals as a list of rows for [`JUDGE`].
///
/// # Errors
///
/// For [`JUDGE`], `judged` returns a `Crash` fault before any judge runs if the read of
/// `receipt.json`, the digest check or the shape check fails. The shape check's fault holds the
/// message returned by [`receipt_shape_gap`].
fn judged(
    top: &Path,
    words: &[OsString],
    starts: &Starts,
    judges: &dyn LaneJudges,
) -> Result<Value, Fault> {
    let texts: Vec<Text> = words.iter().map(|word| Text::from_os(word)).collect();
    let word = texts.first().and_then(Text::to_str).unwrap_or_default();
    let takes = |count: usize| {
        if texts.len() == count {
            return Ok(());
        }
        let reason = format!("the word {word} takes {} words more", count - 1);
        Err(Fault::new("ValueError", reason))
    };
    let evidence = words.get(1).map(Path::new).unwrap_or(Path::new(""));
    if word == READ {
        takes(5)?;
        let [selected, judge] = [&texts[3], &texts[4]].map(|word| word.to_str());
        let reading = selected
            .zip(judge)
            .and_then(|(selected, judge)| Reading::of(selected, judge))
            .ok_or_else(|| {
                let reason = format!("the word {word} names no reading of an artifact");
                Fault::new("ValueError", reason)
            })?;
        let callers = |names: &[Text]| callers_gaps(starts, evidence, names);
        return ingest(top, evidence, &texts[2], reading, &callers);
    }
    takes(6)?;
    let saved = read_json(&named(evidence, "receipt.json"))?;
    if texts[5] != receipt_digest(&saved).as_str() {
        return Err(Fault::new(
            "Crash",
            "receipt.json holds another receipt than the aggregate read",
        ));
    }
    if let Some(gap) = receipt_shape_gap(&saved) {
        return Err(Fault::new("Crash", gap));
    }
    let Value::Object(saved) = saved else {
        unreachable!("`receipt_shape_gap` passes an object alone");
    };
    let inventory = read_json(&top.join(selector::INVENTORY))?;
    let expected = Expectation {
        top,
        inventory: &inventory,
        revision: &texts[2],
        run: &texts[3],
        attempt: &texts[4],
    };
    Ok(rows(&recredit(judges, &expected, &saved, evidence)?))
}

/// `is_child` holds where the first of `words` is [`READ`] or [`JUDGE`], the words of the
/// aggregate's children, which stand outside the tool's five commands and their options.
pub fn is_child(words: &[OsString]) -> bool {
    words
        .first()
        .is_some_and(|word| word == READ || word == JUDGE)
}

/// `serve_child` runs the child that `words` name for the checkout at `top` and writes its one
/// document and a line feed on `out`. `starts` starts the tools a judgment calls and `judges`
/// supplies the lane's judges. The child bounds its address space ahead of its judgment.
///
/// `serve_child` returns 0 behind a result, 1 behind a fault, which the document carries, and
/// 120 where the write of the document fails.
pub fn serve_child(
    top: &Path,
    words: &[OsString],
    starts: &Starts,
    judges: &dyn LaneJudges,
    out: &mut dyn Write,
) -> u8 {
    let result = bound_address_space()
        .map_err(|error| {
            let reason = format!("the address space cannot be bounded: {error}");
            Fault::new("OSError", reason)
        })
        .and_then(|()| judged(top, words, starts, judges));
    let code = u8::from(result.is_err());
    let line = json::line(&child_document(result)) + "\n";
    match out.write_all(line.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => code,
        Err(_) => STREAM_FAILED,
    }
}

#[cfg(test)]
#[path = "children_tests.rs"]
mod tests;
