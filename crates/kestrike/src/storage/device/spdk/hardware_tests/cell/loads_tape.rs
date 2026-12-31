//! [`Sections`] maps tape rows to load, steady, and saturation asks.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};

use super::loads::{Answer, Ask, Begins, Bound, End, Flags, Pace, Peer, Planned};
use super::ops::{Class, Op, Outcome, Request, key_bytes};
use super::samples::Samples;
use super::tape::{Header, Tape};
use super::timed::{Row, Sample};

/// When the tape has saturation rows and `seconds > 0`, [`Sections::of`] rounds `ceiling * seconds * OVER_PERCENT / 100` up and rejects overflow or a zero count.
pub(super) const OVER_PERCENT: u64 = 115;
pub(super) const LOAD: &str = "load";
pub(super) const STEADY: &str = "steady";
pub(super) const SATURATION: &str = "saturation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Plays {
    pub(super) ceiling: u64,
    pub(super) flood: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Road {
    Tape(Plays),
    Restart { fills: u64 },
    Sealed { gets: u64 },
}

impl Road {
    pub(super) const RULE: &'static str = "tape:<gets> or flood:<gets>, with the raw program's hits a second as gets, restart:<fills>, with the fills of new keys ahead of and behind a planned stop, or sealed:<gets>, with more gets a second than eight at once can end, each from 1 in digits alone";

    pub(super) fn worded(word: &str) -> Option<Self> {
        match word.split_once(':')? {
            ("restart", digits) => counted(digits).map(|fills| Self::Restart { fills }),
            ("sealed", digits) => counted(digits).map(|gets| Self::Sealed { gets }),
            _ => Plays::worded(word).map(Self::Tape),
        }
    }

    pub(super) fn plays(self) -> Option<Plays> {
        match self {
            Self::Tape(plays) => Some(plays),
            Self::Restart { .. } | Self::Sealed { .. } => None,
        }
    }
}

/// The phases of the two lives of a restart: the lay, `fills` new keys and every key asked, a planned stop, and behind it
/// `fills` new keys and the keys that the first life answered.
pub(super) fn restarted(fills: u64) -> ([Ask<'static>; 3], [Ask<'static>; 2]) {
    let fills = Ask::Fills {
        pace: Pace::Closed,
        sends: fills,
        passes: 0,
    };
    ([Ask::Standing, fills, Ask::Held], [fills, Ask::Kept])
}

fn counted(digits: &str) -> Option<u64> {
    let count = digits.parse::<u64>().ok()?;
    (count > 0 && count.to_string() == digits).then_some(count)
}

