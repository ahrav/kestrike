//! [`Episode::finish`] ends the case and judges the lane receipt. [`Episode::complete`] runs the
//! watch and then [`Episode::finish`].
//!
//! The last `receipt: ` line in the case log names the receipt file. The scan and `read_receipt`
//! each open their file through the crate's opener, `ownership::open_regular`, which waits for
//! no writer of a FIFO and gives a file only where its descriptor names a regular file, so a
//! FIFO in the log's place holds no scan and names no receipt. The scan reads within
//! [`CASE_LOG_BYTES`], and a longer log names no receipt. A receipt's path
//! that names a FIFO, a device or a directory yields no readable receipt, as a missing file does,
//! so the lane takes no credit, and the open of a FIFO returns without waiting for a writer. The
//! read stops at the host module's budget of a receipt, and a longer file is no readable receipt:
//! the lane writes the receipt with the run's authority, and the budget guards the controller's
//! memory. The scan of the log keeps one line at a time, and of it no more than the prefix
//! `receipt: `, [`RECEIPT_PATH_BYTES`] bytes of path and one byte more. Invalid UTF-8
//! sequences, including surrogate encodings, make the receipt unreadable. The JSON reader refuses
//! a leading byte order mark, so a receipt that starts with one is unreadable. Under `O_NONBLOCK`
//! the open fails at once for a file under another process's write lease, and that file yields no
//! readable receipt.
//!
//! An uncredited receipt gives a verdict only as the receipt of this launch: ahead of every
//! verdict from it, [`other_launch`] holds its `profile`, `role`, `episode` and `revision` to the
//! launch's identity, and a receipt that names another is inconclusive and disproves nothing. A
//! receipt that records the launch's first three names and no `revision`, as a role saves it
//! where it ends ahead of its read of the host's facts, is inconclusive too, and its reason
//! carries the receipt's own first failure. That reason goes to the section through `fail` of
//! the section, which keeps a failure that stands, of whatever verdict. A
//! credited receipt goes to the judge, which compares the four itself.
//!
//! A failed summary line of an uncredited receipt of this launch disproves wherever the lane
//! stored it: in an entry's `summary`, or in its `transcripts`, where the lane keeps what it
//! read of one transcript of a case whose other transcript it could not read, so one unread
//! stream hides no failed test on the other.
//! A negative exit of such a receipt disproves where no kill that the lane stored stands
//! beside it; `killed_as_declared` holds the older rule, that every negative exit disproves,
//! with the input on which it is not kept. No such receipt proves a pass or takes credit.
//!
//! A credited receipt is judged against the hardware manifest under one name. The finish
//! resolves the path the invocation gives once, ahead of the judgment, and strictly, through
//! [`bound`]: the kernel looks up the path's pure spelling, every name of it; the seam resolves
//! the path only where that lookup finds an entry; and the entry at the resolved path is held
//! to the one the lookup found, by device and inode. The judge reads the manifest at the
//! resolved path, and a credited section records that path beside the digest the receipt
//! holds, which the judge held to the bytes it read there. A link on the given path that moves
//! behind the resolution changes neither the file judged nor the path recorded.
//!
//! A path that does not resolve gives no credit and no error of the finish: one with an absent
//! name, a link that loops or a name the system cannot traverse, one whose resolution fails,
//! and one whose resolved path names another entry than the lookup found. The judge is not
//! asked and the proof is withheld. The refusal, that the receipt cannot be judged against the
//! manifest, with the path as given and the lookup's error or the resolved path that differs,
//! goes to the section through `fail` of the section: it sets the inconclusive verdict and the
//! first failure only where no failure stands, and a failure that stands keeps its place. The
//! proof is withheld either way.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use super::bound::{Unbound, bound};
use super::deadline::duration;
use super::episode::{Episode, field};
use super::failure::{Failure, SystemError};
use super::judge::{self, Judged};
use super::marks::Marks;
use super::run::remove_mark;
use super::seam::{Case, Seam};
use super::seconds::{Seconds, whole_float};
use super::section::Verdict;
use super::whole::pure;
use crate::fixtures::close;
use crate::hardware_host::RECEIPT_BYTES;
use crate::hardware_lane::HELD;
use crate::host_stop::{Files, Record};
use crate::json::{self, Integer, Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::python::{equal, hexdigest, repr, str_of, truthy};
use crate::text::{Text, text};

const RECEIPT_LINE: &str = "receipt: ";

const FAILED_LINE: &str = "test result: FAILED";

/// The members of a receipt's section that name its launch, in the order of the judge's reasons:
/// `NAMED` of `hardware_lane/judge.rs`, which that module keeps to itself.
const NAMED: [&str; 4] = ["profile", "role", "episode", "revision"];

struct Reading {
    /// `lane_receipt_sha256` and the judge's input both come from these bytes.
    data: Vec<u8>,
    /// The section's [`NAMED`] members in that order, null for one the section lacks.
    names: [Value; 4],
    credited: bool,
    /// A summary line of a failed test stands in an entry: in its `summary`, or under a stream
    /// of its `transcripts`, where the lane stores what it read of one transcript of a case
    /// whose other transcript it could not read.
    failed: bool,
    /// An entry holds `exit` and no `summary`. The lane records a case's exit, then appends its
    /// exit event and records it as `end`, then reads the two transcripts for the summary. So
    /// such an entry is of a case whose transcript the lane could not read, or whose exit event
    /// it could not append, which ends the case ahead of that read: no summary says whether
    /// that case's test passed, also where the entry's `transcripts` holds a passing line of
    /// the one stream the lane read, and the reason of a kill the lane stored for such a case
    /// says that the result was not read.
    unread: bool,
    /// The receipt holds an entry, and every entry holds a summary with a line: the one
    /// receipt with no failed line that is called a passing test. A summary line alone says
    /// how a case's test ended, so an entry with none, whatever else it holds, and a receipt
    /// with no entry show no pass. Whether a line is a passing one is not read here.
    passed: bool,
    /// An entry holds an exit of `-SIGKILL` beside a kill the lane stored for its case, by
    /// [`killed_as_declared`]: the receipt's evidence of the lane's kill, and none of whose
    /// signal ended the case.
    killed: bool,
    /// The first negative `exit` among the entries that stands beside no such stored kill: a
    /// death by a signal that disproves. An exit of `-SIGKILL` beside a stored kill is a death
    /// by a signal as well, which the reason states and which disproves nothing, as
    /// [`killed_as_declared`] states.
    died: Option<Integer>,
    first_failure: Option<Value>,
    manifest_sha256: Option<Value>,
}

enum Proof {
    Due,
    Withheld,
}

impl<C: Case> Episode<'_, C> {
    /// For an episode without an acknowledged experiment, [`Episode::complete`] preserves the case
    /// and returns `Ok`.
    ///
    /// # Errors
    ///
    /// `complete` returns [`Failure::Refused`] before calling [`Episode::watch`] or
    /// [`Episode::finish`] once [`Episode::cleanup`] has started. `complete` propagates errors
    /// from [`Episode::watch`] and [`Episode::finish`].
    pub fn complete<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        self.uncleaned()?;
        if self.section.contains("case_exit") {
            return Err(ended_already());
        }
        if self.experiment_id.is_none() {
            return Ok(());
        }
        self.watch(seam, files, record)?;
        let abandon_first = self.section.get("first_failure") != Some(&Value::Null);
        self.finish(seam, files, record, abandon_first)
    }

    /// # Errors
    ///
    /// `finish` returns [`Failure::Refused`] before any wait once [`Episode::cleanup`] has
    /// started.
    /// [`Failure::Refused`] for a section that holds `case_exit`; the system error of a wait, a
    /// signal or a mark; [`Failure::Interrupted`] from a wait, the judge or a read of `record`;
    /// [`Failure::Unreadable`] for a credited receipt without `manifest_sha256` or for a
    /// `case_seconds` that is not a number; [`Failure::Overflow`] for a `case_seconds` or an effect
    /// timeout whose whole seconds pass the largest float, returned before the wait it bounds;
    /// the error of the observer log's read.
    pub fn finish<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon_first: bool,
    ) -> Result<(), Failure> {
        self.uncleaned()?;
        self.finish_unguarded(seam, files, record, abandon_first)
    }

    /// Cleanup uses `finish_unguarded` to end the case and judge the lane receipt.
    pub(super) fn finish_unguarded<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon_first: bool,
    ) -> Result<(), Failure> {
        self.finish_closing(seam, files, record, abandon_first, close)
    }

    /// [`Episode::finish`] with `close` as the close of the case's log and of the lane receipt.
    fn finish_closing<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon_first: bool,
        close: impl Fn(File) -> io::Result<()>,
    ) -> Result<(), Failure> {
        let Some(code) = self.end_case(files, record, abandon_first)? else {
            return Ok(());
        };
        self.insert("case_exit", Value::Integer(whole(i64::from(code))));
        if code < 0 && !self.section.contains("custody_unknown") {
            let reason = text!(
                "the lane's supervisor died by signal ",
                whole(-i64::from(code)),
                "; its case group may still hold the devices"
            );
            self.insert("custody_unknown", Value::String(reason));
        }
        remove_mark(self.marks.started())?;
        if !self.section.contains("custody_unknown") {
            remove_mark(self.marks.abandoned())?;
        }
        let receipt = self
            .case_log
            .as_deref()
            .and_then(|log| receipt_line(log, &close));
        self.insert(
            "lane_receipt",
            receipt.clone().map_or(Value::Null, Value::String),
        );
        let reading = read_receipt(receipt.as_ref(), &close);
        match self.credit(seam, record, code, reading)? {
            Proof::Withheld => Ok(()),
            Proof::Due => self.witness(seam, record),
        }
    }

    fn end_case(
        &mut self,
        files: &impl Files,
        record: &mut Record<'_>,
        abandon_first: bool,
    ) -> Result<Option<i32>, Failure> {
        let close = case_bound(self.close_seconds);
        let effect = self.operator.effect_timeout_seconds();
        let Some(case) = self.case.as_mut() else {
            return Ok(None);
        };
        if self.section.contains("case_exit") {
            return Err(ended_already());
        }
        if abandon_first {
            if case.ended().map_err(system)?.is_none() {
                abandon(case, &self.marks, files, record, effect)?;
            }
        } else {
            let bound = match field(self.profile, "case_seconds")? {
                Value::Null => Duration::MAX,
                seconds => case_bound(
                    Seconds::of(seconds)
                        .ok_or_else(|| {
                            Failure::Unreadable(Text::from(
                                "the profile's case_seconds is no number",
                            ))
                        })?
                        .float()
                        .map_err(past)?,
                ),
            };
            if let Some(code) = case.wait(record, bound)? {
                return Ok(Some(code));
            }
            abandon(case, &self.marks, files, record, effect)?;
        }
        if let Some(code) = case.wait(record, close)? {
            return Ok(Some(code));
        }
        let code = case.kill(record)?;
        let reason = "the lane was killed; its case may still hold the devices";
        self.insert("custody_unknown", Value::String(Text::from(reason)));
        Ok(Some(code))
    }

    fn credit<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        code: i32,
        reading: Option<Reading>,
    ) -> Result<Proof, Failure> {
        let inconclusive = Verdict::Inconclusive;
        if code == i32::from(HELD) || self.section.contains("custody_unknown") {
            self.fail(
                record,
                inconclusive,
                Text::from("the case left custody held"),
                None,
            )?;
            return Ok(Proof::Due);
        }
        let Some(reading) = reading else {
            let reason = "the case wrote no readable lane receipt";
            self.fail(record, inconclusive, Text::from(reason), None)?;
            return Ok(Proof::Due);
        };
        if !reading.credited {
            if let Some((name, other)) = other_launch(&reading.names, self.launch_identity.as_ref())
            {
                // The lane writes `revision` behind its read of the host's facts. A role that ends
                // ahead of that read saves a receipt with the launch's three other names, no
                // revision and its fault as the first failure, so the reason carries that
                // failure. A receipt that names another launch keeps its sentence alone: its
                // failure is another run's.
                //
                // This reason goes to the section through `Episode::fail`, which keeps a failure
                // that stands, of whatever verdict. The lane's own role stores its revision
                // ahead of its readiness, so a whole run over it has recorded a failure ahead
                // of this finish where the role ends so early: the readiness window's, or the
                // run's own interruption or fault. The section keeps that failure and names
                // the receipt under `lane_receipt`, in which the role's own failure is read.
                // Another lane program that `--lane` names can ready and then save such a
                // receipt; the finish then runs with no failure standing, and the reason is
                // the section's first failure.
                let unrevised = name == "revision" && reading.names[3] == Value::Null;
                let own = reading.first_failure.as_ref();
                let reason = match own.filter(|first| unrevised && truthy(first)) {
                    Some(first) => text!(other, "; the receipt's first failure: ", str_of(first)),
                    None => other,
                };
                self.fail(record, inconclusive, reason, None)?;
                return Ok(Proof::Due);
            }
            if reading.failed {
                let reason = "the case's lane receipt is uncredited and its test failed";
                self.disprove(record, Text::from(reason))?;
            } else if let Some(died) = &reading.died {
                let signal = died.to_string();
                let reason = text!(
                    "the case's lane receipt is uncredited and its case died by signal ",
                    signal.trim_start_matches('-')
                );
                self.disprove(record, reason)?;
            } else {
                let first = reading.first_failure.as_ref();
                // The death and what the lane stored of its kill stand apart: the first in the
                // older words of a death by a signal, the second as the receipt's evidence of a
                // kill at the role's declared point. Neither says whose signal ended the case.
                let result = if reading.killed {
                    let unread = match reading.unread {
                        true => " and its test's result was not read",
                        false => "",
                    };
                    text!(
                        "and its case died by signal ",
                        libc::SIGKILL,
                        "; the lane stored a kill of that case at its declared point",
                        unread,
                        ": "
                    )
                } else if reading.passed {
                    Text::from("with its test passing: ")
                } else {
                    Text::from("and its test's result was not read: ")
                };
                let reason = text!(
                    "the case's lane receipt is uncredited ",
                    result,
                    str_of(first.unwrap_or(&Value::Null))
                );
                self.fail(record, inconclusive, reason, None)?;
            }
            return Ok(Proof::Due);
        }
        let manifest = self.invocation.hardware_manifest;
        let unjudged = |why: Text| {
            text!(
                "the case's lane receipt cannot be judged against the hardware manifest ",
                manifest,
                ": ",
                why
            )
        };
        // One resolution of the manifest's path serves the judgment and the record: the judge
        // reads the manifest at the resolved path, and the section names that path beside the
        // digest the judge held to the file there. `bound` looks the path up in the kernel as
        // spelled, every name of it, ahead of the resolution, and holds the entry at the
        // resolved path to the device and the inode that lookup found. A path the system
        // cannot traverse, or one whose resolved name is another entry, so resolves to no
        // file, and the receipt is then one that cannot be judged.
        let spelled = pure(manifest);
        let identity =
            |path: &Path| fs::metadata(path).map(|found| ((found.dev(), found.ino()), ()));
        let resolved = bound(&spelled, identity, |path| seam.resolve(path));
        record.read()?;
        let resolved = match resolved {
            Ok((resolved, ())) => resolved,
            Err(unbound) => {
                let why = match unbound {
                    Unbound::Unresolved(error) => Text::from(error.to_string()),
                    Unbound::Unseen(resolved, error) => text!(
                        "the resolved path ",
                        resolved.as_path(),
                        " cannot be looked up: ",
                        error.to_string()
                    ),
                    Unbound::Another(resolved) => text!(
                        "the resolved path ",
                        resolved.as_path(),
                        " names another file than the path as given"
                    ),
                };
                return self.rejected(record, unjudged(why));
            }
        };
        let judgment = judge::Judgment {
            top: self.invocation.top,
            hardware_manifest: &resolved,
            identity: self.launch_identity.as_ref().unwrap_or(&Value::Null),
            receipt: &reading.data,
        };
        let judged = seam.judge(record, &judgment)?;
        record.read()?;
        let defect = match judged {
            Judged::Reasons(reasons) => reasons.into_iter().next(),
            Judged::Unjudged(why) => Some(unjudged(why)),
        };
        if let Some(defect) = defect {
            return self.rejected(record, defect);
        }
        let Some(digest) = reading.manifest_sha256 else {
            return Err(Failure::Unreadable(Text::from(
                "the credited lane receipt holds no manifest_sha256",
            )));
        };
        let mut named = Object::new();
        named.insert("path", Value::String(Text::from_os(resolved.as_os_str())));
        named.insert("sha256", digest);
        self.insert("hardware_manifest", Value::Object(named));
        self.insert("lane_receipt_sha256", string(&hexdigest(&reading.data)));
        let profiles = self.invocation.profiles_sha256;
        self.insert("fis_profiles_sha256", profiles.map_or(Value::Null, string));
        let row = json::text_sorted(self.profile);
        self.insert("profile_sha256", string(&hexdigest(row.as_bytes())));
        Ok(Proof::Due)
    }

    fn witness<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
    ) -> Result<(), Failure> {
        if !self.section.get("first_timeout").is_some_and(truthy) {
            record.read()?;
            return Ok(());
        }
        let ended = match self.section.get("effect_window") {
            Some(Value::Object(window)) => window.get("end_ordinal").filter(|end| truthy(end)),
            _ => None,
        }
        .cloned();
        let proven = self.section.contains("stop_under_fault")
            || match &ended {
                Some(ended) => self.case_event(seam, record, "restored", ended)?.is_some(),
                None => false,
            };
        if proven {
            record.read()?;
            self.insert("release_proof", Value::Bool(true));
            return Ok(());
        }
        let reason =
            "the case observed no restored bytes after the fault ended or proven stop under it";
        self.fail(record, Verdict::Inconclusive, Text::from(reason), None)
    }

    fn disprove(&mut self, record: &mut Record<'_>, reason: Text) -> Result<(), Failure> {
        record.read()?;
        self.section.disprove(reason);
        Ok(())
    }

    /// Withholds the proof for `defect`, for which the hardware judge rejects the case's lane
    /// receipt. The refusal goes to the section through [`Episode::fail`]: it sets the
    /// inconclusive verdict and the first failure only where no failure stands.
    fn rejected(&mut self, record: &mut Record<'_>, defect: Text) -> Result<Proof, Failure> {
        let reason = text!(
            "the hardware judge rejects the case's lane receipt: ",
            defect
        );
        self.fail(record, Verdict::Inconclusive, reason, None)?;
        Ok(Proof::Withheld)
    }
}

