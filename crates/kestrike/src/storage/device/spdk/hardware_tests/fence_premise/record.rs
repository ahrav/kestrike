//! One side's record and its output lines. The record is one file of JSON lines in the record directory: a header
//! line, one line a trial, synced at the trial's end, one line for each trial's closing scan, and an end line. A
//! holder's trial that ends with a command still owed its terminal has one line more ahead of its own: the trial
//! as it stands ahead of the case's stop, under the one member `ahead_of_stop`, synced ahead of the stop's
//! quiesce, so a side that ends inside the driver's calls of that quiesce leaves the trial in its record. The
//! lines `READY`, `TRIAL`, `LANDING` and `RESULT` go to the side's output as they happen, and so do the
//! `CONTROL` line of a control, in the `TRIAL` line's place, and the `PLANT` line of a control that read `seen`.
//!
//! A line that the record's file or the side's output refuses ends neither the case nor its process, which would
//! skip the case's proven stop with writes outstanding. The record holds two latches, one for its file and one
//! for the output, and keeps each one's first refusal in words. The one that refused a line takes nothing more
//! and the other goes on: behind a line the output refused, the file takes the side's lines through the stop
//! and the end, and behind a line the file refused, the output still says a `LANDING`. Behind either refusal
//! the side starts no further trial, says no `TRIAL` and no `RESULT`, and ends at a status other than 0; where
//! both refused, the side names the file's refusal. On the bound volume the side's output takes a line within
//! two seconds, a working value, or the line is refused: an output that neither takes a line nor refuses it,
//! as a pipe whose reader stopped reading, is latched as one that refused. A hardware case blocks the file size
//! signal on its thread, so a record past the file size limit is such a refusal and no signal. The SHA-256 of
//! `RESULT` is taken over the bytes the file took, as it took them: the record reads no file back, so the digest
//! names what this side wrote whatever stands at the record's name.
//!
//! A trial whose line holds scans owes the case's closing scan. Where the case took none of it, by a close that
//! stopped early or was never run, and the trial read `counted` or `apart`, the trial keeps its word and its
//! line and is unclosed: `RESULT` and the end line count it under no word but as `unclosed`, a count of its own,
//! so no count of `RESULT` credits a trial whose final comparison was not taken. A landing and a failure keep
//! their counts. A side that took no scans says no such count.
//!
//! In the other keys' form further lines stand between two trials' lines and behind the last. An issuer's
//! record holds a
//! `handoff` line behind the line of each trial that read `counted-here` or `apart` and of each control that
//! read `seen`: the word it hands the holder as
//! a file beside the record, or why it withheld one, with both clocks read behind the file's staging and ahead
//! of its name. The file takes the word's name only behind that line, so a word that stands is one the record
//! holds. Where the file could not be given its name an `unpublished` line follows, with why, and the trial
//! reads `failure`; where the file stands and its directory's sync failed an `unsynced` line follows. A
//! holder's record holds, ahead of the line of each trial behind its first, an `admitted` line with the
//! issuer's word whole, the name of the file it stood in and both clocks, and behind its last trial's line a
//! `word_ahead_of_stop` line of the same members, which names that last trial and admits none; or, where no
//! such word came, one `unadmitted` line with the trial the holder did not start and why, behind the last trial
//! the one past the plan's last. An issuer's record holds an `unadmitted` line where it handed no word on a
//! trial that is not the last: the trial it does not fence, and why. An `unadmitted` line ends the side's
//! trials, and the side then ends at a status other than 0.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::cell::tools::hex;
use super::reading::{Trial, Word};
use super::scan::{Images, Scans};
use super::session::{control, label};
use super::stamp::Form;

