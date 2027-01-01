use super::pairs::zone;
use super::pairs_onset::Shape;
use super::*;

const TICK_US: u64 = 10_000_000;
const LIFE_TICKS: usize = 30;
const ALARM_TICKS: u64 = 30;

#[derive(Debug, Clone, Copy)]
struct Rolls {
    hosts: u64,
    window: u64,
    cap: u32,
    out: usize,
    away: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Read {
    admitted: usize,
    done: usize,
    ticks: usize,
    held: usize,
    alarmed: bool,
    halt: Option<Reason>,
}

fn rolled(rolls: Rolls) -> Read {
    let mut world = zone(rolls.hosts);
    let window_us = rolls.window * TICK_US;
    let (progress_us, alarm_us) = (90 * TICK_US, ALARM_TICKS * TICK_US);
    let bounds = Bounds::new(
        rolls.cap,
        1,
        window_us,
        progress_us,
        alarm_us,
        TICK_US,
        0,
        u64::MAX,
    );
    let mut gate = Gate::new(bounds.unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let lasting = |color| {
        let mut command = start(color, release(1, NEW));
        if let Command::Start { authorization, .. } = &mut command {
            *authorization = authorization.ending(u64::MAX);
        }
        command
    };
    let life = |at: Shard| LIFE_TICKS + at.get() as usize * 7 % 11;
    let mut ends: BTreeMap<Shard, usize> = (world.records.keys())
        .map(|&at| (at, 1 + at.get() as usize * 13 % life(at)))
        .collect();
    let mut commands = vec![lasting(A)];
    let mut landing: Vec<Action> = Vec::new();
    let mut away: Vec<(usize, Shard)> = Vec::new();
    let mut read = Read {
        admitted: 0,
        done: 0,
        ticks: 0,
        held: 0,
        alarmed: false,
        halt: None,
    };
    while read.done < 2 && read.ticks < 40 * rolls.hosts as usize {
        read.ticks += 1;
        world.later(TICK_US);
        for action in std::mem::take(&mut landing) {
            let at = action.shard.0;
            Shape::Starting.returns(&mut world, at);
            world.records.get_mut(&at).unwrap().attempts -= 1;
            world.complete(&action);
            ends.insert(at, read.ticks + life(at));
        }
        for (&at, end) in &mut ends {
            if *end == read.ticks {
                Shape::Starting.leaves(&mut world, at);
                away.extend((rolls.away > 0).then_some((read.ticks + rolls.away, at)));
            }
            if *end + rolls.out == read.ticks {
                Shape::Starting.returns(&mut world, at);
                let record = world.records.get_mut(&at).unwrap();
                let generation = record.generation.get() as u32;
                record.checkpoint = Some(NamedCheckpoint {
                    session: session_of(generation, record.attempts * 2),
                    ..NamedCheckpoint::default()
                });
                *end = read.ticks + life(at);
            }
        }
        away.retain(|(until, _)| *until > read.ticks);
        world.unlisted = away.iter().map(|(_, at)| *at).collect();
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        read.admitted += outcome.admitted.len();
        read.held += usize::from(outcome.state == State::Held);
        read.alarmed |= outcome.hold_alarm;
        landing = outcome.admitted;
        read.halt = gate.halt();
        if read.halt.is_some() {
            break;
        }
        if outcome.state == State::Done {
            read.done += 1;
            commands.extend((read.done == 1).then(|| lasting(B)));
        }
    }
    read
}

#[test]
fn owners_that_start_again_by_themselves_inside_one_window_cost_a_sound_wave_no_tick_of_the_hold() {
    let zones: Vec<_> = [8, 24, 96]
        .into_iter()
        .flat_map(|hosts| [1, 3].map(|cap| (hosts, cap)))
        .flat_map(|(hosts, cap)| [1, 3].map(|window| (hosts, cap, window)))
        .collect();
    crate::failover::sim::on_threads(zones.len(), |at| {
        let (hosts, cap, window) = zones[at];
        let longest = window as usize + 1;
        for (out, away) in [
            (1, 0),
            (1, 1),
            (1, longest),
            (longest, 0),
            (longest, longest),
        ] {
            let rolls = Rolls {
                hosts,
                window,
                cap,
                out,
                away,
            };
            let read = rolled(rolls);
            let ended = (read.admitted, read.done, read.halt, read.alarmed);
            assert_eq!(
                ended,
                (hosts as usize, 2, None, false),
                "{rolls:?}: {read:?}"
            );
            let unheld = with_plant(Plant::PairHoldUnread, || rolled(rolls));
            assert_eq!(read, unheld, "{rolls:?}: the wave with the hold unread");
        }
    });
}
