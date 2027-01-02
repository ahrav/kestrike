//! `Case::verdict` names the first rule an exercise's answers fail, judged against the pattern, the ledger and the open record of the judged start.

use std::collections::HashMap;

use super::inputs::Launch;
use super::ledger::{Ledger, Line, named};
use super::ops::{Op, Outcome};
use super::owner::{FORM, Opened, label};
use super::pattern::{Act, Pattern};
use crate::storage::MetadataOutcome;
use crate::storage::recovery::Session;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Plain,
    Replace,
    Return,
    Successor,
    Cut,
}

impl Event {
    pub(crate) fn parse(word: Option<&str>) -> Option<Self> {
        Some(match word {
            None => Self::Plain,
            Some("replace") => Self::Replace,
            Some("return") => Self::Return,
            Some("successor") => Self::Successor,
            Some("cut") => Self::Cut,
            Some(_) => return None,
        })
    }
}

const MEMBERS: usize = 13;

/// Cache records reserve `OPENED_WARM` for `Opened::Warm` and `OPENED_COLD` and `OPENED_FRESH` for `Opened::Cold`.
pub(crate) const OPENED_WARM: &str = "opened warm";
pub(crate) const OPENED_COLD: &str = "opened cold";
pub(crate) const OPENED_FRESH: &str = "opened fresh";
const CACHE_OPENED: [&str; 3] = [OPENED_WARM, OPENED_COLD, OPENED_FRESH];

/// `CACHE_FALLBACKS` are the words the gated owner writes as `fallback` in a refused open record. The parse admits
/// each of them beside a refused open of `Composition::Cache`.
pub(crate) const CACHE_FALLBACKS: [&str; 5] =
    ["dropped", "held", "dropped-log-error", "unknown", "refused"];

/// `Composition` is the owner an open record names by its pair of words, `authority` and `coverage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Composition {
    /// Fixture records use `fixture` for `authority` and `harness` for `coverage`.
    Fixture,
    /// Cache records use `gated` for `authority` and `store` for `coverage`. `named` is the checkpoint note of the
    /// judged start's record. It is `None` until `exercise::composed` reads that record, and then states whether the
    /// store named a checkpoint as that start began.
    Cache { named: Option<bool> },
}

impl Composition {
    fn of(words: (Option<&str>, Option<&str>)) -> Option<Self> {
        match words {
            (Some("fixture"), Some("harness")) => Some(Self::Fixture),
            (Some("gated"), Some("store")) => Some(Self::Cache { named: None }),
            _ => None,
        }
    }

    /// `words` returns the record's `authority` and `coverage` words.
    pub(crate) fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Fixture => ("fixture", "harness"),
            Self::Cache { .. } => ("gated", "store"),
        }
    }
}

/// The owner of a state directory lodges this entry before its first tenure under the shipped clock provider.
pub(crate) const CLOCK_MARK: &str = "cell-clock";

