//! The pool queues every job at its dispatch, and the next idle helper thread takes it.
//! `poll` returns the next terminal of the current attempt while `adopt`, the terminals this tick's earlier
//! polls received, stays below the adoption bound; it releases every terminal's charge and waits for none.
//!
//! The first test: a pool of one helper thread, so terminals arrive in dispatch order, started with an
//! adoption bound of 1 and of 2, and more jobs dispatched than the bound, each under its own charge. Every
//! dispatch leaves the pool busy with one more live job. The owner then only polls: a tick is the polls that
//! share one counter, up to the first that returns nothing. Each tick must return exactly the bound's count
//! of terminals and then nothing while the pool is still busy, the next ticks return the rest, and each
//! terminal lowers `held()` by its job's charge. A second test cancels the attempt after the dispatches:
//! the stale terminals count against each tick's bound, release their charges, and no poll returns one. The
//! control dispatches no more jobs than the bound, and one tick returns them all.
//!
//! The pools start under the default `helpers::WAIT`, so an admitted poll waits for a running job's
//! terminal and the counts do not depend on thread timing. Each test decides what it saw into a value and
//! asserts last.

use super::super::test_recovery;
use super::RecoveryLimits;
use super::helpers::{Charge, Helpers, Output, Panicked};
use super::helpers_tests::job;

/// One poll of a tick: what it returned, and the live jobs and held charge after it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Poll {
    returned: Option<&'static str>,
    live: u32,
    held: Charge,
}

/// One tick: its polls up to the first that returned nothing, the terminals its counter counted, and
/// whether a dispatched job's terminal was still to come at its end.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tick {
    polls: Vec<Poll>,
    counted: u32,
    busy: bool,
}

/// What a history saw: after each dispatch whether the pool was busy and its live jobs, then the ticks
/// until the pool was no longer busy.
#[derive(Debug, PartialEq, Eq)]
struct History {
    queued: Vec<(bool, u32)>,
    ticks: Vec<Tick>,
}

/// The charge of the job dispatched at `position`: each job's differs, so a release names its job.
fn charge(position: usize) -> Charge {
    Charge {
        input: 4096 * (position + 1),
        output: 100 * (position + 1),
    }
}

#[unit_fixture]
fn charges(jobs: usize) -> Vec<Charge> {
    (0..jobs).map(charge).collect()
}

#[unit_fixture]
/// The sum of `charges`.
fn sum(charges: &[Charge]) -> Charge {
    charges
        .iter()
        .fold(Charge::default(), |sum, charge| Charge {
            input: sum.input + charge.input,
            output: sum.output + charge.output,
        })
}

fn name(terminal: Result<Output, Panicked>) -> &'static str {
    match terminal {
        Ok(Output::Freed) => "freed",
        Ok(_) => "another output",
        Err(Panicked) => "panicked",
    }
}

/// Starts a pool of one helper with the adoption bound `adopt`, dispatches `jobs` free jobs, cancels the
/// attempt when `cancel` is set, and then polls tick by tick with no further dispatch.
fn history(adopt: u32, jobs: usize, cancel: bool) -> Result<History, String> {
    let limits = RecoveryLimits {
        helpers: 1,
        jobs: 8,
        input_bytes: 1 << 30,
        output_bytes: 1 << 30,
        adopt,
        ..test_recovery()
    };
    let mut helpers =
        Helpers::start(limits, 1).map_err(|error| format!("premise: the pool starts: {error}"))?;
    let mut queued = Vec::new();
    for position in 0..jobs {
        if !helpers.reserve(charge(position)) {
            return Err(format!("premise: the pool reserves job {position}"));
        }
        if !helpers.dispatch(charge(position), job()) {
            return Err(format!("premise: the pool takes job {position}"));
        }
        queued.push((helpers.busy(), helpers.held().0));
    }
    if cancel {
        helpers.cancel();
    }
    let mut ticks = Vec::new();
    // The bounds keep both loops finite if a broken pool stays busy or never returns nothing.
    while helpers.busy() && ticks.len() < jobs + 2 {
        let mut counted = 0;
        let mut polls = Vec::new();
        while polls.len() < jobs + 2 {
            let returned = helpers.poll(&mut counted).map(name);
            let (live, held) = helpers.held();
            polls.push(Poll {
                returned,
                live,
                held,
            });
            if returned.is_none() {
                break;
            }
        }
        ticks.push(Tick {
            polls,
            counted,
            busy: helpers.busy(),
        });
    }
    Ok(History { queued, ticks })
}

