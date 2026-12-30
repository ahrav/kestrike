pub(in super::super) const WORDS: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

pub(super) enum Heard {
    Word(String),
    Took,
    Untaken(String),
    Fault(String),
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Act {
    Send(usize, &'static str),
    Close(String),
    Wait(Option<u64>),
    Done,
}

enum Closed {
    Open,
    Untold(String),
    Told,
}

#[derive(Clone, Default)]
struct Owner {
    said: usize,
    sent: usize,
    ended: bool,
}

pub(super) struct Gate {
    words: &'static [&'static str],
    load_at_us: u64,
    owners: Vec<Owner>,
    sending: bool,
    opening_us: u64,
    opened: Vec<(&'static str, u64)>,
    closed: Closed,
}

impl Gate {
    pub(super) fn new(owners: usize, words: &'static [&'static str], load_at_us: u64) -> Gate {
        Gate {
            words,
            load_at_us,
            owners: vec![Owner::default(); owners],
            sending: false,
            opening_us: 0,
            opened: Vec::new(),
            closed: Closed::Open,
        }
    }

    pub(super) fn close(&mut self, why: impl Into<Option<String>>) {
        if let (true, Some(why)) = (self.is_open(), why.into()) {
            self.closed = Closed::Untold(why);
        }
    }

    pub(super) fn is_open(&self) -> bool {
        matches!(self.closed, Closed::Open)
    }

    /// Whether the owner behind the first `started` starts now: it waits for the first word of the one
    /// ahead, which an owner writes once its drive is bound.
    pub(super) fn starts(&self, started: usize) -> bool {
        let bound = started
            .checked_sub(1)
            .is_none_or(|ahead| self.owners[ahead].said > 0);
        self.is_open() && started < self.owners.len() && bound
    }

    /// Ends the gates of the owners behind the first `started`, which a closed gate never starts.
    pub(super) fn leave(&mut self, started: usize) {
        self.owners[started..]
            .iter_mut()
            .for_each(|owner| owner.ended = true);
    }

    pub(super) fn ended(&self, at: usize) -> bool {
        self.owners[at].ended
    }

    pub(super) fn opened(self) -> Vec<(&'static str, u64)> {
        self.opened
    }

    pub(super) fn heard(&mut self, at: usize, heard: Heard) {
        let (words, phase) = (self.words, self.opened.len());
        let owner = &mut self.owners[at];
        let due = words.get(owner.said).filter(|_| owner.said == owner.sent);
        let fault = match heard {
            Heard::Word(word) if due.is_some_and(|due| *due == word) => {
                owner.said += 1;
                None
            }
            Heard::Word(word) => {
                let due = due.unwrap_or(&"no word");
                Some(format!("owner {at} wrote {word:?} where {due} was due"))
            }
            Heard::Took => {
                self.sending = false;
                if self.owners.iter().all(|owner| owner.sent > phase) {
                    self.opened.push((words[phase], self.opening_us));
                }
                None
            }
            Heard::Untaken(why) => {
                self.sending = false;
                let word = words[phase];
                Some(format!(
                    "owner {at} takes no word {word} behind {at} others: {why}"
                ))
            }
            Heard::Fault(why) => Some(format!("owner {at} {why}")),
            Heard::End => {
                owner.ended = true;
                let early = owner.sent < words.len();
                early.then(|| format!("owner {at} ended its gate behind {} words", owner.said))
            }
        };
        self.close(fault);
    }

    pub(super) fn act(&mut self, now_us: u64) -> Act {
        if let Closed::Untold(why) = &mut self.closed {
            let why = std::mem::take(why);
            self.closed = Closed::Told;
            return Act::Close(why);
        }
        if self.owners.iter().all(|owner| owner.ended) && !self.sending {
            return Act::Done;
        }
        let phase = self.opened.len();
        let stands = self.owners.iter().all(|owner| owner.said > phase);
        let next = self.owners.iter().position(|owner| owner.sent == phase);
        let Some(at) = next.filter(|_| self.is_open() && stands && !self.sending) else {
            return Act::Wait(None);
        };
        if at == 0 {
            let early = self.load_at_us.saturating_sub(now_us);
            if phase == 0 && early > 0 {
                return Act::Wait(Some(early));
            }
            self.opening_us = now_us;
        }
        self.sending = true;
        self.owners[at].sent += 1;
        Act::Send(at, self.words[phase])
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
