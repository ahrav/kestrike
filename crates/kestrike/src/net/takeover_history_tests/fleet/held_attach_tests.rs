use super::held_attach::{Land, STALL, Stall};
use super::*;
use crate::failover::zone_loop::status::Blocker;
use crate::host::Exit;
use crate::host::duties::tests::RELISTED_CONFIRMED;

/// `CELL` and `SHARD` identify s3's cell and shard. `SECOND` identifies H2, s3's replacement standby.
const CELL: usize = 2;
const SHARD: u32 = 3;
const SECOND: usize = 2;
const OBSERVE: u64 = 120;
const PHASES: u64 = 30;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";
const UNSCRIPTED: &str = "a tenure's serving duties ended at an exit its scenario does not script";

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
    expected: Verdict,
}

fn armed(root: u64, stall: Stall) -> Row {
    STALL.with(|armed| *armed.borrow_mut() = Some(stall));
    let report = run(&two_loops(root)).expect("a run that ends");
    let (credit, expected) = (report.credit(), hosts::expected(&report));
    let stall = STALL.with(|armed| armed.borrow_mut().take());
    Row {
        stall: stall.expect("the armed case"),
        report,
        credit,
        expected,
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
    let sends = |actor: usize| {
        let stall = Stall {
            actor,
            only: Some(CELL),
            ..Stall::default()
        };
        let held = armed(root, stall).stall.held;
        held.is_some_and(|held| (held.cell, held.member) == (CELL, SECOND))
    };
    let found = (0..2).find(|&actor| sends(actor));
    found.expect("a loop that sends the first attach request for s3's volume")
}

fn retired(row: &Row) -> bool {
    let exits = &row.report.duties.exits;
    exits
        .iter()
        .any(|(shard, _, exit, _)| *shard == SHARD && matches!(exit, Exit::Retire(_)))
}

fn shown(root: u64, actor: usize, form: Form, row: &Row) -> String {
    let stall = &row.stall;
    let held = stall.held.as_ref().expect("a held request");
    let since = |round: Option<u64>| round.map(|round| round - held.round);
    let near = |at: &&u64| stall.gone.is_some_and(|gone| **at + 15 >= gone);
    let listings: Vec<u64> = (stall.listed_at.iter().filter(near))
        .map(|at| at - held.round)
        .take(6)
        .collect();
    format!(
        "row: root {root} loop {actor} {form:?} {:?} lingers {} second listing rule {}: peer requests refused {}, \
         ended {:?} gone {:?} \
         landed {:?} unlisted {:?} owner listings {listings:?} exit {:?} torn {:?} (rounds behind the request), \
         order breaks {}, GETs exact {:?} missing {:?} unserved {:?} interrupted {}, rounds with no tenure {:?}, \
         parks {}, credit {:?}, last {}",
        stall.land,
        stall.lingers,
        RELISTED_CONFIRMED.with(std::cell::Cell::get),
        stall.refused,
        since(stall.ended),
        since(stall.gone),
        since(stall.landed),
        since(stall.unlisted),
        since(stall.exit.as_ref().map(|(round, _)| *round)),
        since(stall.torn),
        stall.breaks.len(),
        stall.exact,
        stall.missing,
        stall.unserved,
        stall.interrupted,
        stall.no_tenure,
        row.report.hosts.parks.len(),
        row.credit.rule(),
        stall.last,
    )
}

fn judged(row: &Row) {
    let (stall, report) = (&row.stall, &row.report);
    assert_eq!(stall.breaks.len(), 1, "{:?}", stall.trace);
    assert_eq!(report.recon.breaks, stall.breaks);
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    assert_eq!((stall.missing, stall.unserved), ([0; 2], [0; 2]));
    assert_eq!(row.expected.rule(), Some(ORDER));
    let retire = Blocker::RetirementRequested;
    let mut runs = report.recon.runs.iter();
    let requested =
        runs.any(|(shard, blocker, _, end)| (*shard, *blocker, *end) == (SHARD, retire, None));
    if !retired(row) {
        assert!(report.duties.exits.is_empty() && report.hosts.parks.is_empty());
        assert!(report.failures().next().is_none());
        assert_eq!(row.credit.rule(), Some(ORDER));
        assert!(!requested, "{:?}", report.recon.runs);
        assert_eq!(stall.no_tenure, [0; 2]);
        assert!(stall.exact[1] > 0);
        return;
    }
    let [park] = &report.hosts.parks[..] else {
        panic!("{:?}", report.hosts.parks);
    };
    assert!(park.shard == SHARD && park.left.is_none(), "{park:?}");
    assert!(matches!(park.exit, Exit::Retire(_)), "{park:?}");
    assert_eq!(report.duties.exits.len(), 1);
    let flip = Verdict::Fail(oracles::FLIP_REQUEST, "1 requests".into());
    assert_eq!(report.verdicts.keeps_volume, flip);
    assert_eq!(row.credit.rule(), Some(UNSCRIPTED));
    assert!(requested, "{:?}", report.recon.runs);
    let (torn, done) = (stall.torn.unwrap(), stall.done.unwrap());
    assert_eq!(u64::from(stall.no_tenure[1]), done - torn);
}

fn sweep(form: Form, lingers: bool, retiring: usize) {
    let confirms = RELISTED_CONFIRMED.with(std::cell::Cell::get);
    for root in ROOTS {
        let actor = sender(root);
        let mut retires = Vec::new();
        for k in 0..PHASES {
            let row = armed(root, stall_of(actor, form, Land::Behind(k), lingers));
            judged(&row);
            println!("{}", shown(root, actor, form, &row));
            if retired(&row) {
                retires.push(k);
            }
        }
        println!(
            "row: root {root} loop {actor} {form:?} lingers {lingers} second listing rule {confirms}: the owner \
             ended Retire in {} of {PHASES} landing rounds, at {retires:?}",
            retires.len()
        );
        assert_eq!(retires.len(), retiring);
    }
}

#[test]
fn a_held_attach_behind_a_replaced_standby_s_gone_mark_retires_the_owner_in_3_of_30_rounds() {
    sweep(Form::Replaced, false, 3);
}

#[test]
fn a_held_attach_behind_a_stuck_entry_s_gone_mark_retires_the_owner_in_3_of_30_rounds() {
    sweep(Form::Stuck, false, 3);
}

#[test]
fn a_lingering_detach_behind_a_replaced_standby_retires_the_owner_in_every_round() {
    sweep(Form::Replaced, true, PHASES as usize);
}

#[test]
fn a_lingering_detach_behind_a_stuck_entry_retires_the_owner_in_every_round() {
    sweep(Form::Stuck, true, PHASES as usize);
}

#[test]
fn under_the_second_listing_rule_the_owner_stays_unless_the_detach_lingers() {
    RELISTED_CONFIRMED.with(|rule| rule.set(true));
    for form in [Form::Replaced, Form::Stuck] {
        sweep(form, false, 0);
        sweep(form, true, 17);
    }
    RELISTED_CONFIRMED.with(|rule| rule.set(false));
}

#[test]
fn a_held_attach_that_never_lands_keeps_the_owner_and_the_run_s_credit() {
    let unarmed = run(&two_loops(1)).expect("a run that ends");
    assert_eq!(unarmed.credit(), Verdict::Pass, "{}", unarmed.summary());
    for root in ROOTS {
        let actor = sender(root);
        for form in [Form::Replaced, Form::Stuck] {
            let row = armed(root, stall_of(actor, form, Land::Never(12), false));
            println!("{}", shown(root, actor, form, &row));
            let (stall, report) = (&row.stall, &row.report);
            assert_eq!(row.credit, Verdict::Pass, "{}", report.summary());
            assert!(report.duties.exits.is_empty() && report.recon.breaks.is_empty());
            assert!(stall.gone.is_some() && stall.landed.is_none());
            assert!(stall.exact[0] > 0);
            assert_eq!((stall.missing, stall.unserved), ([0; 2], [0; 2]));
            assert_eq!(stall.no_tenure, [0; 2]);
        }
    }
}