/// The physical-clock provider an open record names. A record with no `clock` member names `Scripted`, and so does a record whose `clock` names the provider `scripted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Clock {
    Scripted,
    /// `Segment` records the shipped provider's verdict on its last pre-open reading. Warm opens also carry a load report.
    Segment(Said, Option<Load>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Said {
    Unread,
    Trusted,
    /// The provider's own cause.
    Untrusted(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) installed: u64,
    pub(crate) omitted: u64,
    pub(crate) cause: Option<String>,
    pub(crate) reason: Option<String>,
}

impl Clock {
    pub(crate) const SEGMENT: &'static str = "segment";
    /// The provider a fixture owner's record names for the made clock, with no reading and no reason.
    pub(crate) const SCRIPTED: &'static str = "scripted";

    pub(crate) fn mark() -> String {
        format!(
            "{}\n",
            serde_json::json!({"form": FORM, "clock": Self::SEGMENT})
        )
    }

    pub(crate) fn members(&self) -> Option<(serde_json::Value, serde_json::Value)> {
        let Self::Segment(said, load) = self else {
            return None;
        };
        let (reading, reason) = match said {
            Said::Unread => ("unread", None),
            Said::Trusted => ("trusted", None),
            Said::Untrusted(reason) => ("untrusted", Some(reason.as_str())),
        };
        let clock =
            serde_json::json!({"provider": Self::SEGMENT, "reading": reading, "reason": reason});
        let load = load.as_ref().map_or(serde_json::Value::Null, |load| {
            serde_json::json!({
                "installed": load.installed,
                "omitted": load.omitted,
                "cause": load.cause,
                "reason": load.reason,
            })
        });
        Some((clock, load))
    }

    /// `stated` reads the `clock` object of a record that states no load: a ready or an end record.
    pub(crate) fn stated(value: &serde_json::Value) -> Option<Self> {
        Self::parse(value, None)
    }

    /// The provider `scripted` reads with a null reading, a null reason and no load, as `Scripted`.
    fn parse(value: &serde_json::Value, load: Option<Load>) -> Option<Self> {
        let object = value.as_object().filter(|object| object.len() == 3)?;
        let (reading, reason) = (object.get("reading")?, object.get("reason")?);
        match object.get("provider")?.as_str()? {
            Self::SEGMENT => {}
            Self::SCRIPTED => {
                let made = reading.is_null() && reason.is_null() && load.is_none();
                return made.then_some(Self::Scripted);
            }
            _ => return None,
        }
        let said = match (reading.as_str()?, reason) {
            ("unread", serde_json::Value::Null) => Said::Unread,
            ("trusted", serde_json::Value::Null) => Said::Trusted,
            ("untrusted", reason) => Said::Untrusted(reason.as_str()?.to_owned()),
            _ => return None,
        };
        Some(Self::Segment(said, load))
    }
}

fn loaded(value: &serde_json::Value) -> Option<Option<Load>> {
    let Some(object) = value.as_object() else {
        return value.is_null().then_some(None);
    };
    let text = |key: &str| match object.get(key)? {
        serde_json::Value::Null => Some(None),
        text => text.as_str().map(|text| Some(text.to_owned())),
    };
    let count = |key: &str| object.get(key)?.as_u64();
    let load = Load {
        installed: count("installed")?,
        omitted: count("omitted")?,
        cause: text("cause")?,
        reason: text("reason")?,
    };
    (object.len() == 4).then_some(Some(load))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opening {
    pub(crate) open: Opened,
    pub(crate) reason_code: String,
    pub(crate) generation: Option<u64>,
    pub(crate) session: Option<u64>,
    pub(crate) owner_file: bool,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) format_version: u16,
    pub(crate) composition: Composition,
    pub(crate) clock: Clock,
}

impl Opening {
    /// `parse` requires the exact `serde_json::to_string` representation of an object followed by one line feed. Required members: `authority`, `coverage`, `cycle`, `fallback`, `form`, `format_version`, `generation`, `open`, `ordinal`, `owner_file`, `reason_code`, `run`, `session`. Optional members: `launch`, `warm_reads_peak`, `format_id`, and `clock` with `load`. A warm `Composition::Fixture` open permits `format_id` as [`unstated`](super::owner::unstated) builds it for a nonzero ID. `launch` must contain 32 lowercase hexadecimal digits. A cold or refused open permits `warm_reads_peak: null`, and a warm open permits an integer in `1..=u32::MAX`. `clock` and `load` must appear together and satisfy [`Clock::parse`] and [`loaded`]; beside the fixture pair they appear with `clock_ahead` and `host`, which satisfy [`owned_members`](super::hosted::owned_members), and beside the gated pair without them; a record with none of the four yields [`Clock::Scripted`]. `ordinal` must be a positive integer, and the record must satisfy `consistent`. A cold `Composition::Fixture` open with an owner file requires `fallback: "harness"`. A refused `Composition::Cache` open permits null or a value from `CACHE_FALLBACKS`. All other opens require `fallback: null`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let line = text.strip_suffix('\n')?;
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        if serde_json::to_string(&value).ok().as_deref() != Some(line) {
            return None;
        }
        let object = value.as_object()?;
        if object.get("form")?.as_u64()? != FORM {
            return None;
        }
        let format_version = u16::try_from(object.get("format_version")?.as_u64()?).ok()?;
        let word = |key: &str| object.get(key).and_then(|value| value.as_str());
        let composition = Composition::of((word("authority"), word("coverage")))?;
        let launch = match object.get("launch") {
            None => Some(0),
            Some(launch) => (launch.as_str()).filter(|id| Launch::formed(id)).map(|_| 1),
        };
        let warm = word("open") == Some("warm");
        let peak = match object.get("warm_reads_peak") {
            None => Some(0),
            Some(serde_json::Value::Null) => (!warm).then_some(1),
            Some(peak) => (peak.as_u64())
                .filter(|peak| warm && (1..=u64::from(u32::MAX)).contains(peak))
                .map(|_| 1),
        };
        let format = match object.get("format_id") {
            None => Some(0),
            Some(stated) => (stated.get("volume").and_then(|read| read.as_str()))
                .and_then(|read| u128::from_str_radix(read, 16).ok())
                .filter(|&read| read != 0 && *stated == super::owner::unstated(read))
                .filter(|_| warm && composition == Composition::Fixture)
                .map(|_| 1),
        };
        let clock = match (object.get("clock"), object.get("load")) {
            (None, None) => Some((Clock::Scripted, 0)),
            (Some(clock), Some(load)) => {
                loaded(load).and_then(|load| Clock::parse(clock, load).map(|clock| (clock, 2)))
            }
            _ => None,
        };
        let (clock, clocked) = clock?;
        // The cell's own owner states its clock with two members more, and no other owner states either.
        let fixture = composition == Composition::Fixture;
        let owned = match (object.get("clock_ahead"), object.get("host")) {
            (None, None) if !fixture || clocked == 0 => Some(0),
            (Some(ahead), Some(host)) if fixture && clocked == 2 => {
                super::hosted::owned_members(&clock, ahead, host).then_some(2)
            }
            _ => None,
        };
        let clocked = clocked + owned?;
        let optional = launch
            .zip(peak)
            .zip(format)
            .map(|((launch, peak), format)| launch + peak + format + clocked);
        if optional.map(|optional| MEMBERS + optional) != Some(object.len()) {
            return None;
        }
        object
            .get("ordinal")?
            .as_u64()
            .filter(|ordinal| *ordinal != 0)?;
        let number = |key: &str| match object.get(key)? {
            serde_json::Value::Null => Some(None),
            value => value.as_u64().map(Some),
        };
        let open = match object.get("open")?.as_str()? {
            "cold" => Opened::Cold,
            "warm" => Opened::Warm,
            "refused" => Opened::Refused,
            _ => return None,
        };
        let (generation, session) = (number("generation")?, number("session")?);
        let owner_file = object.get("owner_file")?.as_bool()?;
        let fallen = |value: &serde_json::Value| {
            let word = value.as_str();
            open == Opened::Refused && word.is_some_and(|word| CACHE_FALLBACKS.contains(&word))
        };
        let fallback = match (object.get("fallback")?, composition) {
            (serde_json::Value::Null, _) => false,
            (value, Composition::Fixture) if value.as_str() == Some("harness") => true,
            (value, Composition::Cache { .. }) if fallen(value) => false,
            _ => return None,
        };
        let opening = Self {
            open,
            reason_code: object.get("reason_code")?.as_str()?.to_owned(),
            generation,
            session,
            owner_file,
            run: object.get("run")?.as_str()?.to_owned(),
            cycle: object.get("cycle")?.as_u64()?,
            format_version,
            composition,
            clock,
        };
        (fallback == opening.fallback() && opening.consistent()).then_some(opening)
    }

    fn fallback(&self) -> bool {
        self.open == Opened::Cold && self.owner_file
    }

    /// `unread` is true for a warm or cold open of `Composition::Cache` whose checkpoint note is `None`:
    /// `exercise::composed` has not read the gated start's record of the open's start.
    pub(crate) fn unread(&self) -> bool {
        self.open != Opened::Refused && self.composition == (Composition::Cache { named: None })
    }

    pub(crate) fn emptied(&self) -> bool {
        self.open == Opened::Warm && matches!(self.clock, Clock::Segment(Said::Untrusted(_), _))
    }

    /// Parsed and caller-built open records must satisfy the same cross-field invariants.
    pub(crate) fn consistent(&self) -> bool {
        let sessions = match (self.generation, self.session) {
            (Some(generation), Some(session)) => {
                Session::is_activated(session) && generation == session >> 32
            }
            (None, None) => self.open == Opened::Refused,
            _ => false,
        };
        let code = self.reason_code.as_str();
        let (loaded, reasoned) = match self.composition {
            Composition::Fixture => {
                let plain = self.open != Opened::Refused && !self.fallback();
                let loaded = self.open != Opened::Warm || self.owner_file;
                (loaded, !code.is_empty() && (code == opened()) == plain)
            }
            Composition::Cache { .. } => {
                let reasoned = match self.open {
                    Opened::Warm => code == OPENED_WARM,
                    Opened::Cold => [OPENED_COLD, OPENED_FRESH].contains(&code),
                    Opened::Refused => !code.is_empty() && !CACHE_OPENED.contains(&code),
                };
                (!self.owner_file, reasoned)
            }
        };
        let formed = self.format_version == crate::storage::recovery::BLOCK_VERSION;
        let clocked = match &self.clock {
            Clock::Scripted => true,
            Clock::Segment(said, load) => {
                let warm = self.open == Opened::Warm;
                warm == load.is_some()
                    && !(warm && *said == Said::Unread)
                    && (self.open != Opened::Refused || *said == Said::Unread)
                    && !matches!(said, Said::Untrusted(reason) if reason.is_empty())
            }
        };
        sessions && loaded && reasoned && formed && clocked && named(&self.run)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the cases alone answer `Other`")
)]
pub(crate) enum Answer {
    Hit(Hit),
    Miss,
    Other,
}