impl Plays {
    pub(super) fn worded(word: &str) -> Option<Self> {
        let (kind, digits) = word.split_once(':')?;
        let ceiling = counted(digits)?;
        let flood = match kind {
            "tape" => false,
            "flood" => true,
            _ => return None,
        };
        Some(Self { ceiling, flood })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sections {
    steady: Vec<Row>,
    saturation: u64,
    flood: bool,
    left_out: u64,
}

impl Sections {
    pub(super) fn of(tape: &Tape, seconds: u64, plays: Plays, full: bool) -> Result<Self, String> {
        let Plays { ceiling, flood } = plays;
        let laid = tape.load().len() as u64;
        let mut steady = Vec::new();
        let short = |_| "the tape's sections: no memory for the steady rows".to_owned();
        let rows = tape.open().len().checked_mul(2);
        let rows = rows.ok_or("the tape's sections: the open rows pass usize")?;
        steady.try_reserve_exact(rows).map_err(short)?;
        let mut filled = BTreeSet::new();
        let asks_laid = tape.open().iter().any(|row| row.request.key < laid);
        let behind_each_get = full && asks_laid;
        let mut left_out = 0;
        for row in tape.open() {
            match asks_laid {
                true => steady.push(*row),
                false => left_out += 1,
            }
            let Request { op, key, class, .. } = row.request;
            if !behind_each_get && op == Op::Get && key >= laid && filled.insert(key) {
                let request = Request {
                    op: Op::Fill,
                    key,
                    version: 1,
                    class,
                };
                steady.push(Row {
                    offset_us: row.offset_us,
                    request,
                });
            }
        }
        let asked = !tape.saturation().is_empty() && seconds > 0;
        let saturation = match asked {
            false => 0,
            true => {
                let gets = ceiling.checked_mul(seconds);
                let gets = gets.and_then(|gets| gets.checked_mul(OVER_PERCENT));
                let gets = gets.map(|gets| gets.div_ceil(100)).filter(|&gets| gets > 0);
                gets.ok_or(
                    "the tape's sections: the saturation's ceiling is 0 or its count passes u64",
                )?
            }
        };
        Ok(Self {
            steady,
            saturation,
            flood,
            left_out,
        })
    }

    pub(super) fn left_out(&self) -> u64 {
        self.left_out
    }

    pub(super) fn asks(&self) -> Vec<(&'static str, Ask<'_>)> {
        let mut asks = vec![(LOAD, Ask::Standing)];
        if !self.steady.is_empty() {
            let (name, sends, flood) = (STEADY, self.steady.as_slice(), self.flood);
            asks.push((STEADY, Ask::Given { name, sends, flood }));
        }
        if self.saturation > 0 {
            let (pace, sends) = (Pace::Closed, self.saturation);
            asks.push((SATURATION, Ask::Hits { pace, sends }));
        }
        asks
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Round {
    pub(super) phase: u32,
    pub(super) begin: u64,
    pub(super) sends: Vec<Planned>,
    pub(super) answers: Vec<Answer>,
}

pub(super) struct Marked<'f, F> {
    flags: &'f F,
    phase: AtomicU32,
}

impl<'f, F: Flags> Marked<'f, F> {
    pub(super) fn over(flags: &'f F) -> Self {
        Self {
            flags,
            phase: AtomicU32::new(0),
        }
    }
}

impl<F: Flags> Flags for Marked<'_, F> {
    fn command(&self) -> Option<u64> {
        self.flags.command()
    }

    fn live(&self) -> bool {
        self.flags.live()
    }

    fn phase(&self, index: u32) {
        self.phase.store(index, Ordering::Release);
        self.flags.phase(index);
    }

    fn stop(&self) {
        self.flags.stop();
    }

    fn evicts(&self) -> bool {
        self.flags.evicts()
    }
}

pub(super) struct Played<'p, 'f, F, P> {
    marked: &'p Marked<'f, F>,
    peer: P,
    rounds: Vec<Round>,
    keep: bool,
}

impl<'p, 'f, F: Flags, P: Peer> Played<'p, 'f, F, P> {
    pub(super) fn over(marked: &'p Marked<'f, F>, peer: P, keep: bool) -> Self {
        Self {
            marked,
            peer,
            rounds: Vec::new(),
            keep,
        }
    }

    pub(super) fn done(self) -> (P, Vec<Round>) {
        (self.peer, self.rounds)
    }
}

impl<F: Flags, P: Peer> Peer for Played<'_, '_, F, P> {
    fn bound(&mut self, bound: Bound) {
        self.peer.bound(bound);
    }

    fn ready(&mut self) -> Result<bool, String> {
        self.peer.ready()
    }

    fn offer_from(&mut self, sends: &[Planned], begins: Begins<'_>) -> Result<u64, String> {
        if !self.keep {
            return self.peer.offer_from(sends, begins);
        }
        let short = |_| "the tape's rounds: no memory for the sends".to_owned();
        let (mut kept, mut answers) = (Vec::new(), Vec::new());
        kept.try_reserve_exact(sends.len()).map_err(short)?;
        answers.try_reserve_exact(sends.len()).map_err(short)?;
        self.rounds.try_reserve(1).map_err(short)?;
        kept.extend_from_slice(sends);
        let begin = self.peer.offer_from(sends, begins)?;
        self.rounds.push(Round {
            phase: self.marked.phase.load(Ordering::Acquire),
            begin,
            sends: kept,
            answers,
        });
        Ok(begin)
    }

    fn take(&mut self, into: &mut Vec<Answer>) -> Result<bool, String> {
        if !self.keep {
            return self.peer.take(into);
        }
        let from = into.len();
        let taken = self.peer.take(into);
        let round = self.rounds.last_mut();
        let round = round.ok_or("the tape's rounds: an answer ahead of the first offer")?;
        round.answers.extend_from_slice(&into[from..]);
        taken
    }

    fn most(&self) -> (u32, u32, u32) {
        self.peer.most()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Write {
    pub(super) body: (u64, u32),
    pub(super) began: u64,
    pub(super) end: u64,
    pub(super) ended: End,
}

pub(super) fn right(writes: &[Write], body: (u64, u32), (began, end): (u64, u64)) -> bool {
    let over = |held: &Write| {
        (writes.iter())
            .any(|next| next.ended == End::Stored && next.began >= held.end && next.end < began)
    };
    let held = |write: &&Write| match write.ended {
        End::Stored => write.began <= end && !over(write),
        End::Unanswered => write.began <= end,
        End::Hit | End::Miss | End::Refused(_) | End::Unlike | End::Unsent => false,
    };
    writes.is_empty() || (writes.iter().filter(held)).any(|write| write.body == body)
}

fn numbered(key: &[u8; 32]) -> Result<u64, String> {
    let low: [u8; 8] = key[24..].try_into().map_err(|_| "a key's low bytes")?;
    let number = u64::from_be_bytes(low);
    match key_bytes(number) == *key {
        true => Ok(number),
        false => Err("the tape's rounds: a send's key is none of the tape's".to_owned()),
    }
}

pub(super) type Writes = HashMap<[u8; 32], Vec<Write>>;

pub(super) fn written<'r>(rounds: impl IntoIterator<Item = &'r Round>) -> Result<Writes, String> {
    let mut writes = Writes::new();
    for round in rounds {
        for (send, answer) in round.sends.iter().zip(&round.answers) {
            if send.op != Op::Fill || answer.end_kind == End::Unsent {
                continue;
            }
            let short = |_| "the tape's rounds: no memory for the writes".to_owned();
            writes.try_reserve(1).map_err(short)?;
            let held = writes.entry(send.key).or_default();
            held.try_reserve(1).map_err(short)?;
            held.push(Write {
                body: send.body,
                began: answer.sent,
                end: answer.end,
                ended: answer.end_kind,
            });
        }
    }
    Ok(writes)
}

impl Round {
    fn whole(&self) -> bool {
        self.answers.len() == self.sends.len()
    }

    fn sampled(
        &self,
        at: usize,
        paced: bool,
        classes: &[Class],
        writes: &Writes,
    ) -> Result<Sample, String> {
        let (send, answer) = (self.sends[at], self.answers[at]);
        let due = self.begin.saturating_add(send.at);
        let start = if answer.sent == 0 { due } else { answer.sent };
        let end = answer.end.max(start);
        let intended = if paced { due } else { start };
        let class = classes.get(usize::from(send.class));
        let class = class.ok_or("the tape's rounds: a send of no class")?;
        let held = writes.get(&send.key).map_or(&[][..], Vec::as_slice);
        let outcome = match answer.end_kind {
            End::Hit if !right(held, send.body, (start, end)) => Outcome::Mismatched,
            End::Hit => Outcome::Hit,
            End::Unlike => Outcome::Mismatched,
            End::Stored => Outcome::Acked,
            End::Unanswered => Outcome::Error,
            ended if send.op == Op::Get && ended.missed() => Outcome::Miss,
            End::Miss | End::Refused(_) | End::Unsent => Outcome::Refused,
        };
        Ok(Sample {
            intended_us: intended / 1_000,
            start_us: start / 1_000,
            end_us: end / 1_000,
            op: send.op,
            key: numbered(&send.key)?,
            bytes: class.body as u64,
            outcome,
        })
    }
}

pub(super) fn samples(
    (header, run, limit): (&Header, &str, u64),
    asks: &[(&'static str, Ask<'_>)],
    classes: &[Class],
    rounds: &[Round],
) -> Result<Samples, String> {
    let writes = written(rounds)?;
    let mut samples = Samples::bounded(limit);
    samples.header(header, run).map_err(|cut| cut.what)?;
    let phases = asks.iter().map(|&(name, ask)| {
        let due = matches!(ask, Ask::Given { .. });
        Section {
            name,
            due,
            command: None,
            until: None,
        }
    });
    let phases: Vec<Section> = phases.collect();
    taken(&mut samples, &phases, (classes, &writes), rounds)?;
    Ok(samples)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Section {
    pub(super) name: &'static str,
    pub(super) due: bool,
    pub(super) command: Option<(u64, u64)>,
    pub(super) until: Option<u64>,
}

pub(super) fn taken(
    samples: &mut Samples,
    phases: &[Section],
    (classes, writes): (&[Class], &Writes),
    rounds: &[Round],
) -> Result<(), String> {
    let said = |cut: super::owner::Cut| cut.what;
    for (index, phase) in (1_u32..).zip(phases) {
        let Section { name, due, .. } = *phase;
        let ran: Vec<&Round> = rounds.iter().filter(|round| round.phase == index).collect();
        let Some(first) = ran.first() else {
            break;
        };
        let mut rows = Vec::new();
        for round in &ran {
            let short = |_| format!("the tape's rounds: no memory for the rows of {name}");
            rows.try_reserve(round.answers.len()).map_err(short)?;
            let sent = |at: &usize| round.answers[*at].end_kind != End::Unsent;
            for at in (0..round.answers.len().min(round.sends.len())).filter(sent) {
                rows.push(round.sampled(at, due, classes, writes)?);
            }
        }
        rows.sort_by_key(|row| row.end_us);
        let (begin, command) = match phase.command {
            Some((ahead, command)) => (ahead / 1_000, Some(command / 1_000)),
            None => (first.begin / 1_000, None),
        };
        let least = phase
            .until
            .map_or(begin, |span| first.begin.saturating_add(span) / 1_000);
        let end = rows.last().map_or(begin, |row| row.end_us).max(least);
        samples.begin(name, begin, command).map_err(said)?;
        for row in rows {
            samples.take(row).map_err(said)?;
        }
        if !ran.iter().all(|round| round.whole()) {
            samples.rows().map_err(said)?;
            break;
        }
        samples.end(end).map_err(said)?;
    }
    Ok(())
}
