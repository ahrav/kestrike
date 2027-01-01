//! The decision to start one deploy wave, or to roll a zone back, as a text file, and the [`Authorization`] that the
//! gate takes from such a file.
//!
//! The file of a start decision, one `key=value` a line, each line ended by a line feed:
//!
//! ```text
//! wave-decision=1
//! kind=start
//! zone=7
//! color=2
//! release=41
//! target=<64 lowercase hexadecimal digits>
//! release-sha256=<64>
//! rollback=<64>
//! receipt-sha256=<64>
//! register-sha256=<64>
//! launch-agent=<name>
//! change-author=<name>
//! issued=<seconds since 1970>
//! until=<seconds since 1970>
//! ```
//!
//! `release-sha256` is the SHA-256 of the release's own text ([`release_text`]). `rollback` is the SHA-256 of the
//! file of the rollback decision that stands beside a start, or `none` for a release with no way back.
//! `receipt-sha256` and `register-sha256` name the readiness receipt and its exception register. A rollback decision
//! states `kind=rollback`, `color=any` and `rollback=none`: it covers each color of its release's order.
//!
//! - ONE-ENCODING: each statement that [`Authorization::read`] accepts has one spelling, of at most
//!   [`DECISION_BYTES`] bytes. The reader refuses an absent, a further, a repeated or a reordered line, an uppercase
//!   digit, a leading zero and an absent last line feed. A name is 1 to 128 printable ASCII characters with no space.
//!   The tests' writer gives that spelling for a statement that the reader accepts, and it also writes one that the
//!   reader refuses.
//! - ONE-VERSION: version 1 is the one version. Another number is refused by that number and never read as version 1.
//! - ONE-CONSTRUCTOR: [`Authorization::read`] alone makes an [`Authorization`] in a build that ships. The fields are
//!   private to this module, so no caller states one that a file did not.
//! - NO-PERMISSION: anyone can write a well-formed file, so a read permits nothing. The gate compares the file's
//!   SHA-256 with the one that the tick's fleet directory names (DECIDED in [`gate`](super::gate)). Another receipt,
//!   register, agent, author or time is another file with another SHA-256.
//! - READ-ONCE: [`Authorization::read`] takes the wall clock once, beside the gate's clock. From then on the gate
//!   compares its own clock alone, so a later step of the wall clock moves no end.
//!
//! The receipt, the register, the agent and the author mean nothing to this crate: the program that makes the
//! decision judges them.

#[cfg(test)]
use std::fmt;

use sha2::{Digest, Sha256};

use super::formats::Family;
use super::gate::{Release, Wave};
use super::print::Entry;
use crate::bind::canonical_number;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::directory::Color;
use crate::version;

/// The most bytes of a decision file.
pub const DECISION_BYTES: usize = 4096;

const VERSION: u32 = 1;
const NAME_BYTES: usize = 128;

/// What a decision is for. A decision of one kind is none of the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Start,
    Rollback,
}

/// Why [`Authorization::read`] took no authorization from a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionRefusal {
    /// The file holds more than [`DECISION_BYTES`] bytes.
    Length,
    /// The file states this version, and the reader takes version 1 alone.
    Version(u32),
    /// The first line, counted from 1, that is not in its one form, whatever stands behind it (ONE-ENCODING).
    Line(usize),
    /// The decision names another zone than the wave's, or a start names another color.
    Wave,
    /// The wall clock reads below the decision's time of issue.
    Early,
    /// The wall clock reads at or above the decision's end.
    Ended,
}

/// The fields of a decision file, in the file's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Statement<'a> {
    pub(crate) kind: Kind,
    pub(crate) zone: Zone,
    /// The one color of a start; `None` for a rollback.
    pub(crate) color: Option<Color>,
    pub(crate) release: u64,
    pub(crate) target: [u8; 32],
    pub(crate) descriptor: [u8; 32],
    pub(crate) rollback: Option<[u8; 32]>,
    pub(crate) receipt: [u8; 32],
    pub(crate) register: [u8; 32],
    pub(crate) launch_agent: &'a str,
    pub(crate) change_author: &'a str,
    pub(crate) issued_s: u64,
    pub(crate) until_s: u64,
}

/// The lines of a decision file that are not read yet, with the number of the last one that was.
struct Lines<'a> {
    rest: &'a str,
    at: usize,
}

