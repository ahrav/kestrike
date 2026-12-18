//! Device holds slow the owner's first start.

use super::*;
use crate::storage::Operation;

const POLLS: u64 = 4_000_000;
const STARTING_US: u64 = 3 * H;
/// At `SILENT_US`, the first start's `Starting` status exceeds `RESTART_GRACE_US` in age by `H`.
const SILENT_US: u64 = STARTING_US + RESTART_GRACE_US + H;

#[derive(Default)]
struct Held {
    until: BTreeMap<u64, u32>,
    reads: usize,
    writes: usize,
}

fn holding(each: u32, held: &Rc<RefCell<Held>>) -> DeviceStep {
    let held = Rc::clone(held);
    Box::new(move |reading, control| {
        let mut held = held.borrow_mut();
        for command in control.held() {
            if command.posted || command.moved {
                continue;
            }
            match held.until.get(&command.ordinal).copied() {
                None => {
                    held.until.insert(command.ordinal, reading + each);
                    match command.operation {
                        Operation::Read => held.reads += 1,
                        Operation::Write => held.writes += 1,
                    }
                    let _ = control.try_hold(command.token);
                }
                Some(until) if until <= reading => control.release(command.token),
                Some(_) => {}
            }
        }
    })
}

#[derive(Clone, Copy)]
struct Slow {
    each: u32,
    takes: bool,
    named: bool,
    held: bool,
}

impl Slow {
    fn alone(each: u32) -> Self {
        Self {
            each,
            takes: false,
            named: true,
            held: false,
        }
    }
}

struct Slowed {
    run: Looped,
    held: Held,
    took: Option<Took>,
    took_us: Option<u64>,
    end: ShardRecord,
}

impl Slowed {
    fn first(&self, phase: Phase) -> Option<u64> {
        let mut statuses = self.run.read.statuses_us.iter();
        statuses.find(|(_, at)| *at == phase).map(|(at, _)| *at)
    }

    /// The agents' clock at the `Starting` status and at each `Recovering` status ahead of the first `Serving`
    /// status.
    fn rising(&self) -> Vec<u64> {
        let statuses = self.run.read.statuses_us.iter();
        let ahead = statuses.take_while(|(_, phase)| *phase != Phase::Serving);
        ahead.map(|(at, _)| *at).collect()
    }
}

fn slowed(slow: Slow) -> Slowed {
    let held = Rc::new(RefCell::new(Held::default()));
    let state = Rc::new(RefCell::new(Laying::default()));
    let took_us = Rc::new(Cell::new(None));
    let (holds, laying, taken_at) = (Rc::clone(&held), Rc::clone(&state), Rc::clone(&took_us));
    let mut lay = move |world: &World, hosting: &Rc<RefCell<Hosting>>, start: usize| {
        if start == 0 {
            hosting.borrow_mut().until_us = 5 * u64::from(slow.each) * H + 10_000_000;
            if !slow.named {
                rewrite(&world.store, |record| ShardRecord {
                    standby: None,
                    ..record
                });
            }
        }
        let take = taker(world, hosting, &laying);
        let (laying, taken_at) = (Rc::clone(&laying), Rc::clone(&taken_at));
        let agents = Rc::clone(hosting);
        let reading: Box<dyn FnMut(u32)> = Box::new(move |_| {
            if slow.takes && laying.borrow().took.is_none() {
                take(start);
                if laying.borrow().took.is_some() {
                    taken_at.set(Some(agents.borrow().now));
                }
            }
        });
        Laid {
            reading: Some(reading),
            device: (start == 0).then(|| holding(slow.each, &holds)),
            pace: Some((H, POLLS)),
            given: (start == 0 && slow.held).then_some(Label::Held),
            ..Laid::default()
        }
    };
    let (run, end) = looping_under(
        Fault::Serves,
        own_terms(),
        DECLARED,
        &mut lay,
        |world, _| stored_shard(&world.store),
    );
    let took = state.borrow_mut().took.take();
    Slowed {
        run,
        held: held.take(),
        took,
        took_us: took_us.get(),
        end,
    }
}

fn served_behind_five_holds(name: &str, slow: Slow, slowed: &Slowed) -> u64 {
    assert_eq!((slowed.held.reads, slowed.held.writes), (5, 0), "{name}");
    assert_eq!(slowed.first(Phase::Starting), Some(STARTING_US), "{name}");
    let serving = slowed.first(Phase::Serving).expect(name);
    let held_us = 5 * u64::from(slow.each) * H;
    assert!(
        (held_us..held_us + 100 * H).contains(&serving),
        "{name}: {serving}"
    );
    serving
}

fn own_host() -> Host {
    crate::failover::restart::tests::host()
}

fn names(end: &ShardRecord) -> (Host, Option<Host>) {
    (end.owner, end.standby)
}

#[test]
fn a_recovery_inside_the_restart_grace_reads_healthy_and_is_not_nominated() {
    for each in [6_000, 11_990] {
        for takes in [false, true] {
            let name = format!("{each} readings a command, takes {takes}");
            let slow = Slow {
                takes,
                ..Slow::alone(each)
            };
            let slowed = slowed(slow);
            served_behind_five_holds(&name, slow, &slowed);
            let read = &slowed.run.read;
            assert_eq!(
                (read.unhealthy_turns, read.nominated_us),
                (0, None),
                "{name}"
            );
            assert_eq!(slowed.run.kinds, [], "{name}");
            assert_eq!(slowed.took, None, "{name}");
            assert_eq!(slowed.run.starts[0].exit, Exit::Stopped, "{name}");
            assert_eq!(names(&slowed.end), (own_host(), Some(c_host())), "{name}");
        }
    }
}