/// `Hit` records a returned value's version, its clock reading, and whether its bytes equal the content for `key` under `seed` at `length` bytes. `Case::verdict` requires each hit's `key` to equal its slot index, its `seed` to equal `pattern.seed`, and its `length` to equal `pattern.length(slot)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    key: u64,
    version: u64,
    seed: u64,
    length: usize,
    intact: bool,
    at_us: Option<u64>,
}

impl Hit {
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn intact(&self) -> bool {
        self.intact
    }

    pub(crate) fn at_us(&self) -> Option<u64> {
        self.at_us
    }

    fn checked(&self, pattern: &Pattern, slot: u64) -> bool {
        (self.key, self.seed) == (slot, pattern.seed) && self.length == pattern.length(slot)
    }
}

impl Answer {
    pub(crate) fn hit(
        pattern: &Pattern,
        key: u64,
        version: u64,
        bytes: &[u8],
        at_us: Option<u64>,
    ) -> Self {
        Self::Hit(Hit {
            key,
            version,
            seed: pattern.seed,
            length: pattern.length(key),
            intact: pattern.intact(key, version, bytes),
            at_us,
        })
    }

    /// The owner's error verdict overrides the byte check and sets `intact` to `false`.
    pub(crate) fn judged(self, error: bool) -> Self {
        match self {
            Self::Hit(hit) if error => Self::Hit(Hit {
                intact: false,
                ..hit
            }),
            answer => answer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arm {
    Event,
    Control,
}

impl Arm {
    pub(crate) const WORDS: &str = "event or control";

    pub(crate) fn parse(word: Option<&str>) -> Option<Self> {
        match word {
            None | Some("event") => Some(Self::Event),
            Some("control") => Some(Self::Control),
            Some(_) => None,
        }
    }

    /// `word` returns the `KESTRIKE_CELL_ARM` value for this arm.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Control => "control",
        }
    }
}

/// For an accepted open, `answers[key]` gives the owner's answer for each pattern key. `peer` holds the other cell's records under `successor`, and `boundary` is the takeover boundary rule 6 judges the former owner by.
pub(crate) struct Case<'c> {
    pub(crate) pattern: &'c Pattern,
    pub(crate) ledger: &'c Ledger,
    pub(crate) open: &'c Opening,
    pub(crate) clean: bool,
    pub(crate) answers: &'c [Answer],
    pub(crate) event: Event,
    pub(crate) peer: Option<Peer<'c>>,
    pub(crate) boundary: Option<Boundary<'c>>,
}

/// `Peer` holds the other cell's open record and ledger. A peer ledger with a line starts its pattern at the first line's version; an empty peer ledger starts its pattern at `base`. Rules 1 and 6 read the peer's pattern where the peer is the former owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Peer<'c> {
    pub(crate) open: &'c Opening,
    pub(crate) ledger: &'c Ledger,
    pub(crate) base: u64,
}

/// `Cell` is the name of one of the two cells of a takeover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell<'c>(pub(crate) &'c str);

/// `Tenure` is one cell's open at the exclusion: the cell and its open record's `session`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tenure<'c> {
    pub(crate) cell: Cell<'c>,
    pub(crate) session: u64,
}

/// `Store` classifies the successor's open in relation to the former owner's store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Store {
    /// The successor opened a store and a volume of its own.
    Apart,
    /// On this open, the successor took over the former owner's store on the former owner's volume.
    Carried,
    /// The successor's cell reopens the store it took over from the former owner.
    Reopened,
}

/// One `Takeover` serves cases from either cell. `former` and `successor` identify the tenures at exclusion. `last_seq` records the former ledger's last sequence number at exclusion, and `replies` records the former owner's subsequent reply outcomes. `silent` states that the former left an ask unanswered, and `ended` is the cause and the instant of the former's own end where the product ended its tenure ahead of the exclusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Takeover<'t> {
    pub(crate) former: Tenure<'t>,
    pub(crate) successor: Tenure<'t>,
    pub(crate) last_seq: Option<u64>,
    pub(crate) marked: Option<u64>,
    pub(crate) replies: &'t [(Op, Outcome)],
    pub(crate) store: Store,
    pub(crate) silent: bool,
    pub(crate) ended: Option<(&'t str, &'t str)>,
}

impl<'t> Takeover<'t> {
    /// `boundary` returns the boundary for the case whose own cell is `cell`.
    ///
    /// # Errors
    ///
    /// `boundary` returns `Err` if both tenures name one cell or neither tenure names `cell`.
    pub(crate) fn boundary(&self, cell: Cell<'_>) -> Result<Boundary<'t>, String> {
        if self.former.cell == self.successor.cell {
            return Err("the takeover names one cell as its former and its successor".to_owned());
        }
        let here = if cell == self.former.cell {
            true
        } else if cell == self.successor.cell {
            false
        } else {
            return Err(
                "the takeover names another pair of cells than the judged cell's".to_owned(),
            );
        };
        Ok(Boundary {
            here,
            former: self.former.session,
            successor: Some((self.successor.session, self.store)),
            last_seq: self.last_seq,
            marked: self.marked,
            probed: None,
            replies: self.replies,
            silent: self.silent,
            ended: self.ended,
        })
    }
}

/// `Boundary` is the former owner's exclusion, the instant its authority to acknowledge ends. Every acknowledgment the former owner started has finished by then.
///
/// `here` identifies the former owner: `true` selects the case's own cell; `false` selects the peer. `former` records the former tenure's open record's `session` at exclusion. `successor` records the successor's open record's `session` at exclusion with its store, or `None` for a successor that was refused on a volume one host alone reaches and opened nothing: the former owner's authority stands, and rule 6 holds it to its service behind the refusal. `last_seq` records the former ledger's last sequence number at exclusion, or `None` for an empty ledger. `replies` records the former owner's reply outcomes after exclusion.
///
/// `Some(last_seq)` requires the case to hold the former owner's ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Boundary<'b> {
    here: bool,
    former: u64,
    successor: Option<(u64, Store)>,
    last_seq: Option<u64>,
    marked: Option<u64>,
    probed: Option<Line>,
    replies: &'b [(Op, Outcome)],
    silent: bool,
    ended: Option<(&'b str, &'b str)>,
}

