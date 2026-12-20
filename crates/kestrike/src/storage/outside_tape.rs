//! [`play`] uses tape arrival times to schedule requests across one or more [`Arm`]s. [`run`](super::outside_arm::run) drives one arm in a closed loop.
//!
//! - `play` admits requests in tape order while fewer than `flight.requests` are active. A request's wait runs from its arrival to its last command's completion.
//! - `play` allows one outstanding read per request; [`play_ahead`] allows up to `1 + ahead`. Both allow up to `flight.fill` outstanding writes per request. The volume admits commands in line order, with limits of `flight.reads` reads and `flight.writes` writes across all arms.
//! - A command's arm is `start / span`, and its place on that arm is `start % span`.
//! - At each completion, an arm chooses the command with the least combined seek and wait time among its first `held` pending arrivals.

use std::collections::VecDeque;

use super::outside_arm::{Arm, Command, Ended, Flight, Terms};

/// Each of the `arms` disks covers `span` bytes. A byte at offset `offset` within its disk maps to arm position `stretch * offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Volume {
    pub arms: usize,
    pub span: u64,
    pub stretch: f64,
}

impl Volume {
    pub(crate) const fn one(stretch: f64) -> Self {
        Self {
            arms: 1,
            span: u64::MAX,
            stretch,
        }
    }
}

/// Request `at` arrives at `arrive_us[at]` and holds `commands[first..ends[at]]`, where `first` is `0` for request `0` and `ends[at - 1]` otherwise. Arrival times are nondecreasing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tape<'t> {
    pub commands: &'t [Command],
    pub ends: &'t [usize],
    pub arrive_us: &'t [f64],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Played {
    pub seconds: f64,
    pub empty: u64,
    pub commands: u64,
    pub positionings: u64,
    pub answered: u64,
    pub most_bytes: u64,
    /// Ended requests in completion order, each paired with its tape index.
    pub ended: Vec<(usize, Ended)>,
    /// For each entry of `ended`, the time from the request's arrival to its first command's completion.
    pub firsts: Vec<f64>,
    /// For each arm, the summed time from choosing a command to completing it.
    pub busy_us: Vec<f64>,
    /// For each arm, the count of commands served.
    pub served: Vec<u64>,
}

struct Active {
    at: usize,
    end: usize,
    next: usize,
    out: u32,
    left: u32,
    lined: bool,
    began_us: f64,
    first_us: Option<f64>,
    tally: Ended,
}

struct Sent {
    arrive_us: f64,
    slot: usize,
    command: Command,
}

struct Disk {
    arm: Arm,
    sent: Vec<Sent>,
    serving: Option<(f64, Sent, bool, bool)>,
    waiting: bool,
}

struct Player<'t> {
    flight: Flight,
    ahead: u32,
    terms: Terms,
    volume: Volume,
    tape: Tape<'t>,
    at: usize,
    active: Vec<Option<Active>>,
    lines: [VecDeque<usize>; 2],
    free: [usize; 2],
    disks: Vec<Disk>,
    played: Played,
}

