//! One side's record and its output lines. The record is one file of JSON lines in the record directory: a header
//! line, one line a trial, synced at the trial's end, and an end line. A trial that ends with a command still
//! owed its terminal has one line more ahead of its own: the trial as it stands ahead of the case's stop, under
//! the one member `ahead_of_stop`, synced ahead of the stop's quiesce, so a side that ends inside the driver's
//! calls of that quiesce leaves the trial in its record. The lines `READY`,
//! `TRIAL`, `LANDING` and `RESULT` go to the side's output as they happen.
//!
//! A line that the record's file or the side's output refuses ends neither the case nor its process, which would
//! skip the case's proven stop with writes outstanding. The record holds two latches, one for its file and one
//! for the output, and keeps each one's first refusal in words. The one that refused a line takes nothing more
//! and the other goes on: behind a line the output refused, the file takes the side's lines through the stop
//! and the end, and behind a line the file refused, the output still says a `LANDING`. Behind either refusal
//! the side starts no further trial, says no `TRIAL` and no `RESULT`, and ends at a status other than 0; where
//! both refused, the side names the file's refusal. A line that the output on the bound volume does not take
//! within its bound is such a refusal of the output: the side's thread owns the controller, and a reader that
//! keeps its pipe and stops draining it would else hold that thread from its deadline, its stop and its park.
//! A hardware case blocks the file size
//! signal on its thread, so a record past the file size limit is such a refusal and no signal. The SHA-256 of
//! `RESULT` is taken over the bytes the file took, as it took them: the record reads no file back, so the digest
//! names what this side wrote whatever stands at the record's name.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::cell::tools::{hex, written_within};
use super::reading::{Trial, Word};
use super::stamp::Form;

/// One side's record file and its output.
pub(super) struct Record {
    /// The record's file. A case puts a file that refuses every write in its place.
    pub(super) file: File,
    /// The record's path less its `.jsonl`.
    stem: PathBuf,
    lines: Box<dyn Write>,
    form: Form,
    /// The word of each trial recorded so far, with the trial's number.
    words: Vec<(u32, Word)>,
    /// The SHA-256 over every line the file took, each with its newline.
    digest: Sha256,
    /// The first line the record's file refused, in words. Behind it the file takes nothing more.
    unwritten: Option<String>,
    /// The first line the side's output refused, in words. Behind it the output takes nothing more.
    unsaid: Option<String>,
}

/// The record's file and its digest as one sink: the digest takes each run of bytes once the file took it.
struct Taken<'a> {
    file: &'a mut File,
    digest: &'a mut Sha256,
}

impl Write for Taken<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.file.write_all(bytes)?;
        self.digest.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writes `line` and its newline into `taken` as the line is serialized, a buffer's length at a time, so a line
/// stands whole in memory nowhere.
fn written(taken: Taken<'_>, line: &impl Serialize) -> std::io::Result<()> {
    let mut buffered = BufWriter::new(taken);
    serde_json::to_writer(&mut buffered, line)?;
    buffered.write_all(b"\n")?;
    buffered.flush()
}

/// A trial as it stands ahead of the case's stop, as one line of the record.
#[derive(Serialize)]
struct Ahead<'a> {
    ahead_of_stop: &'a Trial,
}

/// The seconds a write of a side's line waits at most for descriptor 1 to take it.
pub(super) const SAID_WITHIN_S: u64 = 5;

/// The output of a side on the bound volume: a duplicate of this process's descriptor 1, which the side's record
/// holds and writes a line at a time. A write through the duplicate returns the kernel's error, so a descriptor
/// that takes no line is a refusal the record latches; standard output's own handle returns success for a
/// descriptor that is not open for writing, and a line said through it would pass the latch unseen.
///
/// A write waits for the descriptor to take it, as the cell's `written_within` does, and writes once, at most
/// `PIPE_BUF` bytes, so a side's line, which is shorter, is one write. Where the descriptor stays unwritable for
/// [`SAID_WITHIN_S`] seconds, as a pipe that is full under a reader that lives and does not drain it, the write
/// returns `TimedOut` with nothing written, and the record latches it as the output's refusal: the thread that
/// owns the controller waits on its output for that bound and no longer, and goes on to the stop it has for a
/// refused line. The bound does not hold where another writer of the same pipe takes its room between the wait
/// and the write, which then blocks as any write does.
pub(super) struct Output {
    duplicate: File,
    /// The clock the waits read, in microseconds. A case puts a stepped clock in its place.
    pub(super) clock: Box<dyn FnMut() -> Option<u64>>,
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let out = self.duplicate.as_raw_fd();
        written_within(out, bytes, &mut *self.clock, SAID_WITHIN_S)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The [`Output`] of this process, with its waits on the time since this call.
///
/// # Errors
///
/// The failed duplicate: descriptor 1 is closed, or the process has no descriptor left.
pub(super) fn standard_output() -> std::io::Result<Output> {
    let duplicate = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    let since = Instant::now();
    let clock = Box::new(move || u64::try_from(since.elapsed().as_micros()).ok());
    Ok(Output { duplicate, clock })
}

impl Record {
    /// Creates the record `fence-premise.<side>.<nonce>.jsonl` in `dir`, which must hold no such file, with
    /// `header` as its first line, synced with its directory entry, and sends the side's lines to `lines`.
    /// `lines` holds no buffer of its own: what [`say`](Self::say) states of a refused line holds for such an
    /// output alone, since a writer that buffers keeps a line it could not send and tries it again at its own
    /// flush or drop.
    ///
    /// # Errors
    ///
    /// The failed create, write or sync.
    pub(super) fn create(
        dir: &Path,
        (form, side, nonce): (Form, &str, u64),
        header: &Value,
        lines: Box<dyn Write>,
    ) -> std::io::Result<Self> {
        let stem = dir.join(format!("fence-premise.{side}.{nonce:016x}"));
        let (path, mut digest) = (Self::path(&stem), Sha256::new());
        let mut file = File::create_new(&path)?;
        let taken = Taken {
            file: &mut file,
            digest: &mut digest,
        };
        written(taken, header)?;
        file.sync_all()?;
        crate::bind::Mappings::sync_directory_of(&path)?;
        Ok(Self {
            file,
            stem,
            lines,
            form,
            words: Vec::new(),
            digest,
            unwritten: None,
            unsaid: None,
        })
    }