impl<'a> Lines<'a> {
    /// What `read` takes from the value of the next line, which states `key` and ends with a line feed.
    fn next<T>(
        &mut self,
        key: &str,
        read: impl FnOnce(&'a str) -> Option<T>,
    ) -> Result<T, DecisionRefusal> {
        self.at += 1;
        let refused = DecisionRefusal::Line(self.at);
        let (line, rest) = self.rest.split_once('\n').ok_or(refused)?;
        self.rest = rest;
        let value = line
            .strip_prefix(key)
            .and_then(|tail| tail.strip_prefix('='));
        value.and_then(read).ok_or(refused)
    }
}

fn number<T: std::str::FromStr + ToString>(value: &str) -> Option<T> {
    canonical_number(value.as_bytes())
}

fn name(value: &str) -> Option<&str> {
    let named = (1..=NAME_BYTES).contains(&value.len());
    (named && value.bytes().all(|byte| byte.is_ascii_graphic())).then_some(value)
}

/// A digest, or `none`.
fn optional(value: &str) -> Option<Option<[u8; 32]>> {
    match value {
        "none" => Some(None),
        digest => version::digest(digest).map(Some),
    }
}

impl<'a> Statement<'a> {
    /// The fields of the file `bytes` (ONE-ENCODING). Each line has one key and each value one spelling, so one set of
    /// fields has one file. The lines are those of the longest start of `bytes` that is UTF-8 text, so a line that
    /// holds another byte has no end there and is refused by itself.
    fn read(bytes: &'a [u8]) -> Result<Self, DecisionRefusal> {
        if bytes.len() > DECISION_BYTES {
            return Err(DecisionRefusal::Length);
        }
        let text = bytes.utf8_chunks().next().map_or("", |chunk| chunk.valid());
        let mut lines = Lines { rest: text, at: 0 };
        let version = lines.next("wave-decision", number)?;
        if version != VERSION {
            return Err(DecisionRefusal::Version(version));
        }
        let kind = lines.next("kind", |value| match value {
            "start" => Some(Kind::Start),
            "rollback" => Some(Kind::Rollback),
            _ => None,
        })?;
        let statement = Self {
            kind,
            zone: Zone(lines.next("zone", number)?),
            color: lines.next("color", |value| match kind {
                Kind::Start => number(value).map(|color| Some(Color(color))),
                Kind::Rollback => (value == "any").then_some(None),
            })?,
            release: lines.next("release", number)?,
            target: lines.next("target", version::digest)?,
            descriptor: lines.next("release-sha256", version::digest)?,
            rollback: lines.next("rollback", |value| {
                optional(value).filter(|named| kind == Kind::Start || named.is_none())
            })?,
            receipt: lines.next("receipt-sha256", version::digest)?,
            register: lines.next("register-sha256", version::digest)?,
            launch_agent: lines.next("launch-agent", name)?,
            change_author: lines.next("change-author", name)?,
            issued_s: lines.next("issued", number)?,
            until_s: lines.next("until", number)?,
        };
        match lines.rest {
            "" if text.len() == bytes.len() => Ok(statement),
            _ => Err(DecisionRefusal::Line(lines.at + 1)),
        }
    }
}

fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The text of a whole release, whose SHA-256 a decision states as `release-sha256`:
///
/// ```text
/// wave-release=1
/// release=41
/// target=<64 lowercase hexadecimal digits>
/// configuration=<64>
/// policy=3
/// colors=2,5
/// ```
///
/// `colors` lists the colors in the release's order. Behind it stands each listed build's format set in the form of
/// [`print`](super::print), ascending by the build's digest.
pub(crate) fn release_text(release: &Release) -> String {
    let colors: Vec<String> = (release.colors.iter())
        .map(|color| color.0.to_string())
        .collect();
    let mut text = format!(
        "wave-release=1\nrelease={}\ntarget={}\nconfiguration={}\npolicy={}\ncolors={}\n",
        release.id,
        hex(&release.target),
        hex(&release.configuration),
        release.policy,
        colors.join(","),
    );
    let mut formats: Vec<_> = release.formats.iter().collect();
    formats.sort_by_key(|(digest, _)| *digest);
    for (digest, set) in formats {
        let rows = Family::ALL.map(|family| (format!("{family:?}"), set.versions(family)));
        let (digest, rows) = (*digest, rows.into());
        text.push_str(&Entry { digest, rows }.to_string());
    }
    text
}

/// The authorization of one wave toward one release, taken from a decision file and valid while the gate's clock
/// reads below its end.
///
/// A caller makes none from its fields:
///
/// ```compile_fail,E0451
/// use kestrike::failover::rollout::{Authorization, Wave};
/// fn forge(read: Authorization, wave: Wave) -> Authorization {
///     Authorization { wave, ..read }
/// }
/// ```
///
/// and the constructor that the crate's tests use stands in no build that ships:
///
/// ```compile_fail,E0599
/// let _ = kestrike::failover::rollout::Authorization::made;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Authorization {
    wave: Wave,
    kind: Kind,
    release: u64,
    target: [u8; 32],
    descriptor: [u8; 32],
    rollback: Option<[u8; 32]>,
    /// The SHA-256 of the file.
    digest: [u8; 32],
    issued_s: u64,
    until_us: u64,
}