/// One side's record file and its output.
pub(super) struct Record {
    /// The record's file. A case puts a file that refuses every write in its place.
    pub(super) file: File,
    /// The record's path less its `.jsonl`: the stem of the side's image files.
    stem: PathBuf,
    lines: Box<dyn Write>,
    form: Form,
    /// The word of each trial recorded so far, with the trial's number.
    words: Vec<(u32, Word)>,
    /// The closing scans taken so far.
    closings: usize,
    /// The trials whose line holds scans and that have no closing line yet: each owes the case's closing scan.
    owed: Vec<u32>,
    /// Whether a trial's line held scans: the side is one that scans, and says its `unclosed` count.
    scans: bool,
    /// The SHA-256 over every line the file took, each with its newline.
    digest: Sha256,
    /// The first line the record's file refused, in words. Behind it the file takes nothing more.
    unwritten: Option<String>,
    /// The first line the side's output refused, in words. Behind it the output takes nothing more.
    unsaid: Option<String>,
    /// Whether the side wrote an `unadmitted` line: it then ends at a status other than 0.
    unadmitted: bool,
}

/// How an issuer's hand-off of a trial ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handed {
    /// The word stands under its name, where the holder's side finds it, and the record holds its `handoff`
    /// line.
    Stands,
    /// No word stands and the trial keeps its word: the side withheld one, its file was not staged, or something
    /// stood at its name. The `handoff` line says why.
    Withheld,
    /// No word stands and the trial reads `failure`: the record's file refused the `handoff` line, or the word
    /// was not put under its name behind that line.
    Failed,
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

/// The bound of one line that a case hands an output: two seconds, a working value until the measurement
/// adopts another. An output that neither takes a line nor refuses it within the bound counts as one that
/// refused.
pub(in super::super) const LINE_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// The output of a side on the bound volume: a duplicate of this process's descriptor 1, which the side's record
/// holds and writes a line at a time. Each line goes to the descriptor through the soak's bounded line writer,
/// within [`LINE_BOUND`]: a write returns the kernel's error, and a descriptor that neither takes a line nor
/// refuses it within the bound returns a timeout, so each is a refusal the record latches. A write with no
/// bound to a descriptor whose reader stopped reading would hold the thread that owns the controller from its
/// stop. A line given up at its bound is not known to be absent from the stream: where its write ended just
/// past the bound, or still stands in the kernel on a descriptor that is no pipe, the line can arrive whole or
/// in part behind the refusal, and the side has ended at a status other than 0 all the same. Standard output's
/// own handle returns success for a descriptor that is not open for writing, and a line said through it would
/// pass the latch unseen.
pub(super) struct Output(std::os::fd::OwnedFd);