/// `Former` is the evidence rule 6 judges the former owner by behind its exclusion: the replies it gave, or its own end ahead of the exclusion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Former<'b> {
    Answered(&'b [(Op, Outcome)]),
    Ended { cause: &'b str, at: &'b str },
}

impl<'b> Boundary<'b> {
    /// `former` is `None` for a former owner that left an ask unanswered and whose own end the boundary does not state.
    pub(crate) fn former(&self) -> Option<Former<'b>> {
        match (self.silent, self.ended) {
            (false, _) => Some(Former::Answered(self.replies)),
            (true, Some((cause, at))) => Some(Former::Ended { cause, at }),
            (true, None) => None,
        }
    }

    /// At successor refusal, the case's own cell is the former owner for session `former`. When present, `probed` identifies the fill line expected in the former owner's ledger.
    pub(crate) fn refused(
        former: u64,
        last_seq: Option<u64>,
        probed: Option<(u64, u64, u64)>,
        replies: &'b [(Op, Outcome)],
        silent: bool,
    ) -> Self {
        let probed = probed.map(|(seq, key, version)| Line {
            seq,
            op: Op::Fill,
            key,
            version,
            session: former,
        });
        Self {
            here: true,
            former,
            successor: None,
            last_seq,
            marked: last_seq,
            probed,
            replies,
            silent,
            ended: None,
        }
    }

    pub(crate) fn witnessed(&self, ledger: &Ledger) -> bool {
        let at = |line: &Line| usize::try_from(line.seq).ok();
        let held = |line: &Line| at(line).and_then(|at| ledger.lines.get(at)) == Some(line);
        self.successor.is_some() || self.probed.as_ref().is_some_and(held)
    }

    fn store(&self) -> Option<Store> {
        self.successor.map(|(_, store)| store)
    }

    fn behind(&self, line: &Line) -> bool {
        self.last_seq.is_none_or(|last| line.seq > last)
    }

    /// Each line's `seq` equals its index in an admitted ledger. With `former` of `None`, `held` accepts a `last_seq` of `None` alone.
    fn held(&self, former: Option<&Ledger>) -> bool {
        let lines = former.map_or(0, |former| former.lines.len() as u64);
        (self.last_seq.iter().chain(&self.marked)).all(|at| *at < lines)
    }

    pub(crate) fn unmarked_where_held(self, own: &Ledger) -> Self {
        match self.here && self.held(Some(own)) {
            true => Self {
                last_seq: None,
                marked: None,
                ..self
            },
            false => self,
        }
    }

    fn produced(&self) -> bool {
        (self.replies.iter()).all(|(op, outcome)| match outcome {
            Outcome::Hit | Outcome::Miss | Outcome::Mismatched => *op == Op::Get,
            Outcome::Acked => *op != Op::Get,
            Outcome::Refused | Outcome::Error => true,
        })
    }

    pub(crate) fn late(&self) -> bool {
        (self.replies.iter()).any(|(_, outcome)| {
            matches!(outcome, Outcome::Acked | Outcome::Hit | Outcome::Mismatched)
        })
    }
}

/// `Six` names the part of rule 6 that fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Six {
    /// Rule 6 requires a peer whose open and the owner's open name distinct sessions; `Opened::Refused` disqualifies either open.
    Peer,
    /// Rule 6 requires a takeover boundary to judge the former owner's acts.
    BoundaryAbsent,
    /// After the boundary, the former ledger records a line, or the former owner acknowledges an operation or ends an `Op::Get` as a hit or a mismatched read.
    Late,
    /// The former owner left an ask unanswered past the boundary, and the boundary states no end of its tenure by the product ahead of it.
    Silent,
    /// Rule 6 requires former line sessions below the successor's open session, successor line sessions above the former's open session and every former line's session, and hits answered by the successor's cell alone.
    Sessions,
    /// Behind a refused successor, the former owner answered its fill with another reply than an acknowledgment or its get with another reply than a hit.
    Unserved,
    /// Behind a refused successor, the judged open is another than the former owner's open at the refusal.
    Restarted,
    /// Behind a refused successor, the ledger's first line past the boundary is no fill under the former owner's session.
    Unledgered,
    /// The version floor is the highest version among the former ledger's lines and the former pattern's first act past those lines. Rule 6 fails with `Version` when a line of the successor's ledger, or an act of the pattern of a successor case, has a version at or below the floor.
    Version,
    Covered,
}

/// `Stood` is the successor's answer for a key the former owner invalidated: a miss, a hit at a later version, or a hit at or below the invalidated version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stood {
    Miss,
    Later,
    Stale,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Inherited {
    pub(crate) owed: u64,
    pub(crate) hit: u64,
    pub(crate) missed: Vec<u64>,
    pub(crate) excused: Vec<u64>,
}

impl Stood {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Miss => "miss",
            Self::Later => "later",
            Self::Stale => "stale",
        }
    }
}

/// `Case::verdict` and `exercise::judged_under` refuse an open that `Opening::unread` reads true for with `UNREAD`.
/// `judged_under` asks `boundary::given` first, so an unread open whose scene holds a part of a successor's event,
/// peer and boundary reads `GATED_SUCCESSOR`, or `boundary::UNMARKED` where the boundary alone is missing.
pub(crate) const UNREAD: &str = "the judged open's gated start's record is unread";

fn fixture_returned(code: &str) -> bool {
    code == label(&MetadataOutcome::StaleSession) || code == super::returned::SUPERSEDED
}

/// `Order` states what the ledger shows of a refused open that rule 5 passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// The ledger holds a line of a later generation than the open record's, and the open record's session
    /// stands below that line's.
    Shown,
    /// Every ledger line's generation is at or below the open record's, or the open record's generation is null.
    Unshown,
}

impl Order {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Unshown => "unshown",
        }
    }
}

/// `Opening::parse` requires `reason_code` to equal `opened()` for warm opens and cold opens with no fallback.
fn opened() -> String {
    format!("{:?}", crate::failover::report::Metadata::Open)
}

/// `matched` returns the length of the prefix where ledger lines and pattern acts agree on `(op, key, version)`, and the iterator over the pattern's acts past that prefix.
fn matched<'p>(
    pattern: &'p Pattern,
    ledger: &Ledger,
) -> (usize, impl Iterator<Item = Act> + use<'p>) {
    let mut acts = pattern.steps().peekable();
    let written = (ledger.lines.iter())
        .take_while(|line| {
            let equal =
                |act: &Act| (line.op, line.key, line.version) == (act.op, act.key, act.version);
            acts.next_if(equal).is_some()
        })
        .count();
    (written, acts)
}

