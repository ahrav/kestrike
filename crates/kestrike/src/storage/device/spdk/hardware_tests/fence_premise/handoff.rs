//! The issuer's word to the holder, in the other keys' form. A landing or a failure stops the side that read it
//! and not its peer, so the holder starts a trial behind its first only behind the issuer's word on the trial
//! before it: that the issuer read neither a landing nor a failure there. The word is one line, saved as a file
//! of its own beside the issuer's record and read by the holder from its own record directory. Neither side
//! sends it: the cell carries the file from the one directory to the other, under its own name.
//!
//! A word binds a run and a trial. It names the form, the trial, the run's seed, the nonces of the stamps of
//! that form and trial in the issuer's last image of the trial's region, the issuer's nonce, and the word the
//! issuer read. A holder's nonce is new in every run and stands in every block the holder stamps, so a word
//! that lists it comes from an issuer that read this holder's writes of that trial. A word of another run lists
//! other nonces, a word of another seed or trial names another, and a file that is empty or cut short holds no
//! word: none of them admits a trial.

use std::ffi::OsStr;
use std::path::Path;

use super::reading::Word;
use super::stamp::Form;
use crate::bind::{HeldDirectory, Mappings};

/// The most nonces a word lists: the stamps of more runs than these in one trial's region leave the trial with
/// no word.
pub(super) const HOLDERS_MOST: usize = 16;
/// The most bytes a word's file holds; a longer file holds no word.
const WORD_BYTES: u64 = 1024;

/// The issuer's word on one trial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Handoff {
    pub(super) trial: u32,
    /// The seed of the issuer's run, which both sides read from the same inputs.
    pub(super) seed: u64,
    /// The nonces of the stamps of this form and trial in the issuer's last image of the trial's region, in
    /// ascending order: one or more, at most [`HOLDERS_MOST`].
    pub(super) holders: Vec<u64>,
    /// The nonce of the issuer's run.
    pub(super) issuer: u64,
    /// What the issuer read ahead of its closing scans: `counted`, where its fence completed, a Report confirmed
    /// it, and the scans of its window found neither a landing nor a failure. An issuer writes nothing, so its
    /// trial never reads `apart`, which the line's form takes all the same, and the word holds no witness of a
    /// write: that is read from the holder's record. A trial that read a landing or a failure has no word.
    pub(super) read: Word,
}

impl Handoff {
    /// The word as its one line, without a newline:
    /// `WORD other-keys <trial> seed=<hex> holder=<hex>[,<hex>] issuer=<hex> read=<counted|apart>`, each hex
    /// number sixteen digits behind `0x`.
    pub(super) fn line(&self) -> String {
        let holders: Vec<String> = self.holders.iter().map(|nonce| hex(*nonce)).collect();
        format!(
            "WORD {} {} seed={} holder={} issuer={} read={}",
            Form::OtherKeys.name(),
            self.trial,
            hex(self.seed),
            holders.join(","),
            hex(self.issuer),
            self.read.name()
        )
    }

    /// The name of the file that holds the word of the issuer `issuer` on `trial`, in the issuer's record
    /// directory and in the holder's.
    pub(super) fn file_name(issuer: u64, trial: u32) -> String {
        format!("fence-premise.issuer.{issuer:016x}.word-{trial}")
    }

    /// The word that `bytes`, a file's whole content, hold: exactly [`line`](Self::line) and one newline. Bytes
    /// that are empty, cut short, longer, or another spelling of a word hold none.
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?;
        let mut parts = line.split(' ');
        let trial = parts.nth(2)?.parse().ok()?;
        let mut named = |name: &str| parts.next()?.strip_prefix(name)?.strip_prefix('=');
        let (seed, holders) = (named("seed")?, named("holder")?);
        let (issuer, read) = (named("issuer")?, named("read")?);
        let number = |text: &str| u64::from_str_radix(text.strip_prefix("0x")?, 16).ok();
        let holders: Option<Vec<u64>> = holders.split(',').map(number).collect();
        let read = [Word::Counted, Word::Apart]
            .into_iter()
            .find(|word| word.name() == read)?;
        let word = Self {
            trial,
            seed: number(seed)?,
            holders: holders?,
            issuer: number(issuer)?,
            read,
        };
        let listed = (1..=HOLDERS_MOST).contains(&word.holders.len());
        (listed && word.line() == line).then_some(word)
    }

    /// Whether the word admits the holder of the run `(seed, nonce)` to the trial behind `trial`: it is a word on
    /// `trial`, of that seed, and lists that nonce.
    pub(super) fn admits(&self, (seed, nonce): (u64, u64), trial: u32) -> bool {
        self.trial == trial && self.seed == seed && self.holders.contains(&nonce)
    }
}

fn hex(number: u64) -> String {
    format!("{number:#018x}")
}

/// What one look into a record directory found under the name of a trial's word.
#[derive(Debug, Default)]
pub(super) struct Looked {
    /// The first file, in the order of the names, whose word admits, with its name.
    pub(super) word: Option<(String, Handoff)>,
    /// The files under the trial's name that hold no word that admits: empty, cut short, of another run, seed or
    /// trial, or under a name that is not their issuer's.
    pub(super) others: usize,
}

/// Looks into `dir` for the issuer's word on `trial` that admits the holder of the run `own`, its seed and its
/// nonce: every regular file named `fence-premise.issuer.<nonce>.word-<trial>` is read whole, a link not
/// followed. A directory that does not list, and a file that does not read, hold no word.
///
/// One look opens the directory that `dir` names at that moment, once, and lists it and reads each of its
/// entries through that one opening, so every file it reads is an entry of the directory it listed, whatever
/// `dir` comes to name during the look. The next look opens the name anew: the cell puts the word into the
/// directory the name names, and a look of a later moment finds it there.
pub(super) fn look(dir: &Path, own: (u64, u64), trial: u32) -> Looked {
    let suffix = format!(".word-{trial}");
    let named = |name: &[u8]| {
        let name = std::str::from_utf8(name);
        name.is_ok_and(|name| name.starts_with("fence-premise.issuer.") && name.ends_with(&suffix))
    };
    let mut looked = Looked::default();
    let Ok(held) = HeldDirectory::open(dir) else {
        return looked;
    };
    let listed = held.names_where(named).unwrap_or_default();
    let mut names: Vec<String> = listed
        .into_iter()
        .filter_map(|name| name.into_string().ok())
        .collect();
    names.sort();
    for name in names {
        let read = Mappings::read_bytes_in(&held, OsStr::new(&name), WORD_BYTES, |_| true);
        let word = read.ok().and_then(|bytes| Handoff::parse(&bytes));
        let word = word.filter(|word| {
            word.admits(own, trial) && Handoff::file_name(word.issuer, trial) == name
        });
        match word {
            Some(word) if looked.word.is_none() => looked.word = Some((name, word)),
            Some(_) => {}
            None => looked.others += 1,
        }
    }
    looked
}
