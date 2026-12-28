pub(in super::super) const WORDS: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

pub(super) enum Heard {
    Word(String),
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Act {
    Release(&'static str),
    Close(String),
    Wait(Option<u64>),
    Done,
}

struct Owner {
    said: usize,
    ended: bool,
}

pub(super) struct Gate {
    words: &'static [&'static str],
    load_at_us: u64,
    released: usize,
    owners: Vec<Owner>,
    closed: Option<Option<String>>,
}

impl Gate {
    pub(super) fn new(owners: usize, words: &'static [&'static str], load_at_us: u64) -> Gate {
        let owner = |_| Owner {
            said: 0,
            ended: false,
        };
        Gate {
            words,
            load_at_us,
            released: 0,
            owners: (0..owners).map(owner).collect(),
            closed: None,
        }
    }

    pub(super) fn close(&mut self, why: String) {
        self.closed.get_or_insert(Some(why));
    }

    pub(super) fn heard(&mut self, at: usize, heard: Heard) {
        let (released, words) = (self.released, self.words);
        let owner = &mut self.owners[at];
        let due = words.get(owner.said).filter(|_| owner.said == released);
        let fault = match heard {
            Heard::Word(word) if due.is_some_and(|due| *due == word) => {
                owner.said += 1;
                None
            }
            Heard::Word(word) => {
                let due = due.unwrap_or(&"no word");
                Some(format!("owner {at} wrote {word:?} where {due} was due"))
            }
            Heard::End => {
                owner.ended = true;
                let early = released < words.len();
                early.then(|| format!("owner {at} ended its gate behind {} words", owner.said))
            }
        };
        fault.into_iter().for_each(|why| self.close(why));
    }

    pub(super) fn act(&mut self, now_us: u64) -> Act {
        if let Some(why) = self.closed.as_mut().and_then(Option::take) {
            return Act::Close(why);
        }
        if self.owners.iter().all(|owner| owner.ended) {
            return Act::Done;
        }
        let stands = self.owners.iter().all(|owner| owner.said > self.released);
        if self.closed.is_some() || !stands {
            return Act::Wait(None);
        }
        let early = self.load_at_us.saturating_sub(now_us);
        if self.released == 0 && early > 0 {
            return Act::Wait(Some(early));
        }
        self.released += 1;
        Act::Release(self.words[self.released - 1])
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
