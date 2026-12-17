//! One side's record and its output lines. The record is one file of JSON lines in the record directory: a header
//! line, one line a trial, synced at the trial's end, and an end line. The lines `READY`, `TRIAL`, `LANDING` and
//! `RESULT` go to the side's output as they happen. A record line that the file refuses panics: the side has
//! then no record to end with.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::reading::{Trial, Word};
use super::stamp::Form;

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One side's record file and its output.
pub(super) struct Record {
    file: File,
    /// The record's path less its `.jsonl`.
    stem: PathBuf,
    lines: Box<dyn Write>,
    form: Form,
    /// The word of each trial recorded so far, with the trial's number.
    words: Vec<(u32, Word)>,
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
        let path = Self::path(&stem);
        let mut file = File::create_new(&path)?;
        writeln!(file, "{header}")?;
        file.sync_all()?;
        crate::bind::Mappings::sync_directory_of(&path)?;
        Ok(Self {
            file,
            stem,
            lines,
            form,
            words: Vec::new(),
        })
    }

    /// The record's file: the stem and `.jsonl`; the stem's own dots are part of its name.
    fn path(stem: &Path) -> PathBuf {
        let mut path = stem.as_os_str().to_owned();
        path.push(".jsonl");
        path.into()
    }

    fn append(&mut self, line: &Value) {
        let written = writeln!(self.file, "{line}").and_then(|()| self.file.sync_all());
        written.expect("the record takes its line and syncs");
    }

    fn say(&mut self, line: &str) {
        let said = writeln!(self.lines, "{line}").and_then(|()| self.lines.flush());
        said.expect("the side's output takes its line");
    }

    /// Says `READY` for `trial`: its first stamped write ended with success.
    pub(super) fn ready(&mut self, trial: u32) {
        self.say(&format!("READY {} {trial}", self.form.name()));
    }

    /// Says a `LANDING` line of `trial`.
    fn landing(&mut self, trial: u32, what: &str) {
        self.say(&format!("LANDING {} {trial} {what}", self.form.name()));
    }

    /// Reads `trial`, writes its line into the record, synced, and says its `TRIAL` line with the side's counts
    /// and a `LANDING` line for each landing it holds. Returns the trial's word.
    pub(super) fn trial(&mut self, trial: &Trial) -> Word {
        let (word, form) = (trial.word(), self.form.name());
        self.append(&trial.json());
        self.words.push((trial.number, word));
        let (number, counts) = (trial.number, trial.counts());
        self.say(&format!("TRIAL {form} {number} {}{counts}", word.name()));
        for landing in trial.landings() {
            self.landing(number, &landing);
        }
        word
    }

    /// Writes the record's end line, synced, with `clocks` and the four words' counts, and says `RESULT` with
    /// those counts and the record's SHA-256. Returns whether the side ends at status 0: no landing and no
    /// failure.
    pub(super) fn close(&mut self, clocks: &Value) -> bool {
        let count = |word: Word| self.words.iter().filter(|(_, read)| *read == word).count();
        let counts = Word::ALL.map(|word| format!("{}={}", word.name(), count(word)));
        let end = json!({"clocks": clocks});
        self.append(&json!({"end": end, "counts": counts}));
        let record = std::fs::read(Self::path(&self.stem)).expect("the record reads back");
        let (form, digest) = (self.form.name(), hex(&Sha256::digest(&record)));
        self.say(&format!(
            "RESULT {form} {} record-sha256={digest}",
            counts.join(" ")
        ));
        !self.words.iter().any(|(_, word)| word.stops())
    }
}