impl Authorization {
    /// The authorization of `wave` that the decision file `bytes` gives. `wall_us` is the wall clock in microseconds
    /// since 1970 and `now_us` the clock of the gate that will decide the command, both of one reading. The
    /// authorization ends at `until_us` on the gate's clock, or at the decision's own end where that comes first.
    ///
    /// # Errors
    ///
    /// The first [`DecisionRefusal`] that holds, in the order of its variants.
    pub fn read(
        bytes: &[u8],
        wave: Wave,
        until_us: u64,
        wall_us: u64,
        now_us: u64,
    ) -> Result<Self, DecisionRefusal> {
        let stated = Statement::read(bytes)?;
        if stated.zone != wave.zone || stated.color.is_some_and(|color| color != wave.color) {
            return Err(DecisionRefusal::Wave);
        }
        // A file may state any `u64` of seconds, whose microseconds a `u64` does not hold.
        let stated_us = |seconds: u64| u128::from(seconds) * 1_000_000;
        let (wall_us, end_us) = (u128::from(wall_us), stated_us(stated.until_s));
        if wall_us < stated_us(stated.issued_s) {
            return Err(DecisionRefusal::Early);
        }
        if wall_us >= end_us {
            return Err(DecisionRefusal::Ended);
        }
        let left_us = u64::try_from(end_us - wall_us).unwrap_or(u64::MAX);
        Ok(Self {
            wave,
            kind: stated.kind,
            release: stated.release,
            target: stated.target,
            descriptor: stated.descriptor,
            rollback: stated.rollback,
            digest: Sha256::digest(bytes).into(),
            issued_s: stated.issued_s,
            until_us: until_us.min(now_us.saturating_add(left_us)),
        })
    }

    pub fn wave(&self) -> Wave {
        self.wave
    }

    /// The end on the gate's clock.
    pub fn until_us(&self) -> u64 {
        self.until_us
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub(super) fn target(&self) -> &[u8; 32] {
        &self.target
    }

    /// The SHA-256 of the decision's file, by which a fleet directory names it.
    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    /// The SHA-256 of the rollback decision that a start states beside it.
    pub fn rollback(&self) -> Option<[u8; 32]> {
        self.rollback
    }

    /// The decision's time of issue, in seconds since 1970.
    pub fn issued_s(&self) -> u64 {
        self.issued_s
    }

    /// Whether the decision was made for `release`: its id, its target and its whole text.
    pub fn describes(&self, release: &Release) -> bool {
        self.release == release.id
            && self.target == release.target
            && self.descriptor == <[u8; 32]>::from(Sha256::digest(release_text(release)))
    }
}

#[cfg(test)]
impl fmt::Display for Statement<'_> {
    /// The file of the statement, in the one spelling that the reader takes. The statement is not checked: one that the
    /// reader refuses is written as well.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            Kind::Start => "start",
            Kind::Rollback => "rollback",
        };
        let color = self
            .color
            .map_or("any".to_owned(), |color| color.0.to_string());
        let rollback = self
            .rollback
            .map_or("none".to_owned(), |digest| hex(&digest));
        writeln!(
            f,
            "wave-decision={VERSION}\nkind={kind}\nzone={}",
            self.zone.0
        )?;
        writeln!(f, "color={color}\nrelease={}", self.release)?;
        writeln!(f, "target={}", hex(&self.target))?;
        writeln!(f, "release-sha256={}", hex(&self.descriptor))?;
        writeln!(f, "rollback={rollback}")?;
        writeln!(f, "receipt-sha256={}", hex(&self.receipt))?;
        writeln!(f, "register-sha256={}", hex(&self.register))?;
        writeln!(f, "launch-agent={}", self.launch_agent)?;
        writeln!(f, "change-author={}", self.change_author)?;
        writeln!(f, "issued={}\nuntil={}", self.issued_s, self.until_s)
    }
}

