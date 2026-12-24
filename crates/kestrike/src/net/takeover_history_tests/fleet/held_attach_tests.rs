use super::held_attach::{Land, STALL, Stall};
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
    STALL.with(|armed| *armed.borrow_mut() = Some(stall));
    let report = run(&two_loops(root)).expect("a run that ends");
    let credit = report.credit();
    let stall = STALL.with(|armed| armed.borrow_mut().take());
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
    assert_eq!(row.credit, Verdict::Pass, "{}", report.summary());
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
