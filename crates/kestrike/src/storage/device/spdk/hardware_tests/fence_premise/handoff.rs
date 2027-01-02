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

use std::path::Path;

use super::reading::Word;
use super::stamp::Form;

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
    /// What the issuer read ahead of its closing scans: `counted-here`, where its fence completed, a Report
    /// confirmed
    /// it, and the scans of its window found neither a landing nor a failure. An issuer writes nothing, so its
    /// trial never reads `apart`, which the line's form takes all the same, and the word holds no witness of a
    /// write: that is read from the holder's record. A trial that read a landing or a failure has no word. On
    /// a control the word reads `seen`: the holder starts the trial behind a control only behind a control
    /// whose scans named the issuer's plant, and a control that read `blind` has no word.
    pub(super) read: Word,
    /// The issuer's plan, which the word on a control states: the two sides read their own environments, and
    /// this is what compares them. A word on a trial states none.
    pub(super) plan: Option<Plan>,
}

/// A run's plan as a side's inputs hold it: the count of trials, the count of controls, and the bytes of a
/// trial's region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) trials: u32,
    pub(super) controls: u32,
    pub(super) region_bytes: u64,
}

impl Plan {
    /// The first variable in which this plan, which an issuer's word states, differs from `own`, the plan of
    /// the side that reads the word, by its name with both values; `None` where the two are one plan.
    pub(super) fn differs(&self, own: &Self) -> Option<String> {
        let pairs = [
            (
                "KESTRIKE_FENCE_TRIALS",
                u64::from(self.trials),
                u64::from(own.trials),
            ),
            (
                "KESTRIKE_FENCE_CONTROLS",
                u64::from(self.controls),
                u64::from(own.controls),
            ),
            (
                "KESTRIKE_FENCE_REGION_BYTES",
                self.region_bytes,
                own.region_bytes,
            ),
        ];
        let differs = pairs.into_iter().find(|(_, stated, held)| stated != held);
        differs.map(|(name, stated, held)| {
            format!("{name}: the issuer's word states {stated} and this side holds {held}")
        })
    }
}

impl Handoff {
    /// The word as its one line, without a newline:
    /// `WORD other-keys <trial> seed=<hex> holder=<hex>[,<hex>] issuer=<hex> read=<counted-here|apart|seen>`, each
    /// hex number sixteen digits behind `0x`. A control stands in the trial's place by its number, 2147483648
    /// and up, and the word on it ends ` trials=<n> controls=<n> region-bytes=<n>`, the issuer's plan.
    pub(super) fn line(&self) -> String {
        let holders: Vec<String> = self.holders.iter().map(|nonce| hex(*nonce)).collect();
        let plan = self.plan.map_or(String::new(), |plan| {
            let (trials, controls, bytes) = (plan.trials, plan.controls, plan.region_bytes);
            format!(" trials={trials} controls={controls} region-bytes={bytes}")
        });
        format!(
            "WORD {} {} seed={} holder={} issuer={} read={}{plan}",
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
        let read = [Word::Here, Word::Apart, Word::Seen]
            .into_iter()
            .find(|word| word.name() == read)?;
        // A plan stands behind the word whole or not at all: its three members in their order.
        let plan = match parts.next() {
            None => None,
            Some(trials) => {
                let trials = trials.strip_prefix("trials=")?.parse().ok()?;
                let controls = parts.next()?.strip_prefix("controls=")?.parse().ok()?;
                let region_bytes = parts.next()?.strip_prefix("region-bytes=")?;
                Some(Plan {
                    trials,
                    controls,
                    region_bytes: region_bytes.parse().ok()?,
                })
            }
        };
        let word = Self {
            trial,
            seed: number(seed)?,
            holders: holders?,
            issuer: number(issuer)?,
            read,
            plan,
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
pub(super) fn look(dir: &Path, own: (u64, u64), trial: u32) -> Looked {
    let suffix = format!(".word-{trial}");
    let named = |entry: std::io::Result<std::fs::DirEntry>| {
        let name = entry.ok()?.file_name().into_string().ok()?;
        let word = name.starts_with("fence-premise.issuer.") && name.ends_with(&suffix);
        word.then_some(name)
    };
    let listed = std::fs::read_dir(dir).into_iter().flatten();
    let mut names: Vec<String> = listed.filter_map(named).collect();
    names.sort();
    let mut looked = Looked::default();
    for name in names {
        let read = crate::bind::Mappings::read_bytes(&dir.join(&name), WORD_BYTES, |_| true);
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
