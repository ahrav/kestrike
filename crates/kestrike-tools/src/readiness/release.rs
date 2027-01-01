//! The reader of one release's text, the file whose SHA-256 a decision states as `release-sha256`.
//! `release_text` of `crates/kestrike/src/failover/rollout/decision.rs` writes the text, each line
//! ended by a line feed:
//!
//! ```text
//! wave-release=1
//! release=41
//! target=<64 lowercase hexadecimal digits>
//! configuration=<64>
//! policy=3
//! colors=2,5
//! format-set=1
//! executable-sha256=<64>
//! family=<name> reads=<low>-<high> writes=<low>-<high>
//! ```
//!
//! ONE-SPELLING: [`Release::read`] takes the six lines in this order and behind them no format set,
//! one or several, each in the form of a program's print ([`rows`]) and ascending by its digest. It
//! refuses a number with a sign or a leading zero, an uppercase digit, a further line and an absent
//! last line feed. The gate writes the text of the release that it is given and compares the
//! digests, so a text that this reader takes wrongly is refused there.
//!
//! The reader knows no family: it takes any name of ASCII letters and digits.

use std::str::FromStr;

use crate::hit_gate::Refusal;
use crate::python::hexdigest;
use crate::text::text;
use crate::tools::build_record::rows;

/// What a decision states of a release, and the colors that the release orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub id: u64,
    /// The SHA-256 of the executable that a wave restarts a host's owner on.
    pub target: String,
    pub colors: Vec<u16>,
    /// The SHA-256 of the whole text.
    pub sha256: String,
}

/// The number that `text` spells in decimal digits, with no sign and no leading zero.
pub(super) fn number<T: FromStr + ToString>(text: &str) -> Option<T> {
    let number: T = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

fn digest(text: &str) -> Option<&str> {
    let hexadecimal = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    (text.len() == 64 && text.bytes().all(hexadecimal)).then_some(text)
}

/// The lines of the file `what` that are not read yet, and the number of the last one that was.
struct Lines<'a> {
    what: &'a str,
    rest: &'a str,
    at: usize,
}

impl<'a> Lines<'a> {
    /// What `read` takes from the value of the next line, which states `key`.
    fn next<T>(
        &mut self,
        key: &str,
        read: impl FnOnce(&'a str) -> Option<T>,
    ) -> Result<T, Refusal> {
        self.at += 1;
        let (line, rest) = self.rest.split_once('\n').unwrap_or_default();
        self.rest = rest;
        let value = line
            .strip_prefix(key)
            .and_then(|tail| tail.strip_prefix('='));
        value
            .and_then(read)
            .ok_or_else(|| self.refused("line", self.at))
    }

    /// Takes the next format set, whose digest stands above `last`, and returns its digest.
    fn set(&mut self, last: &str) -> Result<&'a str, Refusal> {
        let end = (self.rest.find("\nformat-set=")).map_or(self.rest.len(), |at| at + 1);
        let (set, rest) = self.rest.split_at(end);
        let build = set
            .strip_prefix("format-set=1\nexecutable-sha256=")
            .and_then(|tail| digest(tail.get(..64)?))
            .filter(|build| *build > last && rows(set, build).is_some())
            .ok_or_else(|| self.refused("the format set at line", self.at + 1))?;
        self.at += set.lines().count();
        self.rest = rest;
        Ok(build)
    }

    fn refused(&self, part: &str, at: usize) -> Refusal {
        let what = self.what;
        Refusal::refused(text!(
            "the ",
            what,
            " is no text of a release: ",
            part,
            " ",
            at,
            " is not in its one form and place"
        ))
    }
}

impl Release {
    /// The release that the file `what` with the bytes `data` holds (ONE-SPELLING).
    ///
    /// # Errors
    ///
    /// The refusal of the first line, or of the first format set, that is not in its form and place.
    /// A file that is no UTF-8 text is refused at the first line that is none.
    pub fn read(data: &[u8], what: &str) -> Result<Self, Refusal> {
        let text = data.utf8_chunks().next().map_or("", |chunk| chunk.valid());
        let mut lines = Lines {
            what,
            rest: text,
            at: 0,
        };
        lines.next("wave-release", |form| (form == "1").then_some(()))?;
        let id = lines.next("release", number)?;
        let target = lines.next("target", digest)?.to_owned();
        lines.next("configuration", digest)?;
        lines.next("policy", number::<u32>)?;
        let colors = lines.next("colors", |listed| listed.split(',').map(number).collect())?;
        let mut last = "";
        while !lines.rest.is_empty() {
            last = lines.set(last)?;
        }
        if text.len() < data.len() {
            return Err(lines.refused("line", lines.at + 1));
        }
        Ok(Self {
            id,
            target,
            colors,
            sha256: hexdigest(data),
        })
    }
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