pub(super) fn ended_already() -> Failure {
    Failure::Refused(Text::from("the episode's case has already been ended"))
}

fn case_bound(seconds: f64) -> Duration {
    // A `nan` bound never compares as elapsed, so the wait is open-ended.
    if seconds.is_nan() {
        Duration::MAX
    } else {
        duration(seconds)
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
    marks.abandon(files, record)?;
    let effect = duration(whole_float(effect).map_err(past)?);
    if case.wait(record, effect)?.is_none() {
        case.terminate().map_err(system)?;
    }
    Ok(())
}

fn past(_: super::error::Error) -> Failure {
    Failure::Overflow(Text::from("a wait's seconds pass the largest float"))
}

/// The most bytes of a case log that the scan for its receipt line reads. The case log is the
/// lane's own two streams for one role: its verdict line, its `receipt: ` line and a custody
/// line for each group it holds. The verdict line carries the role's first failure, a text the
/// receipt holds as well, and the receipt is read within [`RECEIPT_BYTES`], so a log within the
/// same number holds every verdict line of a receipt the controller reads. The number is a
/// guard of the scan's time and no model of a run.
///
/// A log past the budget names no receipt, whatever its lines hold, so its case ends by
/// `the case wrote no readable lane receipt`, the controller's one sentence for a case with no
/// reading: a case log that does not open or is no regular file, one with no receipt line,
/// one longer than this budget, and a receipt that cannot be read.
const CASE_LOG_BYTES: usize = RECEIPT_BYTES;

/// The text behind the last receipt line of the log at `log`. The log is opened through
/// [`opened`], without a wait for a FIFO's writer and only as a regular file, and scanned through a
/// read that stops one byte past [`CASE_LOG_BYTES`]: a scan that took that byte read a log past
/// its budget, of which no prefix is read as the log, and gives none. `close` takes
/// the log's file once the scan has ended; a failed open, an entry that is no regular file, a
/// failed scan or a failed close gives none.
fn receipt_line(log: &Path, close: impl FnOnce(File) -> io::Result<()>) -> Option<Text> {
    let file = opened(log).ok()?;
    let past = u64::try_from(CASE_LOG_BYTES)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut log = BufReader::new(file.take(past));
    let mut line = Vec::new();
    let scanned = last_receipt(&mut log, &mut line);
    let log = log.into_inner();
    let within = log.limit() > 0;
    close(log.into_inner()).ok()?;
    scanned.ok()?.filter(|_| within)
}

/// The most bytes of a receipt's path behind [`RECEIPT_LINE`] that the scan takes as a path. Of
/// a line the scan keeps the prefix, that many bytes of path and one byte more, as
/// [`last_receipt`] states. The kernel takes a path of at most 4,095 bytes: its `PATH_MAX` of
/// 4,096 counts the path's terminating byte. So the constant admits one byte more than the
/// kernel takes. One limit stands with it: [`read_receipt`] opens a path's pure form, which can
/// be shorter than the printed path, and the scan takes no printed path that is longer, even
/// where its pure form would be short enough for the kernel. The lane prints no such path.
const RECEIPT_PATH_BYTES: usize = 4096;

/// A line ends at `\n` or `\r`, and `line` holds the bytes of one line at a time, at most one
/// byte more than [`RECEIPT_LINE`] and [`RECEIPT_PATH_BYTES`] bytes of path: the scan's memory
/// does not follow a line's length. A receipt line whose path is longer names no receipt, and is
/// the log's last receipt line where it stands last.
fn last_receipt(mut log: impl BufRead, line: &mut Vec<u8>) -> io::Result<Option<Text>> {
    line.clear();
    let kept = RECEIPT_LINE.len() + RECEIPT_PATH_BYTES + 1;
    let mut receipt = None;
    loop {
        let filled = match log.fill_buf() {
            Ok(filled) => filled,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let ended = filled.is_empty();
        let cut = filled.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
        let taken = cut.unwrap_or(filled.len());
        let room = kept.saturating_sub(line.len());
        line.extend_from_slice(&filled[..taken.min(room)]);
        log.consume(cut.map_or(taken, |cut| cut + 1));
        if cut.is_some() || ended {
            if let Some(path) = line.strip_prefix(RECEIPT_LINE.as_bytes()) {
                let named = path.len() <= RECEIPT_PATH_BYTES;
                receipt = named.then(|| Text::from(String::from_utf8_lossy(path).into_owned()));
            }
            line.clear();
        }
        if ended {
            return Ok(receipt);
        }
    }
}

/// The reading of the lane receipt that `receipt` names. `close` takes the receipt's file once its
/// bytes are read; an open, read, or close error or a nonregular file yields `None`. Invalid
/// UTF-8, malformed JSON, a member that an object of the receipt holds twice, or a missing or
/// null `hardware.credited` also yields `None`: the lane writes no member twice, and of two
/// values of one member the reader could hold the entry to one alone. So does
/// an entry of `cases` that the lane does not write, which is read in every entry ahead of the
/// scans for a failed test and for a death by a signal: one that is no object, one whose
/// `summary` stands and is no array, one whose `exit` stands and is neither null nor an integer
/// from -64, the negative of the kernel's last signal, to 255, one that holds an `end` and no
/// `exit`, and one whose exit event `end` holds a `status` that is not the entry's `exit`. An
/// `end` that is no object, or that holds no `status`, is held to nothing more. The entries of
/// a case the lane ended early read: one with no `exit` and no `end`, one with an `exit` and no
/// `end`, as an append of the exit event that ended with an error leaves it, but for the
/// unlock or the close that failed behind the event's whole line, for which the lane stores
/// the event, one with a null `end`, as a role with
/// no observer log writes it, and one with a null `exit` beside a null `status`. A summary of
/// no line is an array and reads, apart from an entry with no `summary`. The scan for a failed
/// test still ends at the first failed summary line, so a
/// summary line that is no text makes the receipt unreadable only ahead of that line. An
/// entry's `transcripts`, which the lane stores of a case it read by half, is held to the
/// lane's form in every entry as well: an object whose members are `stdout` and `stderr`
/// alone, each a null or an array of texts, in a receipt that claims no credit. The lane
/// stores the member only in an entry of a role it fails, so a receipt that claims credit and
/// holds it is unreadable.
fn read_receipt(
    receipt: Option<&Text>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Option<Reading> {
    let named = receipt.filter(|receipt| !receipt.is_empty())?.to_os()?;
    let data = regular_closed(&pure(Path::new(&named)), close).ok()?;
    let text = std::str::from_utf8(&data).ok()?;
    let Value::Object(mut document) = json::parse_unique(text).ok()? else {
        return None;
    };
    let Some(Value::Object(mut hardware)) = document.remove("hardware") else {
        return None;
    };
    let credited = truthy(
        hardware
            .get("credited")
            .filter(|flag| **flag != Value::Null)?,
    );
    let cases: &[Value] = match hardware.get("cases").filter(|cases| truthy(cases)) {
        Some(Value::Array(cases)) => cases,
        Some(_) => return None,
        None => &[],
    };
    // The lane writes a summary as an array of lines, an exit as null, an exit code or the
    // negative of one of the kernel's 64 signals, an exit event only behind the entry's exit,
    // and that event's status from the exit. An entry that says otherwise shows no failed test
    // and no death, so the receipt is unreadable.
    let (lowest, highest) = (whole(-64), whole(255));
    for entry in cases {
        let Value::Object(entry) = entry else {
            return None;
        };
        let (exit, end) = (entry.get("exit"), entry.get("end"));
        let lines = matches!(entry.get("summary"), None | Some(Value::Array(_)));
        let code = match exit {
            None | Some(Value::Null) => true,
            Some(Value::Integer(exit)) => lowest <= *exit && *exit <= highest,
            Some(_) => false,
        };
        let status = match end {
            Some(Value::Object(end)) => end.get("status"),
            _ => None,
        };
        let ended = end.is_none() || exit.is_some();
        // What the lane stores of a case it read by half: the lines of each stream it read and
        // a null for each it did not. The lane writes it only into an entry of a role it
        // fails, so a receipt that claims credit and holds it is none of the lane's.
        let halved = match entry.get("transcripts") {
            None => true,
            Some(Value::Object(streams)) => {
                !credited
                    && streams.iter().all(|(stream, lines)| {
                        let named = *stream == "stdout" || *stream == "stderr";
                        let texts = |lines: &[Value]| {
                            let mut lines = lines.iter();
                            lines.all(|line| matches!(line, Value::String(_)))
                        };
                        named
                            && match lines {
                                Value::Null => true,
                                Value::Array(lines) => texts(lines),
                                _ => false,
                            }
                    })
            }
            Some(_) => false,
        };
        let written = lines && code && ended && halved;
        if !written || status.is_some_and(|status| Some(status) != exit) {
            return None;
        }
    }
    let prefix = Text::from(FAILED_LINE);
    let mut failed = false;
    'cases: for entry in cases {
        let Value::Object(entry) = entry else {
            return None;
        };
        match entry.get("summary").filter(|summary| truthy(summary)) {
            None | Some(Value::String(_)) => {}
            Some(Value::Array(lines)) => {
                for line in lines {
                    let Value::String(line) = line else {
                        return None;
                    };
                    if line.starts_with(&prefix) {
                        failed = true;
                        break 'cases;
                    }
                }
            }
            Some(_) => return None,
        }
        // A failed line that the lane read of one transcript stands, whatever it could not
        // read of the other.
        if let Some(Value::Object(streams)) = entry.get("transcripts") {
            let mut read = streams.iter().filter_map(|(_, lines)| match lines {
                Value::Array(lines) => Some(lines),
                _ => None,
            });
            let failing =
                |line: &Value| matches!(line, Value::String(line) if line.starts_with(&prefix));
            if read.any(|lines| lines.iter().any(failing)) {
                failed = true;
                break 'cases;
            }
        }
    }
    let zero = Integer::from(0u64);
    let mut died = None;
    for entry in cases {
        let Value::Object(entry) = entry else {
            return None;
        };
        if let Some(Value::Integer(exit)) = entry.get("exit")
            && *exit < zero
            && !killed_as_declared(entry, &hardware)
        {
            died = Some(exit.clone());
            break;
        }
    }
    let declared = |entry: &Object| killed_as_declared(entry, &hardware);
    let holds = |held: &dyn Fn(&Object) -> bool| {
        let mut entries = cases.iter();
        entries.any(|entry| matches!(entry, Value::Object(entry) if held(entry)))
    };
    let (unread, killed) = (holds(&unread), holds(&declared));
    let lined = |entry: &Object| matches!(entry.get("summary"), Some(Value::Array(lines)) if !lines.is_empty());
    let passed = !cases.is_empty() && !holds(&|entry| !lined(entry));
    let names = NAMED.map(|name| hardware.get(name).cloned().unwrap_or(Value::Null));
    let first_failure = hardware.remove("first_failure");
    let manifest_sha256 = hardware.remove("manifest_sha256");
    Some(Reading {
        data,
        names,
        credited,
        failed,
        unread,
        passed,
        killed,
        died,
        first_failure,
        manifest_sha256,
    })
}

/// Whether `entry` is of a case whose result the lane did not read, as [`Reading::unread`]
/// states it.
fn unread(entry: &Object) -> bool {
    entry.get("exit").is_some() && entry.get("summary").is_none()
}

/// An uncredited receipt that holds a negative `exit` is DISPROVEN, by `the case's lane receipt
/// is uncredited and its case died by signal <n>`.
/// NOT KEPT on the input that
/// `fis_controller::finish::a_death_by_a_signal_goes_ahead_of_an_unread_result_and_the_lane_s_declared_kill_is_none`
/// plays. The case does not play a death by another SIGKILL between the lane's last read of
/// the leader's status and its send, which leaves the same receipt: that one reads
/// INCONCLUSIVE too, and nothing says that it may be one.
/// An exit of `-SIGKILL` beside a kill that the lane stored for the case with no `ended`
/// disproves nothing: the verdict is INCONCLUSIVE, and the reason opens with those words for
/// signal 9 and says behind them that the lane stored a kill of that case at its declared
/// point.
///
/// Whether `entry` holds such an exit beside such a kill: its `exit` is `-SIGKILL`
/// and it holds `killed` in one of the three forms the lane stores behind its send of that
/// signal, and only behind it: the `killed` event its observer appended for the entry's case,
/// under the `episode`, the `profile` and the `role` of `hardware`, the receipt's section,
/// each a text in both;
/// an object with the member `unrecorded`, where the send succeeded and that append ended
/// with an error that `failure` of `crates/kestrike-tools/src/hardware_run/lane.rs` takes,
/// which leaves no whole line of the event; and null, where the lane runs with no observer
/// log and its kill found the leader running. An append whose unlock or close failed behind
/// the event's whole line stores the event, the first of the three. The members are the
/// receipt's evidence that the lane sent its kill, whether or not the lane read
/// the case's result, and none of whose signal ended the case: a leader that another SIGKILL
/// ended between the lane's last read of its
/// status and the lane's send is not told from one that the lane's kill ended. An entry with no
/// `killed` member is none: the lane withheld its kill, or sent none.
/// Nor is a `killed` that holds the member `ended`, the status of a leader that had ended at
/// the lane's last read ahead of its send: that leader did not end by the lane's kill. The
/// event and the object with the member `unrecorded` hold the member beside their own,
/// and a lane with no observer log stores an object that holds it alone, in the null's place.
/// The reading compares the receipt with itself and does not show that the lane sent the
/// signal.
fn killed_as_declared(entry: &Object, hardware: &Object) -> bool {
    let named = |event: &Object| {
        entry
            .get("id")
            .is_some_and(|id| event.get("case") == Some(id))
    };
    // The observer writes the receipt's route into every event it appends.
    let routed = |event: &Object| {
        ["episode", "profile", "role"].iter().all(|member| {
            let pair = (event.get(member), hardware.get(member));
            matches!(pair, (Some(Value::String(held)), Some(Value::String(own))) if held == own)
        })
    };
    let sent = Value::Integer(whole(-i64::from(libc::SIGKILL)));
    let stored = match entry.get("killed") {
        Some(Value::Null) => true,
        Some(Value::Object(killed)) if killed.get("ended").is_none() => {
            let kind = killed.get("kind") == Some(&string("killed"));
            kind && named(killed) && routed(killed) || killed.get("unrecorded").is_some()
        }
        _ => false,
    };
    entry.get("exit") == Some(&sent) && stored
}

/// The reason a receipt whose section names `names` is not the receipt of the launch `launch`,
/// behind the name it is about, and none where it is: the first of [`NAMED`] that the section
/// records otherwise than the
/// launch's identity by Python's `!=`, a member that either lacks reading as null, in the words
/// of the judge's reason for it behind the controller's own opening. It is the comparison of
/// `launched` in `hardware_lane/judge.rs`, which runs only inside a whole judgment against the
/// manifest. A reason about a name says that each name ahead of it in [`NAMED`] is the launch's.
fn other_launch(names: &[Value; 4], launch: Option<&Value>) -> Option<(&'static str, Text)> {
    let launched = |name: &str| match launch {
        Some(Value::Object(identity)) => identity.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    };
    let differs = |(name, recorded): (&'static str, &Value)| {
        let expected = launched(name);
        (!equal(recorded, expected)).then(|| {
            let reason = text!(
                "the case's lane receipt names ",
                name,
                " ",
                repr(recorded),
                ", not the launched ",
                repr(expected)
            );
            (name, reason)
        })
    };
    NAMED.into_iter().zip(names).find_map(differs)
}

/// `regular_closed` opens `path` through [`opened`] and passes the opened file to
/// `read_checked` with the budget of a receipt, [`RECEIPT_BYTES`].
fn regular_closed(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> io::Result<Vec<u8>> {
    read_checked(opened(path)?, RECEIPT_BYTES, close)
}

/// The regular file at `path`, open for reading, through the crate's opener, [`open_regular`]:
/// the open of a FIFO waits for no writer, a terminal's open leaves the process's controlling
/// terminal as it was, and the opener gives no file of an entry that is no regular file, which
/// it does not open where its lookup of the path finds that, and closes where the opened
/// descriptor shows it. So a caller's close takes a regular file alone.
///
/// # Errors
///
/// `ENOENT` for a path the opener finds absent, an error of the kind `InvalidInput` for an
/// entry that is no regular file, and the opener's own error else.
fn opened(path: &Path) -> io::Result<File> {
    match open_regular(path) {
        Ok(Opened::File(file)) => Ok(file),
        Ok(Opened::Absent) => Err(io::Error::from_raw_os_error(libc::ENOENT)),
        Ok(Opened::Other) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )),
        Err(error) => Err(error.into_error()),
    }
}

/// `read_checked` checks the type of `file`'s descriptor before reading and rejects nonregular
/// files with [`io::ErrorKind::InvalidInput`]. It reads a regular file through that descriptor,
/// by a read that stops one byte past `most`, and rejects a file of more than `most` bytes with
/// [`io::ErrorKind::InvalidData`]: no part of such a file is returned. `close` takes the file
/// after a failed type check or a completed read attempt. A `close` error overrides the check
/// or read result.
fn read_checked(
    file: File,
    most: usize,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let read = file.metadata().and_then(|metadata| {
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
        let past = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
        let mut bytes = Vec::new();
        (&file).take(past).read_to_end(&mut bytes)?;
        match bytes.len() > most {
            true => Err(io::Error::new(io::ErrorKind::InvalidData, "too long")),
            false => Ok(bytes),
        }
    });
    close(file)?;
    read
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
