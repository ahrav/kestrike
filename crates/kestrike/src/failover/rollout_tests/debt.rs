use super::ended::{admitted, kept, leave, serve, serve_at, waiting};
use super::handover::successor;
use super::*;
use crate::failover::report::Ended;

const T: Option<Reason> = Some(Reason::Takeover);
const S: Option<Reason> = Some(Reason::StoreRegression);

#[derive(Debug, Clone, Copy)]
enum Step {
    Omit(bool),
    Unread(bool),
    Store(bool),
    Stale(bool),
    Later(u64),
    Exit(ExitStatus),
    Serve(Ended),
    Took,
    Again,
    Bump,
    Third,
    Renew,
    Successor,
    Reopen { logged: bool },
    Send(&'static [Sent]),
    Is(Option<Reason>, usize),
    Read(Option<Reason>, usize),
}

#[derive(Debug, Clone, Copy)]
enum Sent {
    Resume,
    Abandon,
}

use Step::{
    Again, Bump, Exit, Is, Later, Omit, Read, Renew, Reopen, Send, Serve, Stale, Store, Successor,
    Third, Took, Unread,
};

const RESUME: Step = Send(&[Sent::Resume]);

fn run(name: &str, steps: &[Step]) {
    let (mut world, mut gate, action) = admitted();
    for (at, step) in steps.iter().enumerate() {
        let name = format!("{name}, step {at} {step:?}");
        let record = |world: &mut World, owner: u64| {
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.owner = host(owner);
            record.attempts += 1;
            record.standby = None;
            let record = *record;
            world.entries.insert(shard(1), serving_entry(&record));
            world.renew(host(owner));
        };
        match *step {
            Omit(true) => world.omitted.push(shard(1)),
            Omit(false) => world.omitted.clear(),
            Unread(true) => world.unread.push(shard(1)),
            Unread(false) => world.unread.clear(),
            Store(alarm) => world.inputs.store_alarm = alarm,
            Stale(stale) => {
                for at in [1, 3] {
                    world.hosts.get_mut(&host(at)).unwrap().fresh = !stale;
                }
            }
            Later(by_us) => world.later(by_us),
            Exit(status) => {
                let entry = waiting(&world, Some(kept(&action, status, 0)));
                leave(&mut world, entry);
            }
            Serve(label) => serve(&mut world, action.shard.2, Some(label)),
            Took => serve_at(&mut world, action.shard.2 + 2, RecoveryKind::Takeover, None),
            Again => {
                let label = Some(Ended::Rerun);
                serve_at(&mut world, action.shard.2 + 3, RecoveryKind::Restart, label);
            }
            Bump => {
                world.departed.retain(|(at, _)| *at != host(1));
                record(&mut world, 1);
            }
            Third => record(&mut world, 4),
            Renew => world.renew(host(3)),
            Successor => gate = successor(&gate, &world),
            Reopen { logged } => {
                let mut reopened = Gate::succeeding(bounds(), &gate);
                let log: Vec<Action> = gate.unreleased().copied().filter(|_| logged).collect();
                reopened.rebuild(log, [], None, world.now_us).unwrap();
                gate = reopened;
            }
            Send(sent) => {
                let commands = (sent.iter())
                    .map(|sent| match sent {
                        Sent::Resume => Command::Resume,
                        Sent::Abandon => Command::Abandon { id: action.id },
                    })
                    .collect();
                let decided = tick(&mut gate, &mut world, commands);
                let accepted = vec![Decision::Accepted; sent.len()];
                assert_eq!(decided.decisions, accepted, "{name}");
            }
            Is(halt, unreleased) => {
                let read = (gate.halt(), gate.unreleased().count());
                assert_eq!(read, (halt, unreleased), "{name}");
            }
            Read(halt, unreleased) => {
                tick(&mut gate, &mut world, Vec::new());
                let read = (gate.halt(), gate.unreleased().count());
                assert_eq!(read, (halt, unreleased), "{name}");
            }
        }
    }
}

fn displaced(by_owner: bool, late: bool) -> Vec<Step> {
    let mut steps = vec![Exit(ExitStatus::Withdrawn), Read(None, 1), Later(20)];
    if late {
        steps.extend([Serve(Ended::Rerun), Read(None, 1), Later(1)]);
    }
    match by_owner {
        true => steps.extend([Serve(Ended::RoleChanged), Exit(ExitStatus::Overtaken)]),
        false => steps.push(Serve(Ended::Takeover)),
    }
    steps
}

fn quiet(unreleased: usize) -> Vec<Step> {
    [Later(1), Read(None, unreleased)].repeat(3)
}

fn resumed(unreleased: usize) -> Vec<Step> {
    [
        vec![Later(1), RESUME, Is(None, unreleased)],
        quiet(unreleased),
    ]
    .concat()
}

fn kept_baseline() -> Vec<Step> {
    vec![Omit(true), Read(None, 1), Omit(false)]
}

fn owed_under_the_store_s_halt() -> Vec<Step> {
    vec![
        Store(true),
        Read(S, 1),
        Exit(ExitStatus::Overtaken),
        Unread(true),
        Later(1),
        Read(S, 1),
        Store(false),
        Later(1),
    ]
}

fn unread_overtaken() -> Vec<Step> {
    [
        kept_baseline(),
        vec![Exit(ExitStatus::Overtaken), Unread(true), Later(1)],
        vec![Read(T, 1), Later(1), Read(T, 1), Unread(false)],
    ]
    .concat()
}

#[test]
fn the_debt_of_a_displaced_transfer_halts_takeover_once_for_the_owner_change_it_stands_for() {
    let both = [true, false];
    let mut rows: Vec<(String, Vec<Step>)> = Vec::new();
    let mut row = |name: &str, parts: &[Vec<Step>]| rows.push((name.to_owned(), parts.concat()));
    for by_owner in both {
        for late in both {
            let name = format!("written, paid and settled: owner {by_owner}, late {late}");
            row(
                &name,
                &[displaced(by_owner, late), vec![Read(T, 1)], resumed(1)],
            );
        }
        let name = format!("a resume on the tick that writes it: owner {by_owner}");
        let first = vec![RESUME, Is(T, 1)];
        row(&name, &[displaced(by_owner, true), first, resumed(1)]);
        let name = format!("restored by a reopen over its halt: owner {by_owner}");
        let reopened = vec![Read(T, 1), Reopen { logged: true }, Later(1), Read(T, 1)];
        row(&name, &[displaced(by_owner, false), reopened, resumed(1)]);
        let name = format!("restored, resumed beside stale reports: owner {by_owner}");
        let stale = vec![Read(T, 1), Reopen { logged: true }, Stale(true), Later(1)];
        let fresh = vec![RESUME, Stale(false)];
        row(&name, &[displaced(by_owner, false), stale, fresh, quiet(1)]);
        let name = format!("handed on under its halt: owner {by_owner}");
        let handed = vec![Read(T, 1), Successor, Later(1), Read(T, 1)];
        row(&name, &[displaced(by_owner, false), handed, resumed(1)]);
        let name = format!("handed on paid: owner {by_owner}");
        let paid = vec![
            Read(T, 1),
            Later(1),
            RESUME,
            Later(1),
            Read(None, 1),
            Successor,
        ];
        row(&name, &[displaced(by_owner, false), paid, quiet(1)]);
    }
    let owed = vec![Read(T, 1), Exit(ExitStatus::Withdrawn), Later(1), Successor];
    let newer = vec![Later(20), Renew, Read(T, 1)];
    row(
        "handed on owed",
        &[displaced(true, false), owed, newer, resumed(1)],
    );
    for third in both {
        let after = match third {
            true => vec![Third, Later(1), RESUME, Is(T, 1), Later(1), Read(T, 1)],
            false => resumed(1),
        };
        let name = format!("settled on the tick of its halt: a third host {third}");
        let label = vec![
            Exit(ExitStatus::Withdrawn),
            Later(20),
            Serve(Ended::Takeover),
        ];
        let halted = vec![Read(T, 1), Later(1), Read(T, 1)];
        row(&name, &[kept_baseline(), label, halted, after.clone()]);
        let name = format!("settled under its standing halt: a third host {third}");
        let read = vec![Later(20), Serve(Ended::RoleChanged), Read(T, 1)];
        row(&name, &[unread_overtaken(), read, after]);
    }
    let abandoned = vec![Send(&[Sent::Abandon, Sent::Resume]), Is(T, 0)];
    let stood = vec![Later(1), Read(T, 0)];
    row(
        "read under another halt, its row abandoned",
        &[
            owed_under_the_store_s_halt(),
            abandoned,
            stood.clone(),
            resumed(0),
        ],
    );
    let left_out = vec![Reopen { logged: false }, Later(1), RESUME, Is(T, 0)];
    row(
        "read under another halt, its row left out of a reopen's log",
        &[
            owed_under_the_store_s_halt(),
            left_out,
            stood.clone(),
            resumed(0),
        ],
    );
    let handed = vec![
        Send(&[Sent::Abandon]),
        Successor,
        Later(1),
        RESUME,
        Is(T, 0),
    ];
    row(
        "read under another halt, its row abandoned, handed on",
        &[owed_under_the_store_s_halt(), handed, stood, resumed(0)],
    );
    let taken = vec![Later(20), Took, Read(T, 1), Later(1), Again];
    row(
        "a takeover grade over its row",
        &[unread_overtaken(), taken, resumed(1)],
    );
    let bumped = vec![Later(1), Bump, Read(T, 1), Later(1), Third, Later(1)];
    row(
        "settled by a later tenure of the admitted owner",
        &[unread_overtaken(), bumped, vec![RESUME, Is(T, 1)]],
    );
    for (name, steps) in rows {
        run(&name, &steps);
    }
}
