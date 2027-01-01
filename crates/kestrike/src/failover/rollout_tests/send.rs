//! The send table gives each `Start` and `Rollback` its one entry, by the state of the gate that takes it.

use super::gate::{solo, tick};
use super::*;
use Decision::{Accepted, Refused};
use Sent::{Again, Expired, First, Foreign, Formatless, Later, Other, Renewed, Retargeted};
use State::{Admitting, Done, Halted, Held, Idle, Verifying};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    Again,
    First,
    Renewed,
    Later,
    Other,
    Expired,
    Foreign,
    Retargeted,
    Formatless,
}

const SENDS: [Sent; 9] = [
    Again, First, Renewed, Later, Other, Expired, Foreign, Retargeted, Formatless,
];

fn grant(send: Sent) -> (Release, Authorization) {
    let (id, target, color, until_us) = match send {
        Again | First => (1, NEW, A, 1_000_000_000),
        Renewed => (1, NEW, A, 2_000_000_000),
        Later => (1, NEW, B, 1_000_000_000),
        Other => (2, NEW, A, 1_000_000_000),
        Expired => (1, NEW, A, 0),
        Foreign => (1, NEW, A, 1_000_000_000),
        Retargeted => (1, OLD, A, 1_000_000_000),
        Formatless => (3, [0x33; 32], A, 1_000_000_000),
    };
    let zone = if send == Foreign { Zone(2) } else { ZONE };
    let wave = Wave { zone, color };
    let release = release(id, target);
    let authorization = approval(&release, wave, until_us);
    (release, authorization)
}

fn command(send: Sent, rollback: bool) -> Command {
    let (release, authorization) = grant(send);
    match rollback {
        true => Command::Rollback {
            order: mint(),
            release,
            authorization: authorization.returning(),
        },
        false => Command::Start {
            order: mint(),
            release,
            authorization,
        },
    }
}