#[unit_fixture]
/// What the adoption bound agrees for `jobs` jobs under the bound `adopt`: every dispatch leaves the pool busy with one
/// more live job, and each tick receives the bound's count of the terminals still to come, in dispatch
/// order, or all that are left. A poll returns each one, or none when `stale`; each releases its charge.
fn agreed(adopt: u32, jobs: usize, stale: bool) -> History {
    let charges = charges(jobs);
    let mut rest = &charges[..];
    let mut ticks = Vec::new();
    while !rest.is_empty() {
        let counted = rest.len().min(adopt as usize);
        let mut polls = Vec::new();
        for _ in 0..counted {
            rest = &rest[1..];
            if !stale {
                polls.push(Poll {
                    returned: Some("freed"),
                    live: rest.len() as u32,
                    held: sum(rest),
                });
            }
        }
        polls.push(Poll {
            returned: None,
            live: rest.len() as u32,
            held: sum(rest),
        });
        ticks.push(Tick {
            polls,
            counted: counted as u32,
            busy: !rest.is_empty(),
        });
    }
    History {
        queued: (1..=jobs as u32).map(|live| (true, live)).collect(),
        ticks,
    }
}

/// The terminals each tick's polls returned.
fn returned(history: &History) -> Vec<usize> {
    (history.ticks.iter())
        .map(|tick| {
            tick.polls
                .iter()
                .filter(|poll| poll.returned.is_some())
                .count()
        })
        .collect()
}

/// with more jobs than the bound, each tick's polls return the bound's count of terminals and
/// then nothing while the pool is busy, and each terminal releases its job's charge.
#[test]
fn a_tick_returns_the_adoption_bound_of_terminals_and_the_next_ticks_the_rest() {
    let one = history(1, 3, false);
    let two = history(2, 5, false);
    assert_eq!(
        (one.as_ref().map(returned), two.as_ref().map(returned)),
        (Ok(vec![1, 1, 1]), Ok(vec![2, 2, 1])),
        "one tick's polls return at most the adoption bound of terminals"
    );
    assert_eq!(
        (one, two),
        (Ok(agreed(1, 3, false)), Ok(agreed(2, 5, false))),
        "each job is queued at its dispatch, and each terminal releases its charge"
    );
}

/// a terminal of a cancelled attempt counts against the tick's bound, releases its charge and is
/// returned by no poll.
#[test]
fn a_stale_terminal_counts_against_the_ticks_bound_and_no_poll_returns_it() {
    let seen = history(2, 3, true);
    let counted = seen.as_ref().map(|history| {
        history
            .ticks
            .iter()
            .map(|tick| tick.counted)
            .collect::<Vec<_>>()
    });
    assert_eq!(
        counted,
        Ok(vec![2, 1]),
        "one tick receives at most the adoption bound of terminals, stale ones included"
    );
    assert_eq!(
        seen,
        Ok(agreed(2, 3, true)),
        "a stale terminal releases its charge and no poll returns it"
    );
}

/// The control: with no more jobs than the bound, one tick's polls return every terminal.
#[test]
fn a_tick_returns_every_terminal_when_the_jobs_fit_the_adoption_bound() {
    let one = history(1, 1, false);
    let two = history(2, 2, false);
    assert_eq!(
        (one.as_ref().map(returned), two.as_ref().map(returned)),
        (Ok(vec![1]), Ok(vec![2])),
        "one tick's polls return the terminals within the adoption bound"
    );
    assert_eq!(
        (one, two),
        (Ok(agreed(1, 1, false)), Ok(agreed(2, 2, false))),
        "each job is queued at its dispatch, and each terminal releases its charge"
    );
}