/// `refills` returns `true` if every line after the first `written` is a fill and the last line for its key among the first `written` is a fill at the same version.
fn refills(ledger: &Ledger, written: usize) -> bool {
    let (matched, tail) = ledger.lines.split_at(written);
    if tail.is_empty() {
        return true;
    }
    let last: HashMap<u64, (Op, u64)> = (matched.iter())
        .map(|line| (line.key, (line.op, line.version)))
        .collect();
    (tail.iter())
        .all(|line| line.op == Op::Fill && last.get(&line.key) == Some(&(Op::Fill, line.version)))
}

pub(crate) fn follows(pattern: &Pattern, ledger: &Ledger) -> bool {
    refills(ledger, matched(pattern, ledger).0)
}

pub(crate) fn unwritten(pattern: &Pattern, ledger: &Ledger) -> Option<Act> {
    matched(pattern, ledger).1.next()
}

#[cfg(test)]
pub(crate) fn unjudged(pattern: &Pattern, ledger: &Ledger) -> Option<u64> {
    unwritten(pattern, ledger).map(|act| act.key)
}

#[cfg(test)]
pub(crate) fn filled(ledger: &Ledger, key: u64) -> Option<u64> {
    (ledger.last(key)).and_then(|line| (line.op == Op::Fill).then_some(line.version))
}

/// The checker requires nondecreasing sessions in the case's ledger and in any peer ledger.
fn rising(ledger: &Ledger) -> bool {
    (ledger.lines.windows(2)).all(|pair| pair[0].session <= pair[1].session)
}

fn demanded(open: &Opening, clean: bool, event: Event) -> bool {
    (clean || open.owner_file) && event != Event::Replace
}

fn warm_owed(open: &Opening, clean: bool, event: Event) -> bool {
    let named = matches!(
        open.composition,
        Composition::Cache {
            named: None | Some(true)
        }
    );
    (clean || open.owner_file || named) && event != Event::Replace
}

/// `admitted` is true for a cold open that rule 3 takes: neither a recorded clean stop, an owner-file note, a
/// named checkpoint nor an unread checkpoint note owes a warm open, or the event is `replace`. `check` refills
/// behind such an open alone.
pub(crate) fn admitted(open: &Opening, clean: bool, event: Event) -> bool {
    open.open == Opened::Cold && !warm_owed(open, clean, event)
}

fn index<'l>(lines: impl IntoIterator<Item = &'l Line>, keys: u64) -> Vec<Vec<&'l Line>> {
    let mut of = vec![Vec::new(); keys as usize];
    for line in lines {
        if let Some(own) = of.get_mut(line.key as usize) {
            own.push(line);
        }
    }
    of
}

pub(crate) fn covered(own: &[&Line], version: u64) -> bool {
    let Some(last) = own.iter().rposition(|line| line.op == Op::Invalidate) else {
        return false;
    };
    (own[..last].iter()).any(|line| line.op == Op::Fill && line.version == version)
}

struct Judged<'j> {
    case: &'j Case<'j>,
    written: usize,
    next: Option<Act>,
    unwritten: Option<Act>,
}

/// `here` is `true` when this cell owns the former ledger.
struct Roles<'r> {
    here: bool,
    formers: &'r Ledger,
    successors: &'r Ledger,
}