/// `None` selects a fresh gate before rebuild; `Some(state)` selects a gate whose last tick reported `state`.
fn stand(at: Option<State>, rollback: bool) -> (Gate, World, Option<Command>) {
    let (mut gate, mut world) = (Gate::new(bounds()), solo());
    let Some(state) = at else {
        return (gate, world, None);
    };
    gate.rebuild([], [], None, 0).unwrap();
    let installed = (state != Idle).then(|| command(First, rollback));
    let mut read = tick(&mut gate, &mut world, Vec::from_iter(installed.clone()));
    let mut admitted = read.admitted.clone();
    for _ in 0..20 {
        if read.state == state {
            break;
        }
        match state {
            Held => world.inputs.store = false,
            Halted => world.later(10_001),
            Done => admitted
                .drain(..)
                .for_each(|action| world.complete(&action)),
            _ => {}
        }
        world.later(20);
        read = tick(&mut gate, &mut world, Vec::new());
        admitted.extend(read.admitted.iter().copied());
    }
    if state == Halted {
        world.complete(&admitted[0]);
        read = tick(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(read.state, state);
    (gate, world, installed)
}

fn waved(at: Option<State>) -> bool {
    !matches!(at, None | Some(Idle))
}

fn halted(at: Option<State>, rollback: bool) -> bool {
    at == Some(Halted) && !rollback
}

fn open(at: Option<State>, rollback: bool) -> bool {
    at.is_some() && !halted(at, rollback)
}

fn installs(at: Option<State>, rollback: bool, send: Sent) -> bool {
    let installed = match send {
        Retargeted => at == Some(Idle),
        First | Renewed => true,
        Later => at == Some(Done),
        Other => matches!(at, Some(Idle | Halted | Done)),
        Again | Expired | Foreign | Formatless => false,
    };
    open(at, rollback) && installed
}

type Governs = fn(Option<State>, bool, Sent) -> bool;
/// Each entry specifies its expected decision and installation flag, and matches a gate state, rollback flag, and
/// `Sent` variant.
type Entry = (Decision, bool, Governs);

const TABLE: [Entry; 9] = [
    (Accepted, false, |at, _, send| waved(at) && send == Again),
    (Refused(Reason::Rebuilding), false, |at, _, _| at.is_none()),
    (Refused(Reason::Halted), false, |at, back, send| {
        halted(at, back) && send != Again
    }),
    (Refused(Reason::Authorization), false, |at, back, send| {
        open(at, back) && (matches!(send, Expired | Foreign) || (send == Retargeted && waved(at)))
    }),
    (Refused(Reason::Digest), false, |at, back, send| {
        open(at, back) && send == Formatless
    }),
    (Refused(Reason::Busy), false, |at, _, send| {
        send == Other && matches!(at, Some(Admitting | Verifying | Held))
    }),
    (Refused(Reason::Store), false, |at, _, send| {
        send == Later && at == Some(Held)
    }),
    (Refused(Reason::Order), false, |at, back, send| {
        send == Later && open(at, back) && !matches!(at, Some(Held | Done))
    }),
    (Accepted, true, installs),
];

/// An owned snapshot lets the walk compare the installed wave across a mutable `tick`.
fn held(gate: &Gate) -> Option<(Release, Authorization)> {
    (gate.installed()).map(|(release, authorization)| (release.clone(), *authorization))
}

/// The wave that `command` installs.
fn carried(command: &Command) -> Option<(Release, Authorization)> {
    match command {
        Command::Start {
            release,
            authorization,
            ..
        }
        | Command::Rollback {
            release,
            authorization,
            ..
        } => Some((release.clone(), *authorization)),
        _ => None,
    }
}

fn brief(wave: &Option<(Release, Authorization)>) -> Option<(u64, Color, u64)> {
    (wave.as_ref()).map(|(release, granted)| (release.id, granted.wave().color, granted.until_us()))
}

/// What an installed wave shows of its row in [`grant`]: the release, the color and the end.
fn shown(wave: &Option<(Release, Authorization)>) -> Option<(Release, Color, u64)> {
    (wave.as_ref())
        .map(|(release, granted)| (release.clone(), granted.wave().color, granted.until_us()))
}

fn walk(table: &[Entry]) -> Vec<String> {
    let mut failures = Vec::new();
    let stands = std::iter::once(None).chain(State::ALL.map(Some));
    let sends = stands.flat_map(|at| SENDS.map(|send| (at, send)));
    for (at, send) in sends.filter(|&(at, send)| send != Again || waved(at)) {
        for (back, behind) in [(false, false), (true, false), (false, true), (true, true)] {
            let pair = format!("{at:?} rollback={back} behind a rollback={behind} {send:?}");
            let governs = |entry: &&Entry| (entry.2)(at, back, send);
            let governing: Vec<&Entry> = table.iter().filter(governs).collect();
            let [(decision, installs, _)] = governing[..] else {
                failures.push(format!("{pair}: {} entries govern", governing.len()));
                continue;
            };
            let (mut gate, mut world, installed) = stand(at, behind);
            world.later(1);
            let ahead = held(&gate);
            let sent = match (send, installed) {
                (Again, Some(installed)) => installed,
                _ => command(send, back),
            };
            let carried = carried(&sent);
            let decided = tick(&mut gate, &mut world, vec![sent]).decisions;
            let latched = gate.halt().is_some();
            if decided != [*decision] || latched != (at == Some(Halted) && !installs) {
                let stated = format!("the entry states {decision:?}, the gate {decided:?}");
                failures.push(format!("{pair}: {stated}, halt {latched}"));
            }
            let (stated, wave) = match installs {
                true => ("an install", carried),
                false => ("no install", ahead.clone()),
            };
            if held(&gate) != wave {
                let (was, now) = (brief(&ahead), brief(&held(&gate)));
                let holds = format!("the gate holds {now:?} behind {was:?}");
                failures.push(format!("{pair}: the entry states {stated}, {holds}"));
            }
            if *installs && shown(&held(&gate)) != shown(&Some(grant(send))) {
                failures.push(format!("{pair}: the installed wave is not its row's"));
            }
        }
    }
    failures
}

#[test]
fn each_start_and_rollback_meets_the_one_entry_of_the_send_table_and_the_gate_decides_as_it_states()
{
    assert_eq!(walk(&TABLE), [""; 0]);
}

#[test]
fn control_a_missing_entry_a_pair_under_two_entries_another_decision_and_an_idle_pair_s_install_flag_each_fail_the_walk()
 {
    let short = walk(&TABLE[1..]);
    assert_eq!(short.len(), 20, "{short:?}");
    assert!(
        short
            .iter()
            .all(|line| line.ends_with("Again: 0 entries govern"))
    );
    let mut doubled = TABLE.to_vec();
    doubled.push((Accepted, true, |at, _, send| {
        at == Some(Idle) && send == First
    }));
    let twice = walk(&doubled);
    assert_eq!(twice.len(), 4, "{twice:?}");
    assert!(
        twice
            .iter()
            .all(|line| line.ends_with("First: 2 entries govern"))
    );
    let mut busy = TABLE;
    busy[2].0 = Refused(Reason::Busy);
    let other = walk(&busy);
    assert_eq!(other.len(), 16, "{other:?}");
    let stated = "the entry states Refused(Busy), the gate [Refused(Halted)]";
    assert!(other.iter().all(|line| line.contains(stated)));
    let mut unflagged = TABLE.to_vec();
    unflagged[8] = (Accepted, false, |at, back, send| {
        at == Some(Idle) && installs(at, back, send)
    });
    unflagged.push((Accepted, true, |at, back, send| {
        at != Some(Idle) && installs(at, back, send)
    }));
    let kept = walk(&unflagged);
    assert_eq!(kept.len(), 16, "{kept:?}");
    let idle = |line: &String| {
        line.starts_with("Some(Idle) ") && line.contains("the entry states no install")
    };
    assert!(kept.iter().all(idle), "{kept:?}");
}