impl Player<'_> {
    fn admit(&mut self, now: f64) {
        for slot in 0..self.active.len() {
            if self.active[slot].is_some() {
                continue;
            }
            while self.at < self.tape.ends.len() && self.tape.arrive_us[self.at] <= now {
                let first = match self.at {
                    0 => 0,
                    at => self.tape.ends[at - 1],
                };
                let (at, end) = (self.at, self.tape.ends[self.at]);
                self.at += 1;
                if first == end {
                    self.played.empty += 1;
                    continue;
                }
                let held = &self.tape.commands[first..end];
                let tally = Ended {
                    wait_us: 0.0,
                    bytes: held.iter().map(|command| command.bytes).sum(),
                    commands: (end - first) as u32,
                    positionings: 0,
                    answered: 0,
                    wrote: held.iter().any(|command| command.write),
                };
                self.active[slot] = Some(Active {
                    at,
                    end,
                    next: first,
                    out: 0,
                    left: (end - first) as u32,
                    lined: true,
                    began_us: self.tape.arrive_us[at],
                    first_us: None,
                    tally,
                });
                self.lines[usize::from(held[0].write)].push_back(slot);
                break;
            }
        }
    }

    fn line(&mut self, slot: usize) {
        let Some(active) = self.active[slot].as_mut() else {
            return;
        };
        if active.lined || active.next == active.end {
            return;
        }
        let next = self.tape.commands[active.next];
        let last = self.tape.commands[active.next - 1];
        let room = match (next.write, last.write) {
            (true, true) => active.out < self.flight.fill,
            (false, false) => active.out <= self.ahead,
            _ => active.out == 0,
        };
        if room {
            active.lined = true;
            self.lines[usize::from(next.write)].push_back(slot);
        }
    }

    fn grant(&mut self, now: f64) {
        for kind in 0..2 {
            while self.free[kind] > 0 {
                let Some(slot) = self.lines[kind].pop_front() else {
                    break;
                };
                let active = self.active[slot].as_mut().expect("a lined request");
                let command = self.tape.commands[active.next];
                active.next += 1;
                active.out += 1;
                active.lined = false;
                self.free[kind] -= 1;
                let arm = (command.start / self.volume.span) as usize;
                self.disks[arm].sent.push(Sent {
                    arrive_us: now + self.terms.behind_us,
                    slot,
                    command: Command {
                        start: command.start % self.volume.span,
                        ..command
                    },
                });
                self.line(slot);
            }
        }
    }

    fn complete(&mut self, now: f64) {
        for arm in 0..self.disks.len() {
            let ends = matches!(self.disks[arm].serving, Some((done, ..)) if done <= now);
            if !ends {
                continue;
            }
            let (done, sent, positioned, answered) =
                self.disks[arm].serving.take().expect("a service");
            self.played.commands += 1;
            self.played.positionings += u64::from(positioned);
            self.played.answered += u64::from(answered);
            self.played.served[arm] += 1;
            self.free[usize::from(sent.command.write)] += 1;
            let active = self.active[sent.slot].as_mut().expect("a sent request");
            active.out -= 1;
            active.left -= 1;
            active.tally.positionings += u32::from(positioned);
            active.tally.answered += u32::from(answered);
            let first_us = *active.first_us.get_or_insert(done - active.began_us);
            if active.left == 0 {
                let mut tally = active.tally;
                tally.wait_us = done - active.began_us;
                self.played.ended.push((active.at, tally));
                self.played.firsts.push(first_us);
                self.active[sent.slot] = None;
            } else {
                self.line(sent.slot);
            }
        }
    }

    fn serve(&mut self, now: f64) {
        let terms = self.terms;
        for (arm, disk) in self.disks.iter_mut().enumerate() {
            if disk.serving.is_some() {
                continue;
            }
            if !matches!(disk.sent.first(), Some(sent) if sent.arrive_us <= now) {
                disk.waiting = true;
                continue;
            }
            let leave = match disk.waiting {
                true => now + terms.idle_us,
                false => now,
            };
            disk.waiting = false;
            let reach = disk.sent.len().min(terms.held);
            let (mut pick, mut least, mut from) = (0, f64::INFINITY, leave);
            for (at, sent) in disk.sent[..reach].iter().enumerate() {
                if sent.arrive_us > now {
                    break;
                }
                let held = disk.arm.holds(sent.command);
                let (positioning, begin) = match disk.arm.through(now, sent.command.start) {
                    _ if held => (0.0, now),
                    Some(wait) => (wait, now),
                    None => (
                        disk.arm
                            .positioning(disk.arm.leaves(leave), sent.command.start),
                        leave,
                    ),
                };
                if positioning < least {
                    (pick, least, from) = (at, positioning, begin);
                }
            }
            let awaited = (disk.sent.iter()).position(|sent| {
                sent.arrive_us > now && disk.arm.awaits(sent.arrive_us, sent.command)
            });
            let mut start = now;
            if let (true, Some(at)) = (least > 0.0, awaited) {
                (pick, least, start) = (at, 0.0, disk.sent[at].arrive_us);
            }
            let sent = disk.sent.remove(pick);
            let begin = if least > 0.0 { from } else { start };
            let answered = disk.arm.holds(sent.command);
            let (done, positioned) = disk.arm.serve(begin, sent.command);
            self.played.busy_us[arm] += done - now;
            self.played.most_bytes = self.played.most_bytes.max(disk.arm.most_bytes);
            disk.serving = Some((done, sent, positioned, answered));
        }
    }

    fn next(&self) -> Option<f64> {
        let open = self.active.iter().any(Option::is_none);
        let arrival = match open && self.at < self.tape.ends.len() {
            true => Some(self.tape.arrive_us[self.at]),
            false => None,
        };
        let disks = self.disks.iter().filter_map(|disk| match &disk.serving {
            Some((done, ..)) => Some(*done),
            None => disk.sent.first().map(|sent| sent.arrive_us),
        });
        arrival.into_iter().chain(disks).min_by(f64::total_cmp)
    }
}

pub(crate) fn play(terms: Terms, volume: Volume, flight: Flight, tape: Tape<'_>) -> Played {
    play_ahead(terms, volume, flight, 0, tape)
}

pub(crate) fn play_ahead(
    terms: Terms,
    volume: Volume,
    flight: Flight,
    ahead: u32,
    tape: Tape<'_>,
) -> Played {
    assert_eq!(tape.ends.len(), tape.arrive_us.len(), "a time a request");
    let mut player = Player {
        flight,
        ahead,
        terms,
        volume,
        tape,
        at: 0,
        active: (0..flight.requests).map(|_| None).collect(),
        lines: [VecDeque::new(), VecDeque::new()],
        free: [flight.reads, flight.writes],
        disks: (0..volume.arms)
            .map(|_| Disk {
                arm: Arm::new(terms, volume.stretch),
                sent: Vec::new(),
                serving: None,
                waiting: true,
            })
            .collect(),
        played: Played {
            busy_us: vec![0.0; volume.arms],
            served: vec![0; volume.arms],
            ..Played::default()
        },
    };
    let mut now = 0.0f64;
    loop {
        player.complete(now);
        player.admit(now);
        player.grant(now);
        player.serve(now);
        match player.next() {
            Some(next) => now = now.max(next),
            None => break,
        }
    }
    player.played.seconds = now / 1e6;
    player.played
}

pub(crate) fn poisson(seed: u64, count: usize, a_second: f64) -> Vec<f64> {
    let mut draws = super::seeded::SplitMix64::new(seed);
    let mut now = 0.0f64;
    (0..count)
        .map(|_| {
            let share = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
            now += -(1.0 - share).ln() / a_second * 1e6;
            now
        })
        .collect()
}