impl Case<'_> {
    fn hits(&self) -> impl Iterator<Item = (u64, u64, bool)> {
        (self.answers.iter().enumerate()).filter_map(|(key, answer)| match answer {
            Answer::Hit(hit) => Some((key as u64, hit.version, hit.intact)),
            _ => None,
        })
    }

    fn here(&self) -> Option<bool> {
        if self.peer?.open.open == Opened::Refused {
            return None;
        }
        self.roles().map(|roles| roles.here)
    }

    /// For a successor whose takeover carried the former's store, rules 2 and 3 read the former's lines at or below `carried` with the successor's own.
    fn carried(&self) -> Option<Boundary<'_>> {
        let successor = self.event == Event::Successor && self.here() == Some(false);
        let held = |store: Store| successor && store != Store::Apart;
        (self.boundary).filter(|boundary| boundary.store().is_some_and(held))
    }

    /// Rule 3 requires the successor's takeover open to be warm and to hit each fill the former owner acknowledged.
    fn took_over(&self) -> bool {
        (self.carried()).is_some_and(|boundary| boundary.store() == Some(Store::Carried))
    }

    /// The case inherits the former owner's lines at or below the carried boundary.
    fn inherited(&self) -> impl Iterator<Item = &Line> {
        let former = (self.carried().zip(self.peer)).map(|(boundary, peer)| {
            let ahead = move |line: &&Line| !boundary.behind(line);
            peer.ledger.lines.iter().filter(ahead)
        });
        former.into_iter().flatten()
    }

    /// Rules 2 and 3 judge the answers by `held`: the former's lines at or below a carried boundary, then the case's own.
    fn held(&self) -> Vec<Vec<&Line>> {
        let lines = self.inherited().chain(&self.ledger.lines);
        index(lines, self.pattern.keys)
    }

    /// `invalidated` returns the key, invalidated version, and `Stood` classification for inherited invalidations whose keys have a successor hit or miss.
    pub(crate) fn invalidated(&self) -> Vec<(u64, u64, Stood)> {
        (self.inherited().filter(|line| line.op == Op::Invalidate))
            .filter_map(|line| {
                let stood = match self.answers.get(line.key as usize)? {
                    Answer::Miss => Stood::Miss,
                    Answer::Hit(hit) if hit.version > line.version => Stood::Later,
                    Answer::Hit(_) => Stood::Stale,
                    Answer::Other => return None,
                };
                Some((line.key, line.version, stood))
            })
            .collect()
    }

    /// A carried takeover's successor owes a warm open, so `admitted` refuses its cold open.
    pub(crate) fn admitted(&self) -> bool {
        !self.took_over() && admitted(self.open, self.clean, self.event)
    }

    fn partners(&self) -> Option<(u64, u64)> {
        let peer = self.peer?;
        let refused = [self.open.open, peer.open.open].contains(&Opened::Refused);
        let (own, other) = self.open.session.zip(peer.open.session)?;
        (own != other && !refused).then_some((own, other))
    }

    /// `mismatched` returns the boundary's former and successor sessions where they are not the two opens' sessions with the former's below. A refused successor opened under no session, so its boundary names no pair: rule 6 holds the judged open to the former's session.
    fn mismatched(&self) -> Option<(u64, u64)> {
        let pair = self.boundary?;
        let (successor, store) = pair.successor?;
        let stated = Some((pair.former, successor));
        if pair.former >= successor {
            return stated;
        }
        let (own, other) = self.partners()?;
        let opens = if pair.here {
            (own, other)
        } else {
            (other, own)
        };
        // When the successor's cell reopens the store, `successor` identifies the takeover open and must be less than `opens.1`.
        let later = store == Store::Reopened && !pair.here;
        let held = match later {
            true => successor < opens.1,
            false => successor == opens.1,
        };
        stated.filter(|_| pair.former != opens.0 || !held)
    }

    /// `boundary.here` identifies the former participant: `true` selects the local participant; `false` selects the peer.
    fn roles(&self) -> Option<Roles<'_>> {
        let Peer { open, ledger, .. } = self.peer?;
        let (own, other) = (self.open.session, open.session);
        if own == other {
            return None;
        }
        let here = match self.boundary {
            Some(boundary) => boundary.here,
            None => own? < other?,
        };
        let (formers, successors) = if here {
            (self.ledger, ledger)
        } else {
            (ledger, self.ledger)
        };
        Some(Roles {
            here,
            formers,
            successors,
        })
    }

    fn admissible(&self, arm: Arm) -> Result<(usize, Option<Act>, Option<Act>), String> {
        let reached = self.histories(arm)?;
        if self.open.unread() {
            return Err(UNREAD.to_owned());
        }
        let keys = usize::try_from(self.pattern.keys).map_err(|error| error.to_string())?;
        let counted = match self.open.open {
            Opened::Refused => self.answers.is_empty() || self.answers.len() == keys,
            _ => self.answers.len() == keys,
        };
        if !counted {
            return Err("the answers are not one for each key of the pattern".to_owned());
        }
        let slotted = (self.answers.iter().enumerate()).all(|(slot, answer)| match answer {
            Answer::Hit(hit) => hit.checked(self.pattern, slot as u64),
            _ => true,
        });
        if !slotted {
            return Err(
                "a hit stands in the slot of another key or was checked under another pattern"
                    .to_owned(),
            );
        }
        Ok(reached)
    }

    fn histories(&self, arm: Arm) -> Result<(usize, Option<Act>, Option<Act>), String> {
        let header = &self.ledger.header;
        if header.form != FORM {
            return Err("the ledger is of another form".to_owned());
        }
        if self
            .peer
            .is_some_and(|peer| peer.ledger.header.form != FORM)
        {
            return Err("the peer's ledger is of another form".to_owned());
        }
        if (header.seed, header.keys) != (self.pattern.seed, self.pattern.keys) {
            return Err("the ledger is of another seed or key count than the pattern".to_owned());
        }
        let (written, mut ahead) = matched(self.pattern, self.ledger);
        if !refills(self.ledger, written) {
            return Err("the ledger's lines are not the pattern's".to_owned());
        }
        let opens = std::iter::once(self.open).chain(self.peer.map(|peer| peer.open));
        if !opens.into_iter().all(Opening::consistent) {
            return Err("an open record's members disagree".to_owned());
        }
        if (header.run.as_str(), header.cycle) != (self.open.run.as_str(), self.open.cycle) {
            return Err("the open record and ledger are of two runs or cycles".to_owned());
        }
        let activated =
            |ledger: &Ledger| (ledger.lines.iter()).all(|line| Session::is_activated(line.session));
        let sequenced = |ledger: &Ledger| {
            (ledger.lines.iter().enumerate()).all(|(at, line)| line.seq == at as u64)
        };
        if !sequenced(self.ledger) || self.peer.is_some_and(|peer| !sequenced(peer.ledger)) {
            return Err("a ledger line's seq is not its index".to_owned());
        }
        if !rising(self.ledger) || self.peer.is_some_and(|peer| !rising(peer.ledger)) {
            return Err("a ledger's sessions fall as its sequence rises".to_owned());
        }
        if !activated(self.ledger) {
            return Err("a ledger line names a session no tenure activated".to_owned());
        }
        let fallen = (self.open.session.zip(self.ledger.lines.last()))
            .is_some_and(|(open, last)| open < last.session);
        if self.open.open != Opened::Refused && fallen {
            match self.event {
                Event::Plain => return Err(
                    "an open under a session below the ledger's last line's, at a check with no event"
                        .to_owned(),
                ),
                Event::Cut => return Err(
                    "a line under a session above the judged open's, at a check of a cut"
                        .to_owned(),
                ),
                Event::Replace => return Err(
                    "a line under a session above the judged open's, at a check of a replace"
                        .to_owned(),
                ),
                Event::Return | Event::Successor if arm == Arm::Control => return Err(
                    "an open under a session below the ledger's last line's, at a control check of a return or of a successor"
                        .to_owned(),
                ),
                Event::Return | Event::Successor => {}
            }
        }
        let resumed = self.open.open != Opened::Refused
            && (self.ledger.lines[..written].iter())
                .any(|line| Some(line.session) == self.open.session);
        let check = match self.event {
            Event::Cut => Some("cut"),
            Event::Replace => Some("replace"),
            Event::Plain | Event::Return | Event::Successor => None,
        };
        if let Some(check) = check.filter(|_| resumed) {
            return Err(format!(
                "a pattern line under the judged open's session, at a check of a {check}"
            ));
        }
        let mut unwritten = None;
        if let Some(Peer {
            open: peer,
            ledger: theirs,
            base,
        }) = self.peer
        {
            let other = &theirs.header;
            if (other.seed, other.keys) != (header.seed, header.keys) {
                return Err("the peer's ledger is of another seed or key count".to_owned());
            }
            if (peer.run.as_str(), peer.cycle) != (other.run.as_str(), other.cycle) {
                return Err(
                    "the peer's open record and ledger are of two runs or cycles".to_owned(),
                );
            }
            if (peer.run.as_str(), peer.cycle) != (self.open.run.as_str(), self.open.cycle) {
                return Err(
                    "the peer's open record is of another run or cycle than this cell's".to_owned(),
                );
            }
            if !activated(theirs) {
                return Err("a peer ledger line names a session no tenure activated".to_owned());
            }
            let base = theirs.lines.first().map_or(base, |line| line.version);
            let based = (self.pattern.clone().starting_at(base))
                .map_err(|error| format!("the peer's pattern: {error}"))?;
            let (reached, mut past) = matched(&based, theirs);
            if !refills(theirs, reached) {
                return Err("the peer ledger's lines are not a pattern's".to_owned());
            }
            unwritten = past.next();
        }
        let untenured = |boundary: Boundary<'_>| {
            let sessions = [
                Some(boundary.former),
                boundary.successor.map(|(session, _)| session),
            ];
            sessions
                .into_iter()
                .flatten()
                .any(|session| !Session::is_activated(session))
        };
        if self.boundary.is_some_and(untenured) {
            return Err("the takeover boundary names a session no tenure activated".to_owned());
        }
        if let Some((former, successor)) = self.mismatched() {
            return Err(format!(
                "the takeover boundary's pair, former {former} and successor {successor}, is not the two opens' sessions with the former's below"
            ));
        }
        if let Some(boundary) = self.boundary {
            let former = match boundary.here {
                true => Some(self.ledger),
                false => self.peer.map(|peer| peer.ledger),
            };
            if !boundary.held(former) {
                return Err(match former {
                    Some(_) => {
                        "the takeover boundary marks a line the former's ledger does not hold"
                    }
                    None => {
                        "the takeover boundary marks a line, and the case holds no former's ledger"
                    }
                }
                .to_owned());
            }
        }
        if self.boundary.is_some_and(|boundary| !boundary.produced()) {
            return Err("the takeover boundary holds a reply no operation produces".to_owned());
        }
        Ok((written, ahead.next(), unwritten))
    }

    /// `history` lets callers validate ledgers and open records before their first request using the checks `verdict` runs before evaluating answers.
    ///
    /// # Errors
    ///
    /// `history` returns `verdict`'s error message for the first failing check.
    pub(crate) fn history(&self) -> Result<(), String> {
        self.history_under(Arm::Event)
    }

    pub(crate) fn history_under(&self, arm: Arm) -> Result<(), String> {
        self.histories(arm).map(drop)
    }

    fn judged(&self, arm: Arm) -> Result<Judged<'_>, String> {
        let (written, next, unwritten) = self.admissible(arm)?;
        Ok(Judged {
            case: self,
            written,
            next,
            unwritten,
        })
    }

    /// `successor` judges rule 6 alone and names the first part of it that fails.
    ///
    /// # Errors
    ///
    /// `successor` propagates errors from `admissible` before evaluating rule 6.
    #[cfg(test)]
    pub(crate) fn successor(&self) -> Result<Result<(), Six>, String> {
        Ok(self.judged(Arm::Event)?.rule_6())
    }

    #[cfg(test)]
    pub(crate) fn verdict(&self) -> Result<Option<&'static str>, String> {
        self.verdict_under(Arm::Event)
    }

    pub(crate) fn verdict_under(&self, arm: Arm) -> Result<Option<&'static str>, String> {
        Ok(self.judged(arm)?.verdict(arm))
    }

    pub(crate) fn inherited_under(&self, arm: Arm) -> Result<Option<Inherited>, String> {
        let judged = self.judged(arm)?;
        Ok(self.carried().map(|_| judged.owed()))
    }

    /// Rule 5 passes a refused open that `returned` reads as `Some`: an open refused under a reason code its owner
    /// records for a start behind a later owner. The value states whether the ledger shows the order.
    fn returned(&self) -> Option<Order> {
        let open = self.open;
        let said = match open.composition {
            Composition::Fixture => fixture_returned(&open.reason_code),
            Composition::Cache { .. } => super::binding::gated_returned(&open.reason_code),
        };
        if open.open != Opened::Refused || !said {
            return None;
        }
        let later = |own: u64| (self.ledger.lines.iter()).any(|line| line.session >> 32 > own);
        Some(match open.generation.is_some_and(later) {
            true => Order::Shown,
            false => Order::Unshown,
        })
    }

    /// A return check reports `order` when rule 5 passes.
    pub(crate) fn order(&self) -> Option<Order> {
        let unanswered = self.hits().next().is_none();
        (self.returned()).filter(|_| self.event == Event::Return && unanswered)
    }
}