#[test]
fn a_recovery_whose_commands_end_inside_the_restart_grace_reads_healthy_past_it() {
    for each in [12_010, 13_200, 36_000, 59_000] {
        let name = format!("{each} readings a command");
        let slow = Slow {
            takes: true,
            ..Slow::alone(each)
        };
        let slowed = slowed(slow);
        served_behind_five_holds(&name, slow, &slowed);
        let told = slowed.rising();
        assert_eq!(told.len(), 6, "{name}: {told:?}");
        for (ended, at) in (1_u64..).zip(&told[1..]) {
            let held_us = ended * u64::from(each) * H;
            assert!((held_us..held_us + 20 * H).contains(at), "{name}: {at}");
        }
        let read = &slowed.run.read;
        assert_eq!(
            (read.unhealthy_turns, read.nominated_us),
            (0, None),
            "{name}"
        );
        assert_eq!(slowed.run.kinds, [], "{name}");
        assert_eq!(slowed.took, None, "{name}");
        assert_eq!(slowed.run.starts[0].exit, Exit::Stopped, "{name}");
        assert_eq!(names(&slowed.end), (own_host(), Some(c_host())), "{name}");
    }
}

#[test]
fn a_recovery_with_no_ended_command_for_a_restart_grace_reads_unhealthy_until_the_next_one_ends() {
    let slow = Slow::alone(61_000);
    let slowed = slowed(slow);
    let serving = served_behind_five_holds("61 s a command", slow, &slowed);
    let mut told = slowed.rising();
    assert_eq!(told.len(), 6, "{told:?}");
    told.push(serving);
    let silent =
        |pair: &[u64]| ((pair[1] - pair[0]).saturating_sub(RESTART_GRACE_US) / H).saturating_sub(1);
    let unhealthy: u64 = told.windows(2).map(silent).sum();
    let read = &slowed.run.read;
    assert_eq!(read.first_unhealthy_us, Some(SILENT_US));
    assert_eq!(nominated_behind("61 s a command", &slowed.run), SILENT_US);
    assert_eq!((read.unhealthy_turns, unhealthy), (5_003, 5_003));
    let sent = u64::try_from(read.nominations_us.len()).unwrap();
    assert_eq!(sent, unhealthy - 5 * 4);
    assert_eq!(slowed.run.starts[0].exit, Exit::Stopped);
    assert_eq!(names(&slowed.end), (own_host(), Some(c_host())));
}

#[test]
fn the_standby_takes_the_volume_inside_a_recovery_with_no_ended_command_for_a_restart_grace() {
    let name = "61 s a command";
    let slow = Slow {
        takes: true,
        ..Slow::alone(61_000)
    };
    let slowed = slowed(slow);
    let read = &slowed.run.read;
    assert_eq!(nominated_behind(name, &slowed.run), SILENT_US);
    let Some(Took::Served {
        periods,
        exit,
        served,
    }) = &slowed.took
    else {
        panic!("the takeover ended {:?}", slowed.took);
    };
    assert_eq!((*periods, exit), (1, &Exit::Stopped));
    assert_eq!(*served, retained_set());
    assert_eq!(slowed.took_us, Some(SILENT_US + 5 * H));
    let [before, after] = slowed.run.attempts;
    assert_eq!(after, before + 2);
    assert_eq!(names(&slowed.end), (c_host(), None));
    assert_eq!(read.unhealthy_turns, 5);
    let serving = served_behind_five_holds(name, slow, &slowed);
    assert!(slowed.took_us.is_some_and(|took| took < serving));
    let phases = [
        Phase::Starting,
        Phase::Recovering,
        Phase::Serving,
        Phase::Withdrawn,
    ];
    assert_eq!(read.phases, phases);
    assert_eq!(slowed.first(Phase::Withdrawn), Some(serving + H));
    assert_eq!(slowed.run.starts.len(), 1);
    assert_eq!(slowed.run.starts[0].exit, Exit::Deposed);
}

#[test]
fn a_recovery_with_no_ended_command_for_a_restart_grace_reads_healthy_where_the_record_names_no_standby()
 {
    let slow = Slow {
        named: false,
        takes: true,
        ..Slow::alone(61_000)
    };
    let slowed = slowed(slow);
    served_behind_five_holds("no standby", slow, &slowed);
    let read = &slowed.run.read;
    assert_eq!((read.unhealthy_turns, read.nominated_us), (0, None));
    assert_eq!(slowed.took, None);
    assert_eq!(slowed.run.starts[0].exit, Exit::Stopped);
    assert_eq!(names(&slowed.end), (own_host(), None));
}

#[test]
fn a_recovery_behind_a_held_end_reads_unhealthy_until_its_first_serving_status() {
    let slow = Slow {
        held: true,
        ..Slow::alone(2_000)
    };
    let slowed = slowed(slow);
    let serving = served_behind_five_holds("behind a held end", slow, &slowed);
    let told = slowed.rising();
    assert_eq!(told.len(), 6, "{told:?}");
    let read = &slowed.run.read;
    assert_eq!(read.first_unhealthy_us, Some(STARTING_US));
    assert_eq!(
        nominated_behind("behind a held end", &slowed.run),
        STARTING_US
    );
    assert_eq!(read.unhealthy_turns, (serving - STARTING_US) / H);
    assert_eq!(slowed.run.starts[0].exit, Exit::Stopped);
    assert_eq!(names(&slowed.end), (own_host(), Some(c_host())));
}