    /// The record's file: the stem and `.jsonl`; the stem's own dots are part of its name.
    fn path(stem: &Path) -> PathBuf {
        let mut path = stem.as_os_str().to_owned();
        path.push(".jsonl");
        path.into()
    }

    /// Writes `line` into the file as it is serialized, then syncs the file; the digest takes the line's bytes as
    /// the file takes them. The file takes lines until it refuses one of its own: a line the output refused
    /// does not cut the record, which is what a reader of a failed run holds.
    fn append(&mut self, line: &impl Serialize) {
        if self.unwritten.is_some() {
            return;
        }
        let taken = Taken {
            file: &mut self.file,
            digest: &mut self.digest,
        };
        if let Err(error) = written(taken, line).and_then(|()| self.file.sync_all()) {
            self.unwritten = Some(self.refusal("the record's file", &error));
        }
    }

    /// Says `line` on the side's output, which takes lines until it refuses one of its own. The line and its
    /// newline go to the output as one buffer, with none of the record's between them: a refused line stands in
    /// no buffer of the record that a later write or the record's drop would send. Whether the output itself
    /// sends it later is the output's: one with no buffer of its own, as the bound volume's [`Output`] and the
    /// cases' lines are, sends nothing behind a refusal, and no other is given to a record.
    fn say(&mut self, line: &str) {
        if self.unsaid.is_some() {
            return;
        }
        let said = self.lines.write_all(format!("{line}\n").as_bytes());
        if let Err(error) = said.and_then(|()| self.lines.flush()) {
            self.unsaid = Some(self.refusal("the side's output", &error));
        }
    }

    fn refusal(&self, what: &str, error: &std::io::Error) -> String {
        let record = Self::path(&self.stem);
        format!("{what} refused a line of {}: {error}", record.display())
    }

    /// The first line the record's file refused, in words, or else the first the side's output refused. A sink
    /// that refused a line takes nothing more and the other goes on; behind either refusal the side starts no
    /// further trial, says no `TRIAL` and no `RESULT`, and ends at a status other than 0.
    pub(super) fn refused(&self) -> Option<&str> {
        self.unwritten.as_deref().or(self.unsaid.as_deref())
    }

    /// Says `READY` for `trial`: its first stamped write ended with success.
    ///
    /// # Errors
    ///
    /// The record's refusal, where it holds one.
    pub(super) fn ready(&mut self, trial: u32) -> Result<(), String> {
        self.say(&format!("READY {} {trial}", self.form.name()));
        self.refused()
            .map_or(Ok(()), |refused| Err(refused.to_owned()))
    }

    /// Says a `LANDING` line of `trial`.
    fn landing(&mut self, trial: u32, what: &str) {
        self.say(&format!("LANDING {} {trial} {what}", self.form.name()));
    }

    /// Writes `trial` into the record as it stands ahead of the case's stop, synced, under the one member
    /// `ahead_of_stop`. The line counts under no word of the record's end and nothing is said for it: the word
    /// it carries is the trial's as it stands then, and the trial's own line, which follows behind the stop by
    /// [`trial`](Self::trial), supersedes it. A record that holds this line and no line of the trial behind it
    /// is of a side whose quiesce did not return, or whose record refused the later line.
    pub(super) fn ahead_of_stop(&mut self, trial: &Trial) {
        self.append(&Ahead {
            ahead_of_stop: trial,
        });
    }

    /// Reads `trial`, writes its line into the record, synced, and says its `TRIAL` line with the side's counts
    /// and a `LANDING` line for each landing it holds. `TRIAL` follows a synced line, so it is said only where
    /// neither sink has refused a line; a `LANDING` is said wherever the output itself has refused none. Returns
    /// the trial's word.
    pub(super) fn trial(&mut self, trial: &Trial) -> Word {
        let (word, form) = (trial.word(), self.form.name());
        self.append(trial);
        self.words.push((trial.number, word));
        let (number, counts) = (trial.number, trial.counts());
        if self.refused().is_none() {
            self.say(&format!("TRIAL {form} {number} {}{counts}", word.name()));
        }
        for landing in trial.landings() {
            self.landing(number, &landing);
        }
        word
    }

    /// Writes the record's end line, synced, with `clocks` and the four words' counts, and says `RESULT` with
    /// those counts and the record's SHA-256, where neither sink has refused a line. Returns whether the side
    /// ends at status 0: a trial recorded, no landing, no failure, and no line refused.
    pub(super) fn close(&mut self, clocks: &Value) -> bool {
        let count = |word: Word| self.words.iter().filter(|(_, read)| *read == word).count();
        let counts = Word::ALL.map(|word| format!("{}={}", word.name(), count(word)));
        let end = json!({"clocks": clocks});
        self.append(&json!({"end": end, "counts": counts}));
        let (form, digest) = (self.form.name(), hex(&self.digest.clone().finalize()));
        if self.refused().is_none() {
            self.say(&format!(
                "RESULT {form} {} record-sha256={digest}",
                counts.join(" ")
            ));
        }
        let stopped = self.words.iter().any(|(_, word)| word.stops());
        self.refused().is_none() && !self.words.is_empty() && !stopped
    }
}
