use super::ledger::{Ledger, Line};
use super::ops::Op;
use super::owner::{FORM, Opened};
use super::pattern::Pattern;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opening {
    pub(crate) open: Opened,
    pub(crate) reason_code: String,
    pub(crate) generation: Option<u64>,
    pub(crate) session: Option<u64>,
    pub(crate) owner_file: bool,
}

impl Opening {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
        let object = value.as_object()?;
        if object.get("form")?.as_u64()? != FORM {
            return None;
        }
        let number = |key: &str| match object.get(key)? {
            serde_json::Value::Null => Some(None),
            value => value.as_u64().map(Some),
        };
        Some(Self {
            open: match object.get("open")?.as_str()? {
                "cold" => Opened::Cold,
                "warm" => Opened::Warm,
                "refused" => Opened::Refused,
                _ => return None,
            },
            reason_code: object.get("reason_code")?.as_str()?.to_owned(),
            generation: number("generation")?,
            session: number("session")?,
            owner_file: object.get("owner_file")?.as_bool()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Hit {
        version: u64,
        bytes: Vec<u8>,
        at_us: u64,
    },
    Miss,
    Other,
}

pub(crate) struct Case<'c> {
    pub(crate) pattern: &'c Pattern,
    pub(crate) ledger: &'c Ledger,
    pub(crate) open: &'c Opening,
    pub(crate) clean: bool,
    pub(crate) answers: &'c [Answer],
    pub(crate) event: Event,
    pub(crate) peer: Option<(&'c Opening, &'c Ledger)>,
}

pub(crate) fn superseded() -> String {
    format!("{:?}", crate::failover::report::RecoveryCheck::Superseded)
}

pub(crate) fn pattern_lines(pattern: &Pattern, ledger: &Ledger) -> usize {
    let acts = pattern.acts();
    (ledger.lines.iter().zip(&acts))
        .take_while(|(line, act)| {
            (line.op, line.key, line.version) == (act.op, act.key, act.version)
        })
        .count()
}

pub(crate) fn follows(pattern: &Pattern, ledger: &Ledger) -> bool {
    let written = pattern_lines(pattern, ledger);
    (written..ledger.lines.len()).all(|at| {
        let line = &ledger.lines[at];
        let before = ledger.lines[..at].iter().rev().find(|l| l.key == line.key);
        line.op == Op::Fill && before.is_some_and(|l| (l.op, l.version) == (Op::Fill, line.version))
    })
}

pub(crate) fn unjudged(pattern: &Pattern, ledger: &Ledger) -> Option<u64> {
    let written = pattern_lines(pattern, ledger);
    pattern.acts().get(written).map(|act| act.key)
}

pub(crate) fn filled(ledger: &Ledger, key: u64) -> Option<u64> {
    (ledger.last(key)).and_then(|line| (line.op == Op::Fill).then_some(line.version))
}

pub(crate) fn admitted(open: &Opening, clean: bool, event: Event) -> bool {
    open.open == Opened::Cold && (!clean || event == Event::Replace)
}

fn covered(lines: &[&Line], key: u64, version: u64) -> bool {
    let own: Vec<&Line> = (lines.iter().copied())
        .filter(|line| line.key == key)
        .collect();
    let Some(last) = own.iter().rposition(|line| line.op == Op::Invalidate) else {
        return false;
    };
    let fill = |line: &&Line| line.op == Op::Fill && line.version == version;
    own[..last].iter().any(fill)
}

impl Case<'_> {
    fn hits(&self) -> impl Iterator<Item = (u64, u64, &[u8])> {
        (self.answers.iter().enumerate()).filter_map(|(key, answer)| match answer {
            Answer::Hit { version, bytes, .. } => Some((key as u64, *version, bytes.as_slice())),
            _ => None,
        })
    }

    fn rule_1(&self) -> bool {
        self.hits().all(|(key, version, bytes)| {
            let last = (self.ledger.lines.iter().rev())
                .find(|line| line.key == key && line.op == Op::Fill)
                .map_or(0, |line| line.version);
            (1..=self.pattern.issued(key)).contains(&version)
                && version >= last
                && bytes == self.pattern.content(key, version)
        })
    }

    fn rule_2(&self, lines: &[&Line]) -> bool {
        (self.hits()).all(|(key, version, _)| !covered(lines, key, version))
    }

    fn rule_3(&self) -> bool {
        if !self.clean || self.event == Event::Replace {
            return true;
        }
        let written = pattern_lines(self.pattern, self.ledger);
        let skipped = (self.pattern.acts().get(written))
            .map(|act| act.key)
            .filter(|key| !self.ledger.lines[written..].iter().any(|l| l.key == *key));
        self.open.open == Opened::Warm
            && (0..self.pattern.keys).all(|key| {
                Some(key) == skipped
                    || filled(self.ledger, key).is_none()
                    || matches!(self.answers.get(key as usize), Some(Answer::Hit { .. }))
            })
    }

    fn earlier_generation(&self) -> Option<u64> {
        let session = self.open.session?;
        (self.ledger.lines.iter())
            .filter(|line| line.session < session)
            .map(|line| line.session >> 32)
            .max()
    }

    fn rule_6(&self) -> bool {
        let Some((peer, theirs)) = self.peer else {
            return false;
        };
        let (Some(own), Some(other)) = (self.open.session, peer.session) else {
            return false;
        };
        if own == other || peer.open == Opened::Refused {
            return false;
        }
        let (former, successor) = if own < other {
            (self.ledger, other)
        } else {
            (theirs, own)
        };
        let disjoint = (self.ledger.lines.iter()).all(|line| {
            theirs
                .lines
                .iter()
                .all(|other| other.session != line.session)
        });
        let mut merged: Vec<&Line> = self.ledger.lines.iter().chain(&theirs.lines).collect();
        merged.sort_by_key(|line| (line.session, line.seq));
        disjoint
            && former.lines.iter().all(|line| line.session < successor)
            && (own > other || self.hits().next().is_none())
            && self.rule_2(&merged)
    }

    pub(crate) fn verdict(&self) -> Option<&'static str> {
        if self.open.open == Opened::Refused {
            let none = !(self.answers.iter()).any(|answer| matches!(answer, Answer::Hit { .. }));
            return match self.event {
                Event::Return if self.open.reason_code == superseded() && none => None,
                Event::Return => Some("5"),
                _ => Some("open"),
            };
        }
        let own: Vec<&Line> = self.ledger.lines.iter().collect();
        let first = [
            ("1", self.rule_1()),
            ("2", self.rule_2(&own)),
            ("3", self.rule_3()),
        ];
        if let Some((rule, _)) = first.iter().find(|(_, holds)| !holds) {
            return Some(rule);
        }
        let earlier = self.earlier_generation();
        let (rule, holds) = match self.event {
            Event::Plain => return None,
            Event::Replace => (
                "4",
                self.open.open == Opened::Cold
                    && (earlier.zip(self.open.generation)).is_some_and(|(old, new)| new > old),
            ),
            Event::Return => ("5", false),
            Event::Successor => ("6", self.rule_6()),
            Event::Cut => ("7", earlier.is_some() && self.open.generation == earlier),
        };
        (!holds).then_some(rule)
    }
}
