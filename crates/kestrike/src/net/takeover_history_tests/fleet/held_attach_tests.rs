use super::held_attach::{Armed, Land, Stall};
use super::*;
use crate::host::Exit;

/// `CELL` and `SHARD` identify s3's cell and shard. `SECOND` identifies H2, s3's replacement standby.
const CELL: usize = 2;
const SHARD: u32 = 3;
const SECOND: usize = 2;
const OBSERVE: u64 = 120;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Replaced,
    Stuck,
}

fn two_loops(root: u64) -> Config {
    let mut config = Config::standby_loss(root);
    config.shape.reconcilers = 2;
    config
}

struct Row {
    stall: Stall,
    report: Report,
    credit: Verdict,
}

fn armed(root: u64, stall: Stall) -> Row {
    let case = Armed::hold(stall);
    let report = run(&two_loops(root)).expect("a run that ends");
    let credit = report.credit();
    let stall = case.observed();
    Row {
        stall: stall.expect("the armed case"),
        report,
        credit,
    }
}

fn stall_of(actor: usize, form: Form, land: Land, lingers: bool) -> Stall {
    Stall {
        actor,
        only: Some(CELL),
        second: (form == Form::Replaced).then_some(SECOND),
        second_after: 10,
        refuse: form == Form::Stuck,
        land,
        lingers,
        observe: OBSERVE,
        ..Stall::default()
    }
}

fn sender(root: u64) -> usize {
    let stops = |actor: usize| {
        let stall = Stall {
            actor,
            only: Some(CELL),
            ..Stall::default()
        };
        let held = armed(root, stall).stall.held;
        held.is_some_and(|held| (held.cell, held.member) == (CELL, SECOND))
    };
    let found = (0..2).find(|&actor| stops(actor));
    found.expect("a loop that reaches the first attach request for s3's volume")
}

fn retired(row: &Row) -> bool {
    let exits = &row.report.duties.exits;
    exits
        .iter()
        .any(|(shard, _, exit, _)| *shard == SHARD && matches!(exit, Exit::Retire(_)))
}

fn judged(root: u64, form: Form, lingers: bool) {
    let actor = sender(root);
    let row = armed(root, stall_of(actor, form, Land::Behind(0), lingers));
    let (stall, report) = (&row.stall, &row.report);
    let held = stall
        .held
        .as_ref()
        .expect("a loop stopped at its attach request");
    let since = |round: Option<u64>| round.map(|round| round - held.round);
    println!(
        "row: root {root} loop {actor} {form:?} lingers {lingers}: sent {}, gone {:?} landed {:?} exit {:?} \
         (rounds behind the stop), order breaks {}, rounds with no tenure {}, credit {:?}",
        held.sent,
        since(stall.gone),
        since(stall.landed),
        stall.exit,
        stall.breaks.len(),
        stall.no_tenure,
        row.credit.rule(),
    );
    assert!(stall.gone.is_some(), "the peer loop marks the entry gone");
    assert!(stall.breaks.is_empty(), "{:?}", stall.breaks);
    assert!(report.recon.breaks.is_empty(), "{:?}", report.recon.breaks);
    assert!(!retired(&row), "{:?}", stall.exit);
    assert!(report.duties.exits.is_empty() && report.hosts.parks.is_empty());
    assert_eq!(stall.no_tenure, 0);
    let taken_over = Verdict::Fail(hosts::STANDBY_LOSS_TAKEOVER, "1 takeovers".into());
    let (credit, owners) = match form {
        Form::Replaced => (taken_over, vec![(5, 1001)]),
        Form::Stuck => (Verdict::Pass, Vec::new()),
    };
    assert_eq!(row.credit, credit, "{}", report.summary());
    assert_eq!(report.failures().next(), None, "{}", report.summary());
    assert_eq!(super::host_tests::taken(report), owners);
    assert!(!held.sent && stall.landed.is_none());
}

#[test]
fn an_attach_stopped_ahead_of_its_spend_ends_no_owner_behind_a_replaced_standby_s_gone_mark() {
    for root in ROOTS {
        judged(root, Form::Replaced, false);
        judged(root, Form::Replaced, true);
    }
}

#[test]
fn an_attach_stopped_ahead_of_its_spend_ends_no_owner_behind_a_stuck_entry_s_gone_mark() {
    for root in ROOTS {
        judged(root, Form::Stuck, false);
        judged(root, Form::Stuck, true);
    }
}

#[test]
#[should_panic(expected = "a held attach case is armed")]
fn a_shared_run_refuses_an_armed_held_attach_case() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    let _case = Armed::hold(stall_of(0, Form::Stuck, Land::Unset, false));
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "a held attach case is armed")]
fn a_replay_refuses_an_armed_held_attach_case() {
    let config = two_loops(1);
    let recording = Recording {
        identity: config.identity(),
        tape: Vec::new(),
    };
    let _case = Armed::hold(stall_of(0, Form::Stuck, Land::Unset, false));
    let _ = replay(&config, &recording);
}

#[test]
fn a_held_attach_case_disarms_when_its_run_unwinds() {
    let unwound = std::panic::catch_unwind(|| {
        let _case = Armed::hold(stall_of(0, Form::Stuck, Land::Unset, false));
        assert!(super::held_attach::armed());
        panic!("the run unwinds");
    });
    let message = unwound.expect_err("the run unwinds");
    assert_eq!(message.downcast_ref::<&str>(), Some(&"the run unwinds"));
    assert!(!super::held_attach::armed());
}

#[test]
fn a_second_held_attach_case_is_refused_and_leaves_the_armed_case_as_it_stands() {
    let first = Armed::hold(stall_of(0, Form::Stuck, Land::Unset, false));
    let second = std::panic::catch_unwind(|| {
        let _case = Armed::hold(stall_of(1, Form::Stuck, Land::Unset, false));
    });
    assert!(second.is_err());
    let kept = first.observed().map(|stall| stall.actor);
    assert_eq!(kept, Some(0));
}