impl Write for Output {
    /// Hands the descriptor one line of the record, which ends with its newline and is text; any other buffer
    /// is refused, since the writer behind this one takes a line and ends it itself.
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        let text = std::str::from_utf8(line).ok();
        let text = text.and_then(|text| text.strip_suffix('\n'));
        let text = text.ok_or(std::io::ErrorKind::InvalidInput)?;
        crate::soak::complain_within(self.0.as_fd(), text, LINE_BOUND)?;
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Opens the [`Output`] of a side on the bound volume.
///
/// # Errors
///
/// The failed duplicate: descriptor 1 is closed, or the process has no descriptor left.
pub(super) fn standard_output() -> std::io::Result<Output> {
    Ok(Output(std::io::stdout().as_fd().try_clone_to_owned()?))
}

impl Record {
    /// Creates the record `fence-premise.<side>.<nonce>.jsonl` in `dir`, which must hold no such file, with
    /// `header` as its first line, synced with its directory entry, and sends the side's lines to `lines`.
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
            closings: 0,
            owed: Vec::new(),
            scans: false,
            digest,
            unwritten: None,
            unsaid: None,
            unadmitted: false,
        })
    }

    pub(super) fn images(&self) -> Images {
        Images(self.stem.clone())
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
    /// no buffer of the record that a later write or the record's drop would send.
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
        self.say(&format!("READY {} {}", self.form.name(), label(trial)));
        self.refused()
            .map_or(Ok(()), |refused| Err(refused.to_owned()))
    }

    /// Says a `LANDING` line of `trial`, which names a control as `control-k`.
    fn landing(&mut self, trial: u32, what: &str) {
        let line = format!("LANDING {} {} {what}", self.form.name(), label(trial));
        self.say(&line);
    }

    /// Writes `trial` into the record as it stands ahead of the case's stop, synced, under the one member
    /// `ahead_of_stop`. The line counts under no word of the record's end and nothing is said for it: the word
    /// it carries is the trial's as it stands then, and the trial's own line, which follows behind the stop by
    /// [`trial`](Self::trial), supersedes it. A record that holds this line and no line of the trial behind it
    /// is of a side whose quiesce did not return, whose record refused the later line, or, where the trial
    /// holds a meeting, of a holder that still waits the window and five seconds behind it ahead of its stop.
    pub(super) fn ahead_of_stop(&mut self, trial: &Trial) {
        self.append(&Ahead {
            ahead_of_stop: trial,
        });
    }

    /// Reads `trial`, writes its line into the record, synced, and says its `TRIAL` line with the side's counts
    /// and a `LANDING` line for each landing it holds. `TRIAL` follows a synced line, so it is said only where
    /// neither sink has refused a line; a `LANDING` is said wherever the output itself has refused none. Returns
    /// the trial's word.
    ///
    /// A control's line is said as `CONTROL <form> <k> <word>` in the `TRIAL` line's place, and a control that
    /// read `seen` says a `PLANT` line behind it, which names the planted landing by its block, its stamp and
    /// the two scans that first showed it. A control owes no closing scan: the trial behind it writes the
    /// control's region, and that trial's closing scan closes it.
    pub(super) fn trial(&mut self, trial: &Trial) -> Word {
        let (word, form) = (trial.word(), self.form.name());
        self.append(trial);
        self.words.push((trial.number, word));
        let control = control(trial.number);
        if trial.scans.is_some() {
            if control.is_none() {
                self.owed.push(trial.number);
            }
            self.scans = true;
        }
        let (number, counts) = (trial.number, trial.counts());
        if self.refused().is_none() {
            let line = match control {
                Some(control) => format!("CONTROL {form} {control} {}{counts}", word.name()),
                None => format!("TRIAL {form} {number} {}{counts}", word.name()),
            };
            self.say(&line);
        }
        if let (Some(control), Some(plant), None) = (control, trial.plant(), self.refused()) {
            self.say(&format!("PLANT {form} {control} {plant}"));
        }
        for landing in trial.landings() {
            self.landing(number, &landing);
        }
        word
    }

    /// Writes what the closing scan of the recorded trial `trial` showed into the record, synced, with the
    /// trial's word as it stands behind it, and says a `LANDING` line for a landing the closing scan found.
    pub(super) fn closing(&mut self, trial: u32, closing: &Scans) {
        let recorded = self.words.iter_mut().find(|(number, _)| *number == trial);
        let (_, word) = recorded.expect("a closing scan follows its trial's line");
        *word = word.closed(closing);
        self.owed.retain(|owed| *owed != trial);
        let line = json!({"closing_scan": trial, "word": word.name(), "scans": closing.json()});
        self.append(&line);
        self.closings += closing.scans.len();
        if let Some(landing) = &closing.landing {
            self.landing(trial, &landing.line());
        }
    }

    /// The issuer's hand-off of `trial`. Where `word` holds one, its bytes and a newline are written and synced
    /// under a name of their own beside the record; the record then takes its `handoff` line, synced, with the
    /// word, the name of its file and `clocks`; and only behind that line is the file given the word's name,
    /// `<stem>.word-<trial>`, by a rename that replaces nothing. So the file appears whole or not at all, and a
    /// word that the holder's side can find is one this record holds. The word is then said on the side's
    /// output, where neither sink has refused a line.
    ///
    /// A word the side withheld, one whose file was not staged, and one at whose name something already stands
    /// leave the `handoff` line with why: nothing is put under the word's name and nothing is said. The look at
    /// the name ahead of the staging is a shortcut, and what replaces nothing is the rename. Behind the line, a
    /// rename that fails leaves no word under the name: the record takes an `unpublished` line with why, the
    /// trial reads `failure` from there on, and nothing is said. A `handoff` line that the record's file refused
    /// ends the hand-off the same way, with no rename. A directory sync that fails behind the rename leaves the
    /// word standing with its durability not confirmed: the record takes an `unsynced` line with why, and the
    /// word is said. No file is removed: a staged file whose rename failed stays under its own name.
    pub(super) fn handoff(
        &mut self,
        trial: u32,
        word: Result<String, String>,
        clocks: impl Fn() -> Value,
    ) -> Handed {
        let staged = word.and_then(|word| {
            let mut path = self.stem.clone().into_os_string();
            path.push(format!(".word-{trial}"));
            let mut part = path.clone();
            part.push(".part");
            let (path, part) = (PathBuf::from(path), PathBuf::from(part));
            let stage = || {
                match std::fs::symlink_metadata(&path) {
                    Ok(_) => return Err(std::io::ErrorKind::AlreadyExists.into()),
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    Err(_) => {}
                }
                let mut file = File::create_new(&part)?;
                writeln!(file, "{word}")?;
                file.sync_all()
            };
            let staged = stage().map_err(|error: std::io::Error| {
                format!("the word's file was not saved: {:?}", error.kind())
            });
            staged.map(|()| (word, path, part))
        });
        let named = |path: &Path| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned()
        };
        let (word, file, withheld) = match &staged {
            Ok((word, path, _)) => (Some(word), Some(named(path)), None),
            Err(why) => (None, None, Some(why)),
        };
        let line = json!({"clocks": clocks(), "file": file, "trial": trial, "withheld": withheld, "word": word});
        self.append(&json!({"handoff": line}));
        let Ok((word, path, part)) = staged else {
            return Handed::Withheld;
        };
        if self.unwritten.is_some() {
            self.failed(trial);
            return Handed::Failed;
        }
        if let Err(error) = super::super::cell::state::aside(&part, &path) {
            self.failed(trial);
            let why = format!(
                "the word's file was not put under its name: {:?}",
                error.kind()
            );
            let line = json!({"clocks": clocks(), "file": named(&path), "trial": trial, "why": why, "word": Word::Failure.name()});
            self.append(&json!({"unpublished": line}));
            return Handed::Failed;
        }
        if let Err(error) = crate::bind::Mappings::sync_directory_of(&path) {
            let why = format!(
                "the word's file stands and its directory's sync failed: {:?}",
                error.kind()
            );
            let line =
                json!({"clocks": clocks(), "file": named(&path), "trial": trial, "why": why});
            self.append(&json!({"unsynced": line}));
        }
        if self.refused().is_none() {
            self.say(&word);
        }
        Handed::Stands
    }

    /// The recorded trial `trial` reads `failure` from here on, in the record's end and in the side's status.
    fn failed(&mut self, trial: u32) {
        let recorded = self.words.iter_mut().find(|(number, _)| *number == trial);
        if let Some((_, word)) = recorded {
            *word = Word::Failure;
        }
    }

    /// Writes the holder's `admitted` line, synced: `trial` starts behind the issuer's `word` on the trial before
    /// it, which stood in `file` of the record directory, at `clocks`.
    pub(super) fn admitted(&mut self, trial: u32, (file, word): (&str, &str), clocks: &Value) {
        let line = json!({"clocks": clocks, "file": file, "trial": trial, "word": word});
        self.append(&json!({"admitted": line}));
    }

    /// Writes the holder's `word_ahead_of_stop` line, synced: the issuer's `word` on `trial`, the run's last,
    /// stood in `file` of the record directory at `clocks`, ahead of the holder's stop. The line admits no
    /// trial: it shows that the issuer's window of `trial` had ended when the holder went on to its stop.
    pub(super) fn word_ahead_of_stop(
        &mut self,
        trial: u32,
        (file, word): (&str, &str),
        clocks: &Value,
    ) {
        let line = json!({"clocks": clocks, "file": file, "trial": trial, "word": word});
        self.append(&json!({"word_ahead_of_stop": line}));
    }

    /// Writes a side's `unadmitted` line, synced: `trial` is not started, and why, at `clocks`. A holder writes
    /// it where no word of the issuer came: behind the run's last trial `trial` is the one past the plan's last,
    /// and the line says that no word came ahead of the holder's stop. An issuer writes it where it handed no
    /// word on the trial before `trial`, which it then does not fence. The side then ends at a status other
    /// than 0.
    pub(super) fn unadmitted(&mut self, trial: u32, why: &str, clocks: &Value) {
        self.unadmitted = true;
        let line = json!({"clocks": clocks, "trial": trial, "why": why});
        self.append(&json!({"unadmitted": line}));
    }

    /// Writes the record's end line, synced, with `clocks`, the count of closing scans taken, the unclosed trials,
    /// the trials that read `mixed`, the controls' counts, whether the run holds an answer and the words'
    /// counts, and says `RESULT` with those counts, the controls' counts where the record holds a control, the
    /// count of unclosed trials where the side took scans, and the record's SHA-256, where neither sink has
    /// refused a line. An unclosed trial, one that owes its closing scan and read `counted`, `apart` or `mixed`,
    /// stands in no word's count. Both sides of a form say their counts in one order, and a side that scans
    /// says `unclosed` behind them.
    ///
    /// A control is counted with none of the trials: the four words, `mixed` and `counted-here` count trials,
    /// and `controls`,
    /// `seen`, `blind` and `control-failure` count the controls recorded, those that read `seen`, those that
    /// read `blind` and those that read `failure`. A landing in a control is a landing of the run and stands
    /// under `landing`. `counted-here` counts the trials of a side that sent the fence and wrote nothing: its
    /// line is one side's, and `counted` on that side stays zero. Behind the digest `RESULT` says `no answer`
    /// where the record holds no landing and
    /// either no trial that read `counted` or `counted-here` or a control that read `blind` or `failure`: such
    /// a run is evidence of nothing, and a count of zero is no pass. The line speaks for its own side. In the
    /// other keys' form a trial counts only where both sides' lines say so and its closing scan is good.
    ///
    /// Returns whether the side ends at status 0: an answer that is no landing, so a trial that read `counted`
    /// or `counted-here` and no control that read `blind` or `failure`; no landing and no failure; no line
    /// refused; and no trial the side was not admitted to.
    pub(super) fn close(&mut self, clocks: &Value) -> bool {
        let unclosed = |(number, word): &(u32, Word)| !word.stops() && self.owed.contains(number);
        let of = |word: Word, controls: bool| {
            let closed = self.words.iter().filter(|read| !unclosed(read));
            let read = closed
                .filter(|(number, read)| *read == word && control(*number).is_some() == controls);
            read.map(|(number, _)| *number).collect::<Vec<u32>>()
        };
        let landings = of(Word::Landing, false).len() + of(Word::Landing, true).len();
        let count = |word: Word| match word {
            Word::Landing => landings,
            word => of(word, false).len(),
        };
        let mixed = of(Word::Mixed, false);
        let mut counts: Vec<String> = Word::ALL
            .iter()
            .map(|word| format!("{}={}", word.name(), count(*word)))
            .collect();
        counts.push(format!("mixed={}", mixed.len()));
        let here = count(Word::Here);
        counts.push(format!("counted-here={here}"));
        let apart = self.words.iter().filter(|read| unclosed(read));
        let apart: Vec<u32> = apart.map(|(number, _)| *number).collect();
        let recorded = self
            .words
            .iter()
            .filter(|(number, _)| control(*number).is_some());
        let (recorded, seen) = (recorded.count(), of(Word::Seen, true).len());
        let (blind, failed) = (of(Word::Blind, true).len(), of(Word::Failure, true).len());
        let mut said = counts.join(" ");
        if recorded > 0 {
            said.push_str(&format!(
                " controls={recorded} seen={seen} blind={blind} control-failure={failed}"
            ));
        }
        if self.scans {
            said.push_str(&format!(" unclosed={}", apart.len()));
        }
        let answer = landings > 0 || (count(Word::Counted) + here > 0 && blind + failed == 0);
        let end = json!({
            "clocks": clocks,
            "closing_scans": self.closings,
            "unclosed": apart,
            "mixed": mixed,
            "controls": {"recorded": recorded, "seen": seen, "blind": blind, "failure": failed},
            "answer": answer,
        });
        self.append(&json!({"end": end, "counts": counts}));
        let (form, digest) = (self.form.name(), hex(&self.digest.clone().finalize()));
        if self.refused().is_none() {
            let none = if answer { "" } else { " no answer" };
            self.say(&format!(
                "RESULT {form} {said} record-sha256={digest}{none}"
            ));
        }
        let stopped = self.words.iter().any(|(_, word)| word.stops());
        answer && self.refused().is_none() && !stopped && !self.unadmitted
    }
}