/// The digest by which the tests' directories name every start decision that [`Authorization::made`] gives.
#[cfg(test)]
pub(crate) const MADE_START: [u8; 32] = [0xA5; 32];
/// The same for every rollback decision.
#[cfg(test)]
pub(crate) const MADE_ROLLBACK: [u8; 32] = [0xB4; 32];

/// `read` under the digest `digest`, in the place of its file's own.
#[cfg(test)]
pub(crate) fn named(mut read: Authorization, digest: [u8; 32]) -> Authorization {
    read.digest = digest;
    read
}

#[cfg(test)]
impl Statement<'_> {
    /// A decision of `kind` for `release`, issued at `issued_s`, with no end and, for a start, no way back.
    pub(crate) fn of(kind: Kind, release: &Release, wave: Wave, issued_s: u64) -> Self {
        let descriptor = Sha256::digest(release_text(release)).into();
        Self::toward(
            kind,
            (release.id, release.target, descriptor),
            wave,
            issued_s,
        )
    }

    /// [`Statement::of`] for the release of this id, target and descriptor.
    fn toward(
        kind: Kind,
        (release, target, descriptor): (u64, [u8; 32], [u8; 32]),
        wave: Wave,
        issued_s: u64,
    ) -> Self {
        Self {
            kind,
            zone: wave.zone,
            color: (kind == Kind::Start).then_some(wave.color),
            release,
            target,
            descriptor,
            rollback: None,
            receipt: [0x61; 32],
            register: [0x62; 32],
            launch_agent: "launch",
            change_author: "author",
            issued_s,
            until_s: u64::MAX,
        }
    }

    /// The authorization of `wave`, with the end `until_us`, that the statement's file gives at its time of issue.
    pub(crate) fn taken(&self, wave: Wave, until_us: u64) -> Authorization {
        let (file, wall_us) = (self.to_string(), self.issued_s * 1_000_000);
        Authorization::read(file.as_bytes(), wave, until_us, wall_us, 0)
            .expect("the tests' decision reads")
    }
}

#[cfg(test)]
impl Authorization {
    /// The authorization of a start decision written for `release` and read back, with the end `until_us`. Each call
    /// issues its decision one second behind the one before it on this thread. The result stands under
    /// [`MADE_START`], which the tests' directories name, so a test that is not about those names states none. A case
    /// of the names reads a file of its own.
    pub(crate) fn made(release: &Release, wave: Wave, until_us: u64) -> Self {
        thread_local! {
            static ISSUED: std::cell::Cell<u64> = const { std::cell::Cell::new(4_000_000_000) };
        }
        let issued_s = ISSUED.replace(ISSUED.get() + 1);
        let decision = Statement::of(Kind::Start, release, wave, issued_s);
        named(decision.taken(wave, until_us), MADE_START)
    }

    /// The authorization of a rollback decision written for the same release and read back for the same wave and end,
    /// under [`MADE_ROLLBACK`]. Each call states one time of issue, so two of them for one release, wave and end are
    /// reads of one file.
    pub(crate) fn returning(self) -> Self {
        let release = (self.release, self.target, self.descriptor);
        let decision = Statement::toward(Kind::Rollback, release, self.wave, 4_000_000_000);
        named(decision.taken(self.wave, self.until_us), MADE_ROLLBACK)
    }

    /// Sets the end `until_us` on a decision of the tests, whose own end is far away, and reads no file again.
    pub(crate) fn ending(mut self, until_us: u64) -> Self {
        self.until_us = until_us;
        self
    }
}

#[cfg(test)]
impl super::gate::Command {
    /// A `Start` or a `Rollback` under a decision issued now for the release that it holds.
    pub(crate) fn reapproved(mut self) -> Self {
        let back = matches!(self, Self::Rollback { .. });
        let (Self::Start {
            release,
            authorization,
            ..
        }
        | Self::Rollback {
            release,
            authorization,
            ..
        }) = &mut self
        else {
            return self;
        };
        let made = Authorization::made(release, authorization.wave, authorization.until_us);
        *authorization = if back { made.returning() } else { made };
        self
    }
}