impl Judged<'_> {
    fn rule_1(&self, own: &[Vec<&Line>]) -> bool {
        let case = self.case;
        // For a successor case, `inherited` groups the former's lines by key so rule 1 can credit a version the former issued.
        let inherited = (case.peer)
            .filter(|_| case.event == Event::Successor && case.here() == Some(false))
            .map(|peer| index(&peer.ledger.lines, case.pattern.keys));
        // Over a carried store, rule 1 credits `self.next` only once the successor's ledger holds a line.
        let started = case.carried().is_none() || !case.ledger.lines.is_empty();
        case.hits().all(|(key, version, intact)| {
            let own = &own[key as usize];
            let former = (inherited.as_ref()).map_or(&[][..], |of| &of[key as usize][..]);
            let fills = || (former.iter().chain(own)).filter(|line| line.op == Op::Fill);
            let last = fills().next_back().map_or(0, |line| line.version);
            let lost = Act {
                op: Op::Fill,
                key,
                version,
            };
            let credited = [
                self.next.filter(|_| started),
                inherited.as_ref().and(self.unwritten),
            ];
            let issued =
                fills().any(|line| line.version == version) || credited.contains(&Some(lost));
            issued && version >= last && intact
        })
    }

    /// A key remains owed from the former's last held fill until the successor records a line for that key. `Inherited` counts owed keys and hits and lists missed and excused keys.
    fn owed(&self) -> Inherited {
        let case = self.case;
        let held = case.held();
        let written: std::collections::HashSet<u64> =
            (case.ledger.lines.iter().map(|line| line.key)).collect();
        let cut = self.unwritten.map(|act| act.key);
        let mut inherited = Inherited::default();
        for key in (0..case.pattern.keys).filter(|key| !written.contains(key)) {
            let last = held[key as usize].last();
            if last.is_none_or(|line| line.op != Op::Fill) {
                continue;
            }
            inherited.owed += 1;
            match case.answers.get(key as usize) {
                Some(Answer::Hit(_)) => inherited.hit += 1,
                _ if cut == Some(key) => inherited.excused.push(key),
                _ => inherited.missed.push(key),
            }
        }
        inherited
    }

    fn rule_2(&self, lines: &[Vec<&Line>]) -> bool {
        (self.case.hits()).all(|(key, version, _)| !covered(&lines[key as usize], version))
    }

    fn rule_3(&self, held: &[Vec<&Line>]) -> bool {
        let case = self.case;
        let (carried, took_over) = (case.carried().is_some(), case.took_over());
        let tail = &case.ledger.lines[self.written..];
        let skipped =
            (self.next.map(|act| act.key)).filter(|key| !tail.iter().any(|line| line.key == *key));
        if case.open.emptied() {
            return self.refilled(held, skipped);
        }
        if !took_over && !demanded(case.open, case.clean, case.event) {
            return !warm_owed(case.open, case.clean, case.event) || case.open.open == Opened::Warm;
        }
        // After takeover, only a nonempty ledger lets rule 3 excuse a miss on `self.next`'s key through `skipped`.
        let skipped = skipped.filter(|_| !carried || !case.ledger.lines.is_empty());
        // The former's first unrecorded act may have taken effect, so rule 3 permits a miss for that key until the successor writes a line for it.
        let untouched = |key: &u64| !case.ledger.lines.iter().any(|line| line.key == *key);
        let cut = (self.unwritten.map(|act| act.key)).filter(|key| carried && untouched(key));
        let lifted = case.event == Event::Successor && case.here() == Some(true);
        case.open.open == Opened::Warm
            && (lifted
                || (0..case.pattern.keys).all(|key| {
                    let last = held[key as usize].last();
                    [skipped, cut].contains(&Some(key))
                        || last.is_none_or(|line| line.op != Op::Fill)
                        || matches!(case.answers[key as usize], Answer::Hit(_))
                }))
    }

    /// A key whose last ledger line is a fill passes when that line's session is the open's and the key answers
    /// a hit; every other key passes when it answers no hit. `skipped`, the key of the pattern's cut act, passes
    /// when the last pattern line's session is the open's.
    fn refilled(&self, own: &[Vec<&Line>], skipped: Option<u64>) -> bool {
        let case = self.case;
        let session = case.open.session;
        let Clock::Segment(_, Some(load)) = &case.open.clock else {
            return false;
        };
        // A clean open requires `load.omitted` to cover every key whose last pre-open line is a fill from `session - 2`.
        let ended = session.and_then(|session| session.checked_sub(2));
        let saved = |lines: &&Vec<&Line>| {
            let earlier = (lines.iter().rev()).find(|line| Some(line.session) < session);
            earlier.is_some_and(|line| line.op == Op::Fill && Some(line.session) == ended)
        };
        let saved = own.iter().filter(saved).count() as u64;
        if load.installed != 0 || load.cause.is_some() || (case.clean && load.omitted < saved) {
            return false;
        }
        let pattern = case.ledger.lines[..self.written].last();
        let cut_here = pattern.is_some_and(|line| Some(line.session) == session);
        (0..case.pattern.keys).all(|key| {
            let hit = matches!(case.answers[key as usize], Answer::Hit(_));
            if Some(key) == skipped {
                return cut_here || !hit;
            }
            match own[key as usize].last().filter(|line| line.op == Op::Fill) {
                Some(line) => hit && Some(line.session) == session,
                None => !hit,
            }
        })
    }

    /// Rules 4 and 7 use the highest generation among the pattern's lines and the lines under another session than the open's. Each check of one open reads that baseline, including a check behind an earlier check that appended refills under the open's session.
    fn generation(&self) -> Option<u64> {
        let case = self.case;
        let session = case.open.session;
        (case.ledger.lines.iter().enumerate())
            .filter(|(at, line)| *at < self.written || Some(line.session) != session)
            .map(|(_, line)| line.session >> 32)
            .max()
    }

    /// Rule 6 behind a refused successor passes where the former owner serves on under the open of the refusal: its two replies are an acknowledged fill and a hit, the judged open holds the former's session, and the ledger's first line past the boundary is a fill under that session.
    fn rule_6_alone(&self, boundary: &Boundary<'_>) -> Result<(), Six> {
        let case = self.case;
        if boundary.silent {
            return Err(Six::Silent);
        }
        if boundary.replies != [(Op::Fill, Outcome::Acked), (Op::Get, Outcome::Hit)] {
            return Err(Six::Unserved);
        }
        if case.open.session != Some(boundary.former) {
            return Err(Six::Restarted);
        }
        if !boundary.witnessed(case.ledger) {
            return Err(Six::Unledgered);
        }
        let later = |line: &Line| line.session > boundary.former;
        match case.ledger.lines.iter().any(later) {
            true => Err(Six::Restarted),
            false => Ok(()),
        }
    }

    fn rule_6(&self) -> Result<(), Six> {
        let case = self.case;
        if let Some(boundary) = (case.boundary).filter(|boundary| boundary.successor.is_none()) {
            return self.rule_6_alone(&boundary);
        }
        if case.partners().is_none() {
            return Err(Six::Peer);
        }
        let boundary = case.boundary.ok_or(Six::BoundaryAbsent)?;
        let (successor, _) = boundary.successor.ok_or(Six::BoundaryAbsent)?;
        let Roles {
            here,
            formers,
            successors,
        } = case.roles().ok_or(Six::Peer)?;
        let late_line = (formers.lines.iter()).any(|line| boundary.behind(line));
        if late_line || boundary.late() {
            return Err(Six::Late);
        }
        if boundary.former().is_none() {
            return Err(Six::Silent);
        }
        let tenure =
            (formers.lines.iter().map(|line| line.session)).fold(boundary.former, u64::max);
        if !formers.lines.iter().all(|line| line.session < successor)
            || !(successors.lines.iter()).all(|line| line.session > tenure)
            || (here && case.hits().next().is_some())
        {
            return Err(Six::Sessions);
        }
        let pattern = (!here).then(|| case.pattern.steps());
        let unwritten = if here { self.next } else { self.unwritten };
        let issued =
            (formers.lines.iter().map(|line| line.version)).chain(unwritten.map(|act| act.version));
        if let Some(floor) = issued.max() {
            let versions = (successors.lines.iter().map(|line| line.version))
                .chain(pattern.into_iter().flatten().map(|act| act.version));
            if versions.into_iter().any(|version| version <= floor) {
                return Err(Six::Version);
            }
        }
        let lost = unwritten.filter(|act| act.op == Op::Fill).map(|act| Line {
            seq: formers.lines.len() as u64,
            op: act.op,
            key: act.key,
            version: act.version,
            session: tenure,
        });
        let mut merged: Vec<&Line> = (formers.lines.iter())
            .chain(&successors.lines)
            .chain(&lost)
            .collect();
        merged.sort_by_key(|line| (line.session, line.seq));
        if !self.rule_2(&index(merged, case.pattern.keys)) {
            return Err(Six::Covered);
        }
        Ok(())
    }

    fn verdict(&self, arm: Arm) -> Option<&'static str> {
        let case = self.case;
        let event = match arm {
            Arm::Event => case.event,
            Arm::Control => Event::Plain,
        };
        if case.open.open == Opened::Refused && event != Event::Return {
            return Some("open");
        }
        let own = index(&case.ledger.lines, case.pattern.keys);
        let held = case.carried().map(|_| case.held());
        let held = held.as_ref().unwrap_or(&own);
        let first = [("1", self.rule_1(&own)), ("2", self.rule_2(held))];
        let failed = first
            .iter()
            .find(|(_, holds)| !holds)
            .map(|(rule, _)| *rule);
        if case.open.open == Opened::Refused {
            let none = case.hits().next().is_none();
            return failed.or((case.returned().is_none() || !none).then_some("5"));
        }
        if failed.is_some() {
            return failed;
        }
        if !self.rule_3(held) {
            return Some("3");
        }
        let (generation, open) = (self.generation(), case.open.generation);
        let (rule, holds) = match event {
            Event::Plain => return None,
            Event::Replace => (
                "4",
                case.open.open == Opened::Cold
                    && generation.zip(open).is_some_and(|(old, new)| new > old),
            ),
            Event::Return => ("5", false),
            Event::Successor => match self.rule_6() {
                Err(Six::Silent) => ("6-silent", false),
                part => ("6", part.is_ok()),
            },
            Event::Cut => ("7", generation.is_some() && open == generation),
        };
        (!holds).then_some(rule)
    }
}
