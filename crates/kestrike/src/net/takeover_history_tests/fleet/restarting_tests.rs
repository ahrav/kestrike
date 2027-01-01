//! The restart cells, H3's restart of s3 under a store fault of its owner process, and the takeover cells, H5's
//! takeover of H0's third shard under one, with the altered reports and planted controls of their rules and
//! witnesses.

use super::degraded::{FAULT_ROUNDS, LATENCY_ROUNDS};
use super::degraded_tests::{failed_at, judged, rerun_at, unrun};
use super::faults::Window;
use super::hosts;
use super::oracles;
use super::repair_tests::planted;
use super::restarting::{Cell, Ending, Incarnation, owner_actor};
use super::volume_tests::passing;
use super::*;
use crate::failover::report::{RecoveryCheck, StoreClass};
use crate::storage::store::Key;

const SHARD: u32 = hosts::FAULTED as u32 + 1;

fn window(report: &Report) -> &Window {
    let actor = owner_actor(hosts::FAULTED);
    let mut windows = report.degraded.windows.iter();
    windows
        .find(|window| window.reach.holds(actor))
        .expect("the restart cell's store window")
}

fn incarnations(report: &Report) -> &[Incarnation] {
    &report.degraded.restarts.incarnations
}

/// The positions in the log of the restarts of [`SHARD`] that ran in its owner's process. The log also holds the
/// incarnations of other hosts' owner processes: the takeover periods of the shard's standby after a held restart.
fn own_at(report: &Report) -> Vec<usize> {
    let actor = owner_actor(hosts::FAULTED);
    let all = incarnations(report).iter().enumerate();
    let own = all.filter(|(_, of)| (of.shard, of.actor, of.takeover) == (SHARD, actor, false));
    own.map(|(at, _)| at).collect()
}

/// The restarts of [`SHARD`] that ran in its owner's process, in order.
fn restarts(report: &Report) -> Vec<&Incarnation> {
    let own = own_at(report).into_iter();
    own.map(|at| &incarnations(report)[at]).collect()
}

/// The place of the rerun rule's failure in `report`. Every clause of the rule returns one text, so a control
/// names its clause by the place.
fn rerun_place(report: &Report) -> String {
    match oracles::degraded(report) {
        Some(Verdict::Fail(rule, at)) if rule == oracles::RESTART_RERUN => at,
        other => panic!("the rerun rule fails: {other:?}"),
    }
}

/// The position in the log of the takeover of [`SHARD`] by its standby that returned a tenure.
fn superseding_at(report: &Report) -> Option<usize> {
    let standby = report.shards[hosts::FAULTED].standby.get();
    let mut all = incarnations(report).iter();
    all.position(|of| {
        (of.shard, of.host, of.takeover) == (SHARD, standby, true) && served(of).is_some()
    })
}

fn served(incarnation: &Incarnation) -> Option<Tenure> {
    match incarnation.ending {
        Ending::Tenure { tenure, .. } => Some(tenure),
        _ => None,
    }
}

fn activated(report: &Report) -> Vec<Tenure> {
    activated_on(report, SHARD)
}

fn activated_on(report: &Report, shard: u32) -> Vec<Tenure> {
    let activations = report.evidence.activations.iter();
    let of_shard = activations.filter(|(of, ..)| of.get() == shard);
    of_shard.skip(1).map(|(_, tenure, _, _)| *tenure).collect()
}

fn window_cell(config: &Config) -> Report {
    let report = passing(config);
    let window = window(&report);
    assert_eq!(window.healed(), Some(window.fired + FAULT_ROUNDS));
    for shard in report
        .shards
        .iter()
        .filter(|of| of.placement.shard.get() != SHARD)
    {
        assert_eq!(shard.recoveries.len(), 1, "{:?}", shard.placement.shard);
    }
    let last = *restarts(&report).last().expect("a restart");
    let tenure = served(last).expect("the last restart serves");
    assert_eq!(activated(&report), [tenure]);
    assert_eq!(tenure.a, 2 * (u64::from(last.from) + 1));
    assert_eq!(last.commands, ["report", "preempt", "report"]);
    // The restart that serves sends exactly its intended operations on its two records.
    assert_eq!(records_sent(&report, last), [(4, 0), (2, 1)], "{last:?}");
    // The store holds the bump at the restart's return, and the tenure recovery returned names it.
    let returned = last.returned.expect("the returned tenure's target");
    assert_eq!((last.to, returned.attempts), (last.from + 1, last.from + 1));
    assert_eq!(owners::tenure_at(returned), tenure);
    report
}

/// The reads and writes `of` sent on its shard's volume record and on its shard record.
fn records_sent(report: &Report, of: &Incarnation) -> [(u64, u64); 2] {
    let cell = (report.shards.iter()).find(|cell| cell.placement.shard.get() == of.shard);
    let placement = cell.expect("the incarnation's cell").placement;
    let sent = |key: Key| {
        let found = of.sent.iter().find(|(at, _)| *at == key);
        found.map_or((0, 0), |(_, sent)| (sent.reads, sent.writes))
    };
    [
        sent(Key::Volume(placement.volume)),
        sent(Key::Shard(placement.shard)),
    ]
}

/// Adds `reads` reads and `writes` writes of `key` to incarnation `at` of `report`, to its actor's whole-run counts
/// and to its actor's counts in the store window that faults the actor, from the snapshot that closes the span of
/// the incarnation's round on, so the incarnation's requests, the span's and the run's stay equal.
fn send_more(report: &mut Report, at: usize, key: Key, (reads, writes): (u64, u64)) {
    count_more(report, at, key, &|sent| {
        sent.reads += reads;
        sent.writes += writes;
    });
}

/// Counts one more stopped request of `key` in incarnation `at` of `report`, wherever [`send_more`] adds a request.
fn stop_more(report: &mut Report, at: usize, key: Key) {
    count_more(report, at, key, &|sent| sent.stopped += 1);
}

/// The first incarnation of `report` an outage stopped at its one request, with the key of that request.
fn stopped_at(report: &Report) -> (usize, Key) {
    let rows = incarnations(report).iter().enumerate();
    let mut stopped = rows.filter_map(|(at, of)| match of.sent.as_slice() {
        [(key, sent)] if sent.stopped == 1 && sent.reads + sent.writes == 1 => Some((at, *key)),
        _ => None,
    });
    stopped
        .next()
        .expect("an incarnation stopped at its one request")
}

/// Applies `add` to the count of `key` in incarnation `at` of `report`, in its actor's whole-run counts and in its
/// actor's counts in the store window that faults the actor, from the snapshot that closes the span of the
/// incarnation's round on.
fn count_more(
    report: &mut Report,
    at: usize,
    key: Key,
    add: &dyn Fn(&mut crate::storage::store::sim::Sent),
) {
    use super::faults::Close;
    let of = &mut report.degraded.restarts.incarnations[at];
    match of.sent.iter_mut().find(|(held, _)| *held == key) {
        Some((_, sent)) => add(sent),
        None => {
            of.sent.push((key, Default::default()));
            add(&mut of.sent.last_mut().expect("the pushed entry").1);
        }
    }
    let (actor, round) = (of.actor, of.round);
    add(total(report, actor, key));
    let windows = report.degraded.windows.iter_mut();
    for window in windows.filter(|window| window.reach.holds(actor)) {
        if let Close::Healed {
            round: healed,
            counts,
            after,
        } = &mut window.close
        {
            if round < *healed {
                add(counts.entry((actor, key)).or_default());
            }
            if let Some(after) = after.as_mut() {
                add(after.entry((actor, key)).or_default());
            }
        }
    }
}

/// Takes the requests of every page key out of incarnation `at` of `report`: out of the incarnation, out of its
/// actor's whole-run counts and out of its actor's counts in the store window that faults the actor, wherever
/// [`count_more`] counts a request, and drops each row and each count that then holds none. A run that ended ahead
/// of its fence sent no request of a page key, so an alteration that logs a run which reached its fence as turned
/// down ahead of it takes the run's page rows with its ending.
pub(super) fn drop_pages(report: &mut Report, at: usize) {
    use super::faults::Close;
    let paged = |key: &Key| matches!(key, Key::Page(..));
    let of = &report.degraded.restarts.incarnations[at];
    let actor = of.actor;
    let rows: Vec<_> = (of.sent.iter().filter(|(key, _)| paged(key)))
        .copied()
        .collect();
    for (key, sent) in rows {
        count_more(report, at, key, &|held| {
            held.reads -= sent.reads;
            held.writes -= sent.writes;
            held.stopped -= sent.stopped;
        });
    }
    let none = crate::storage::store::sim::Sent::default();
    let log = &mut report.degraded.restarts;
    log.incarnations[at]
        .sent
        .retain(|(key, sent)| !paged(key) || *sent != none);
    log.totals
        .retain(|((of, key), sent)| *of != actor || !paged(key) || *sent != none);
    for window in &mut report.degraded.windows {
        if let Close::Healed { counts, after, .. } = &mut window.close {
            for count in [Some(counts), after.as_mut()].into_iter().flatten() {
                count.retain(|(of, key), sent| *of != actor || !paged(key) || *sent != none);
            }
        }
    }
}

/// Takes one read of `key` from incarnation `at` of `report`, from its actor's whole-run counts and from its actor's
/// counts in the store window that faults the actor, from the snapshot that closes the span of the incarnation's
/// round on, so the incarnation's requests, the span's and the run's stay equal.
fn send_fewer(report: &mut Report, at: usize, key: Key) {
    use super::faults::Close;
    let of = &mut report.degraded.restarts.incarnations[at];
    let row = of.sent.iter_mut().find(|(held, _)| *held == key);
    row.expect("the incarnation's reads").1.reads -= 1;
    let (actor, round) = (of.actor, of.round);
    total(report, actor, key).reads -= 1;
    let windows = report.degraded.windows.iter_mut();
    for window in windows.filter(|window| window.reach.holds(actor)) {
        if let Close::Healed {
            round: healed,
            counts,
            after,
        } = &mut window.close
        {
            if round < *healed {
                counts
                    .get_mut(&(actor, key))
                    .expect("the span's count")
                    .reads -= 1;
            }
            if let Some(after) = after.as_mut() {
                after
                    .get_mut(&(actor, key))
                    .expect("the window's count")
                    .reads -= 1;
            }
        }
    }
}

/// `actor`'s whole-run count of `key` in `report`'s incarnation log, added at zero when the log holds none.
fn total(report: &mut Report, actor: u32, key: Key) -> &mut crate::storage::store::sim::Sent {
    let totals = &mut report.degraded.restarts.totals;
    let at = totals.iter().position(|(held, _)| *held == (actor, key));
    let at = at.unwrap_or_else(|| {
        totals.push(((actor, key), Default::default()));
        totals.len() - 1
    });
    &mut totals[at].1
}

/// Sets `report`'s whole-run counts to the sum of its incarnations' requests, after an alteration that removed
/// incarnations.
fn retotal(report: &mut Report) {
    let log = &mut report.degraded.restarts;
    log.totals.clear();
    for at in 0..log.incarnations.len() {
        let actor = report.degraded.restarts.incarnations[at].actor;
        for (key, sent) in report.degraded.restarts.incarnations[at].sent.clone() {
            let sum = total(report, actor, key);
            sum.reads += sent.reads;
            sum.writes += sent.writes;
            sum.stopped += sent.stopped;
        }
    }
}

/// Adds one read of `key` by `actor` to the snapshot that closes the fault span of `report`'s first store window, and
/// with `first` to the one that closes its first recovery window instead: a request inside the span and outside
/// every incarnation.
fn stray(report: &mut Report, actor: u32, key: Key, first: bool) {
    let super::faults::Close::Healed { counts, after, .. } = &mut report.degraded.windows[0].close
    else {
        unreachable!("a healed window");
    };
    let after = after.as_mut().expect("a closed first recovery window");
    after.entry((actor, key)).or_default().reads += 1;
    if !first {
        counts.entry((actor, key)).or_default().reads += 1;
    }
}

/// Removes the reads of incarnation `at`'s volume record and shard record from the incarnation, from its actor's
/// whole-run counts and from its actor's counts in the store window that faults the actor, from the snapshot that
/// closes the span of the incarnation's round on, so the incarnation's requests, the span's and the run's stay equal.
fn drop_reads(report: &mut Report, at: usize) {
    use super::faults::Close;
    let of = &mut report.degraded.restarts.incarnations[at];
    let (actor, round) = (of.actor, of.round);
    let records = (of.sent.iter_mut()).filter(|(key, _)| !matches!(key, Key::Page(..)));
    let mut dropped = Vec::new();
    for (key, sent) in records {
        dropped.push((*key, sent.reads, sent.stopped));
        (sent.reads, sent.stopped) = (0, 0);
    }
    of.sent.retain(|(_, sent)| *sent != Default::default());
    for (key, reads, stopped) in dropped {
        let cut = |sent: &mut crate::storage::store::sim::Sent| {
            (sent.reads, sent.stopped) = (sent.reads - reads, sent.stopped - stopped);
        };
        cut(total(report, actor, key));
        let windows = report.degraded.windows.iter_mut();
        for window in windows.filter(|window| window.reach.holds(actor)) {
            if let Close::Healed {
                round: healed,
                counts,
                after,
            } = &mut window.close
            {
                if round < *healed {
                    cut(counts.get_mut(&(actor, key)).expect("the span's count"));
                }
                if let Some(after) = after.as_mut() {
                    cut(after.get_mut(&(actor, key)).expect("the window's count"));
                }
            }
        }
    }
}

/// Moves incarnation `at`, the first of its kind after the heal, two rounds later, past the first recovery window
/// and with its requests out of that window's counts, and logs in its round an incarnation of the other kind, a
/// takeover for a restart and a restart for a takeover, that sent one read of the volume record and ended refused.
/// A returned takeover the hosts logged for a moved takeover moves with it.
fn delay(report: &mut Report, at: usize) {
    use super::faults::Close;
    let mut early = report.degraded.restarts.incarnations[at].clone();
    let (actor, volume) = (early.actor, Key::Volume(early.volume));
    early.takeover = !early.takeover;
    (early.to, early.returned, early.standby) = (early.from, None, None);
    early.commands.clear();
    early.ending = Ending::Refused {
        check: None,
        store: None,
        held: None,
    };
    let read = crate::storage::store::sim::Sent {
        reads: 1,
        ..Default::default()
    };
    let moved = std::mem::replace(&mut early.sent, vec![(volume, read)]);
    rerun_at(report, at, early.round + 2);
    report.degraded.restarts.incarnations.insert(at, early);
    total(report, actor, volume).reads += 1;
    let windows = report.degraded.windows.iter_mut();
    for window in windows.filter(|window| window.reach.holds(actor)) {
        let Close::Healed {
            after: Some(after), ..
        } = &mut window.close
        else {
            unreachable!("a closed first recovery window");
        };
        for (key, sent) in &moved {
            let count = after.get_mut(&(actor, *key)).expect("the window's count");
            (count.reads, count.writes) = (count.reads - sent.reads, count.writes - sent.writes);
        }
        after.entry((actor, volume)).or_default().reads += 1;
    }
}

/// Moves incarnation `at` to `round`, past its actor's store window and first recovery window, and takes its
/// requests out of the window's two snapshots; the whole-run counts keep them. A returned takeover the hosts logged
/// for a moved takeover moves with it.
fn move_past(report: &mut Report, at: usize, round: u64) {
    use super::faults::Close;
    rerun_at(report, at, round);
    let of = &report.degraded.restarts.incarnations[at];
    let (actor, sent) = (of.actor, of.sent.clone());
    let windows = report.degraded.windows.iter_mut();
    for window in windows.filter(|window| window.reach.holds(actor)) {
        let Close::Healed {
            counts,
            after: Some(after),
            ..
        } = &mut window.close
        else {
            unreachable!("a closed first recovery window");
        };
        for (key, sent) in &sent {
            for snapshot in [&mut *counts, &mut *after] {
                let count = snapshot.get_mut(&(actor, *key));
                let count = count.expect("the window's count");
                (count.reads, count.writes) =
                    (count.reads - sent.reads, count.writes - sent.writes);
            }
        }
    }
}

/// Removes every incarnation of `at` but the first from `report`, with its record reads out of its span's counts
/// and of the whole-run counts.
fn keep_first(report: &mut Report, at: &[usize]) {
    for &at in &at[1..] {
        drop_reads(report, at);
    }
    let mut index = 0;
    report.degraded.restarts.incarnations.retain(|_| {
        index += 1;
        !at[1..].contains(&(index - 1))
    });
}

/// Logs after incarnation `at`, eight rounds later and past the first recovery window, a standby wait of the same
/// process with nine reads of `record`, counted in its actor's whole-run counts.
fn wait_later(report: &mut Report, at: usize, record: Key) {
    let log = &mut report.degraded.restarts;
    let mut wait = log.incarnations[at].clone();
    let actor = wait.actor;
    wait.round += 8;
    wait.takeover = false;
    (wait.from, wait.returned, wait.standby) = (wait.to, None, None);
    wait.commands.clear();
    wait.ending = Ending::Waits;
    let reads = crate::storage::store::sim::Sent {
        reads: 9,
        ..Default::default()
    };
    wait.sent = vec![(record, reads)];
    log.incarnations.insert(at + 1, wait);
    total(report, actor, record).reads += 9;
}

#[test]
fn a_restart_under_a_store_outage_refuses_with_no_device_command_and_serves_at_the_first_restart_after_the_heal()
 {
    restart_outage_on(1);
}

pub(super) fn restart_outage_on(root: u64) {
    let report = window_cell(&Config::restart(root, Cell::Outage));
    let window = window(&report);
    let healed = window.healed().expect("a heal");
    // Each refused role read ends its incarnation `Rerun::Records`, and the fleet runs the next one a round later, as
    // the process's supervisor does, until the first after the heal restarts s3.
    let (restarted, refused) = incarnations(&report).split_last().expect("a restart");
    let refused = refused.first().expect("a refused restart");
    for of in &incarnations(&report)[..incarnations(&report).len() - 1] {
        assert!(window.fired <= of.round && of.round < healed, "{of:?}");
        assert_eq!(
            of.ending,
            Ending::Unread {
                store: StoreClass::Unavailable
            }
        );
        assert_eq!(of.commands, Vec::<&str>::new());
        let [(Key::Volume(_), sent)] = of.sent.as_slice() else {
            panic!("one volume-record read: {:?}", of.sent);
        };
        assert_eq!((sent.reads, sent.writes, sent.stopped), (1, 0, 1));
    }
    // No return of H3 after its first: the fleet's reruns run every incarnation after the first, the restart that
    // serves after the heal among them.
    assert_eq!(report.degraded.restarts.boots.len(), 1, "one return of H3");
    let reruns = incarnations(&report).len() - 1;
    assert!(reruns >= 1);
    assert_eq!(report.hosts.refused_reruns, reruns as u32);
    let shard = &report.shards[hosts::FAULTED];
    assert!(
        shard
            .blockers
            .iter()
            .any(|blocker| blocker == "Unavailable")
    );
    assert_eq!(restarted.from, refused.from);
    assert!(restarted.round >= healed);
    let (rounds, _) = window.first().expect("a closed first recovery window");
    assert!(rounds.contains(&restarted.round), "{rounds:?}");
    let witnesses = oracles::restart_witnesses(&report, Cell::Outage);
    assert!(witnesses.contains(&(true, hosts::RERUN_AFTER_REFUSED_READ)));
}

#[test]
fn a_restart_under_store_latency_waits_its_charged_rounds_and_serves_at_its_first_bump() {
    restart_latency_on(1);
}

pub(super) fn restart_latency_on(root: u64) {
    let report = window_cell(&Config::restart(root, Cell::Latency));
    let [restarted] = incarnations(&report) else {
        panic!("one restart: {:?}", incarnations(&report));
    };
    let Ending::Tenure {
        charged, deferred, ..
    } = restarted.ending
    else {
        unreachable!("the window cell's last restart serves");
    };
    let requests: u64 = (restarted.sent.iter())
        .map(|(_, sent)| sent.reads + sent.writes)
        .sum();
    assert_eq!((charged, deferred), (requests * LATENCY_ROUNDS, charged));
    let healed = window(&report).healed().expect("a heal");
    assert!(
        restarted.round + deferred < healed,
        "the restart completes inside the window"
    );
}

#[test]
fn a_restart_whose_bump_reply_is_unknown_commands_nothing_more_and_a_later_restart_bumps_again() {
    restart_unknown_on(1, true);
}

#[test]
fn a_restart_whose_unknown_bump_did_not_commit_holds_and_its_standby_takes_the_shard_over() {
    restart_unknown_on(1, false);
}

pub(super) fn restart_unknown_on(root: u64, commit: bool) {
    let config = Config::restart(root, Cell::Unknown { commit });
    let report = match commit {
        true => window_cell(&config),
        false => passing(&config),
    };
    let own = restarts(&report);
    let unknown = own[0];
    let boot = report
        .evidence
        .activations
        .iter()
        .find(|(shard, ..)| shard.get() == SHARD);
    let held = boot
        .map(|(_, tenure, _, _)| *tenure)
        .expect("the boot tenure");
    assert_eq!(held.a, 2 * u64::from(unknown.from));
    assert_eq!(
        unknown.ending,
        Ending::Refused {
            check: Some(RecoveryCheck::Bump),
            store: Some(StoreClass::Unknown),
            held: Some(held),
        }
    );
    assert_eq!(unknown.commands, ["report"]);
    let shard = Key::Shard(crate::net::ownership::Shard::new(SHARD).expect("a shard"));
    let writes = |of: &Incarnation| {
        (of.sent.iter())
            .find(|(key, _)| *key == shard)
            .map(|(_, sent)| sent.writes)
    };
    assert_eq!(writes(unknown), Some(1));
    if commit {
        // The record names H3 one attempt above, so its standby's nominated takeovers take nothing over, and H3's
        // return after the heal bumps the record the unknown bump left.
        let [_, restarted] = own[..] else {
            panic!("two restarts: {own:?}");
        };
        assert_eq!(restarted.from, unknown.from + 1);
        assert_eq!(writes(restarted), Some(1));
        assert_eq!(superseding_at(&report), None);
        return;
    }
    // The bump did not commit and the restart holds: the record still names the attempt count the restart read, and
    // the shard's standby takes it over there on its agent's nomination, one attempt above, and serves. H3 runs no
    // further restart of the shard, and no tenure comes from the unknown bump's write.
    assert_eq!(own.len(), 1, "{own:?}");
    let at = superseding_at(&report).expect("the standby's takeover");
    let taken = &incarnations(&report)[at];
    let tenure = served(taken).expect("the standby's takeover serves");
    assert_eq!(
        (taken.from, taken.to),
        (unknown.from, unknown.from + 1),
        "{taken:?}"
    );
    assert_eq!(tenure.a, 2 * (u64::from(unknown.from) + 1));
    assert!(taken.round > unknown.round && taken.commands.contains(&"lineage"));
    assert_eq!(activated(&report), [tenure]);
    let lost = Cell::Unknown { commit: false };
    let superseded = |report: &Report| {
        let witnesses = oracles::restart_witnesses(report, lost);
        witnesses.contains(&(true, hosts::RESTART_SUPERSEDED))
    };
    assert!(superseded(&report));
    // The standby's tenure counts as returned while its takeover holds the swap rule and ran on the standby's host.
    let alter = |alter: &dyn Fn(&mut Incarnation)| {
        let mut altered = report.clone();
        alter(&mut altered.degraded.restarts.incarnations[at]);
        altered
    };
    // The standby's tenure counts as returned while its takeover is the one the hold caused: it holds the swap rule,
    // ran on the standby's host, and ran inside the cell's store window.
    for uncaused in [
        alter(&|of| of.to += 1),
        alter(&|of| of.returned = None),
        alter(&|of| of.host += 1),
        alter(&|of| of.round += FAULT_ROUNDS),
    ] {
        assert_eq!(judged(&uncaused), Some(oracles::RESTART_MINTED));
        assert!(!superseded(&uncaused));
    }
    // A takeover that read another attempt count than the held restart is no takeover of the held shard. The held
    // restart stands as logged and the standby's takeover moves one attempt up as a whole swap: the record it read,
    // the record it left, the tenure it returned and served, and the shard's activation of that tenure.
    let mut shifted = report.clone();
    let above = &mut shifted.degraded.restarts.incarnations[at];
    (above.from, above.to) = (taken.from + 1, taken.to + 1);
    let returned = above.returned.as_mut();
    returned.expect("the returned tenure's target").attempts += 1;
    if let Ending::Tenure { tenure, .. } = &mut above.ending {
        tenure.a += 2;
    }
    let moved = served(above).expect("the shifted takeover's tenure");
    let activations = shifted.evidence.activations.iter_mut();
    let taken_over = activations.filter(|(shard, of, _, _)| (shard.get(), *of) == (SHARD, tenure));
    taken_over.for_each(|(_, activated, _, _)| *activated = moved);
    assert_eq!(activated(&shifted), [moved]);
    assert_eq!(judged(&shifted), Some(oracles::RESTART_MINTED));
    assert!(!superseded(&shifted));
    // A takeover that ran before the held restart is not one the hold caused: the standby's takeover logged one
    // round ahead of the restart, a round the cell's store window still covers.
    let mut ahead = report.clone();
    rerun_at(&mut ahead, at, unknown.round - 1);
    let during = window(&report).during().map(|(rounds, _)| rounds);
    assert!(during.is_some_and(|rounds| rounds.contains(&(unknown.round - 1))));
    assert_eq!(judged(&ahead), Some(oracles::RESTART_MINTED));
    assert!(!superseded(&ahead));
    // The hold is under a record that names the restart's host owner: with the standby named owner in each version
    // of the record at the attempt count the held restart read, the restart holds nothing and caused no takeover.
    let standby = report.shards[hosts::FAULTED].standby;
    let mut unowned = report.clone();
    let histories = unowned.evidence.histories.iter_mut();
    let versions = histories.filter(|(shard, _)| shard.get() == SHARD);
    let versions = versions.flat_map(|(_, records)| records.iter_mut());
    let mut renamed = 0;
    for record in versions.filter(|record| record.attempts == unknown.from) {
        assert_eq!(record.owner.get(), unknown.host);
        record.owner = standby;
        renamed += 1;
    }
    assert!(renamed > 0, "the record the held restart read");
    assert!(!superseded(&unowned));
    // The hold that caused the takeover is at the tenure of the record the held restart read, whose bump ended it: a
    // restart logged as held one attempt above caused no takeover, and the standby's tenure is then one no
    // incarnation returned.
    let mut unheld = report.clone();
    let own = own_at(&report)[0];
    if let Ending::Refused {
        held: Some(held), ..
    } = &mut unheld.degraded.restarts.incarnations[own].ending
    {
        held.a += 2;
    }
    assert_eq!(judged(&unheld), Some(oracles::RESTART_MINTED));
    assert!(!superseded(&unheld));
    // The shard moves once: a second takeover by the standby, one attempt above the first, mints its tenure.
    let mut twice = report.clone();
    let mut second = taken.clone();
    (second.round, second.from, second.to) = (taken.round + 1, taken.from + 1, taken.to + 1);
    let returned = second
        .returned
        .as_mut()
        .expect("the returned tenure's target");
    returned.attempts += 1;
    if let Ending::Tenure { tenure, .. } = &mut second.ending {
        tenure.a += 2;
    }
    let again = served(&second).expect("the second takeover's tenure");
    twice.degraded.restarts.incarnations.insert(at + 1, second);
    let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
    twice
        .evidence
        .activations
        .push((s3, again, standby, BringUp::Served));
    assert_eq!(judged(&twice), Some(oracles::RESTART_MINTED));
    assert!(superseded(&twice));
}

pub(super) fn kill_cells_on(root: u64) {
    for cell in [Cell::StaleCurrentRead, Cell::LostWrite] {
        let config = Config::restart(root, cell);
        let report = run_shared(&config).expect("a run inside the limits");
        assert_eq!(
            hosts::expected(&report),
            Verdict::Pass,
            "{}",
            report.lines().join("\n")
        );
        assert_eq!(report.credit(), Verdict::Unrun(super::HOSTILE));
        let own = restarts(&report);
        match cell {
            Cell::StaleCurrentRead => {
                // The stale read regresses once with no command; the supervisor's rerun reads the current record,
                // and every tenure s3 activates after its boot tenure is one such a rerun returned.
                let regression = Ending::Unread {
                    store: StoreClass::Regression,
                };
                let at = own.iter().position(|of| of.ending == regression);
                let at = at.expect("the regressed read");
                assert!(own[at].commands.is_empty());
                assert!(own[..=at].iter().all(|of| served(of).is_none()));
                let rerun: Vec<Tenure> = own[at + 1..].iter().filter_map(|of| served(of)).collect();
                assert_eq!(activated(&report), rerun);
                // The cell has no store window. With the rerun after the regressed read gone, its tenure unactivated
                // and the request totals summed again, the incarnation the read ended has no next one.
                let mut dropped = report.clone();
                for gone in own_at(&report)[at + 1..].iter().rev() {
                    dropped.degraded.restarts.incarnations.remove(*gone);
                }
                let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
                let mut seen = false;
                (dropped.evidence.activations)
                    .retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
                dropped.hosts.refused_reruns = 0;
                retotal(&mut dropped);
                assert!(rerun_place(&dropped).ends_with("no next incarnation"));
            }
            _ => {
                let [held, reruns @ ..] = &own[..] else {
                    panic!("a held restart: {own:?}");
                };
                let Ending::Refused {
                    check: Some(RecoveryCheck::Coverage),
                    held: Some(target),
                    ..
                } = held.ending
                else {
                    panic!("a restart held at its coverage fencing: {held:?}");
                };
                assert_eq!(target.a, 2 * (u64::from(held.from) + 1));
                assert_eq!((held.to, served(held)), (held.from, None));
                assert_eq!(
                    records_sent(&report, held)[1].1,
                    1,
                    "the held restart's one write of its shard record: {held:?}"
                );
                assert_eq!(superseding_at(&report), None);
                assert_eq!(activated(&report), []);
                let regression = Ending::Unread {
                    store: StoreClass::Regression,
                };
                let again = report.degraded.restarts.boots[1];
                assert!(!reruns.is_empty(), "{own:?}");
                for (behind, rerun) in reruns.iter().enumerate() {
                    assert_eq!(rerun.ending, regression, "{rerun:?}");
                    assert_eq!(rerun.round, again + behind as u64, "{rerun:?}");
                    assert!(rerun.commands.is_empty(), "{rerun:?}");
                }
                assert_eq!(report.hosts.refused_reruns as usize, reruns.len() - 1);
                let last = reruns.last().map(|of| of.round);
                assert_eq!(
                    last,
                    Some(report.degraded.restarts.last_dispatch),
                    "the last regressed read runs in the round of the host loop's last check for a due rerun"
                );
                assert!(report.degraded.restarts.last_dispatch > again, "{own:?}");
                let mut stopped = report.clone();
                for gone in own_at(&report)[2..].iter().rev() {
                    stopped.degraded.restarts.incarnations.remove(*gone);
                }
                stopped.hosts.refused_reruns = 0;
                retotal(&mut stopped);
                assert_eq!(
                    restarts(&stopped)[..],
                    own[..2],
                    "the held restart and one regressed read"
                );
                assert_eq!(stopped.degraded.end, report.degraded.end);
                assert_eq!(
                    rerun_place(&stopped),
                    format!("round {again}: no next incarnation"),
                    "a loop that stops at its first regressed read, with the host loop's later rounds as logged"
                );
                let witness = (true, hosts::RESTART_REGRESSED);
                assert!(oracles::restart_witnesses(&report, Cell::LostWrite).contains(&witness));
                let mut unlooped = report.clone();
                let first = own_at(&report)[1];
                unlooped.degraded.restarts.incarnations.truncate(first);
                unlooped.hosts.refused_reruns = 0;
                retotal(&mut unlooped);
                let witnesses = oracles::restart_witnesses(&unlooped, Cell::LostWrite);
                assert!(witnesses.contains(&(false, hosts::RESTART_REGRESSED)));
                let mut unwritten = report.clone();
                let key = Key::Shard(crate::net::ownership::Shard::new(SHARD).expect("s3"));
                count_more(&mut unwritten, own_at(&report)[0], key, &|sent| {
                    sent.writes -= 1
                });
                let kept = restarts(&unwritten);
                assert_eq!(records_sent(&unwritten, kept[0])[1].1, 0);
                assert_eq!(
                    kept[0].ending, held.ending,
                    "the coverage hold and its target"
                );
                assert_eq!(kept[1..], own[1..], "every regressed read");
                assert_eq!(
                    (judged(&unwritten), unrun(&unwritten)),
                    (None, Some(hosts::RESTART_REGRESSED)),
                    "a held restart that sent no write of its shard record passes every rule and leaves the \
                     witness missing"
                );
            }
        }
        let refused = run(&config.arm_legal()).expect_err("a legal run holds no kill arm");
        let kill = faults::Kind::Hostile(faults::Hostile::StoreKill);
        assert!(
            matches!(refused, Stopped::Inadmissible(faults::Inadmissible { kind, .. }) if kind == kill),
            "{refused:?}"
        );
    }
}

/// The restart cell whose step-1 record read fails after the role read passed, run by the scheduled aggregate on roots
/// 1 and 2: H3's first restart after its return reads its role, then `host::recover` refuses at step 1's shard-record
/// read (`Check::Records`), which `host::recover::restart_exit` ends `Exit::Rerun(Rerun::Records)`; the fleet's rerun
/// one round later restarts s3 and serves. The altered reports fail the rerun rule's clauses and the cell's witness.
pub(super) fn restart_record_read_fails_on(root: u64) {
    let report = passing(&Config::restart(root, Cell::RecordReadFails));
    let [refused, restarted] = incarnations(&report) else {
        panic!(
            "a refused restart and its rerun: {:?}",
            incarnations(&report)
        );
    };
    assert_eq!(
        refused.ending,
        Ending::Refused {
            check: Some(RecoveryCheck::Records),
            store: Some(StoreClass::Unavailable),
            held: None,
        }
    );
    assert_eq!(refused.commands, Vec::<&str>::new());
    // The role read and step 1 each read the volume record and then the shard record; step 1's shard-record read took
    // the arm.
    assert_eq!(
        records_sent(&report, refused),
        [(2, 0), (2, 0)],
        "{refused:?}"
    );
    assert_eq!(report.degraded.restarts.boots.len(), 1, "one return of H3");
    assert_eq!(report.hosts.refused_reruns, 1);
    assert_eq!(report.hosts.rerun_dropped, 0);
    assert_eq!(restarted.round, refused.round + 1);
    assert_eq!(restarted.from, refused.from);
    let tenure = served(restarted).expect("the rerun serves");
    assert_eq!(tenure.a, 2 * (u64::from(restarted.from) + 1));
    assert_eq!(activated(&report), [tenure]);
    assert_eq!(restarted.commands, ["report", "preempt", "report"]);
    assert_eq!(
        records_sent(&report, restarted),
        [(4, 0), (2, 1)],
        "{restarted:?}"
    );
    let shard = &report.shards[hosts::FAULTED];
    assert!(shard.blockers.iter().any(|blocker| blocker == "Records"));
    let witnesses = oracles::restart_witnesses(&report, Cell::RecordReadFails);
    assert_eq!(witnesses, [(true, hosts::RERUN_AFTER_REFUSED_RECORDS)]);
    assert_eq!(judged(&report), None);
    let rule = |alter: fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        judged(&altered)
    };
    // Each alteration of the rerun fails the rerun rule at its own clause, which the failure's place names.
    let place = |alter: fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        rerun_place(&altered)
    };
    // The rerun dropped from the log, with the tenure it activated and the fleet's count of it: the cell has no
    // store window, and the refused incarnation has no next one.
    let dropped = place(|r| {
        r.degraded.restarts.incarnations.truncate(1);
        r.hosts.refused_reruns = 0;
        retotal(r);
        let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
        let mut seen = false;
        (r.evidence.activations)
            .retain(|(of, ..)| *of != s3 || !std::mem::replace(&mut seen, true));
    });
    assert!(dropped.ends_with("no next incarnation"), "{dropped}");
    let returned = place(|r| {
        let round = r.degraded.restarts.incarnations[1].round;
        r.degraded.restarts.boots.push(round);
    });
    assert!(returned.starts_with("returns at rounds"), "{returned}");
    assert_eq!(place(|r| r.hosts.refused_reruns = 0), "0 reruns of 1");
    assert_eq!(
        rule(|r| r.degraded.restarts.incarnations[0].commands.push("report")),
        Some(oracles::RESTART_DEVICE)
    );
    let witness = |alter: fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        oracles::restart_witnesses(&altered, Cell::RecordReadFails)
    };
    let unreached = [(false, hosts::RERUN_AFTER_REFUSED_RECORDS)];
    assert_eq!(
        witness(|r| r.degraded.restarts.incarnations[1].ending = Ending::Waits),
        unreached
    );
    assert_eq!(witness(|r| r.hosts.refused_reruns = 0), unreached);
    assert_eq!(
        witness(|r| {
            let round = r.degraded.restarts.incarnations[1].round;
            r.degraded.restarts.boots.push(round);
        }),
        unreached
    );
    assert_eq!(
        witness(|r| {
            r.degraded.restarts.incarnations[0].ending = Ending::Unread {
                store: StoreClass::Unavailable,
            }
        }),
        unreached
    );
    // Both incarnations belong to another shard, so the faulted shard has no refused restart and no rerun.
    assert_eq!(
        witness(|r| {
            for of in &mut r.degraded.restarts.incarnations {
                of.shard += 1;
            }
        }),
        unreached
    );
    // The witness the host rules read (`hosts::expected`) is missing from an altered report that every rule of the
    // cell passes.
    let missing = |alter: fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        (judged(&altered), unrun(&altered))
    };
    let unwitnessed = (None, Some(hosts::RERUN_AFTER_REFUSED_RECORDS));
    // The rerun served a tenure the shard activated by its arm run whole: no rule of this cell reads a served
    // tenure against the activations, so with the rerun's activation removed the report passes every rule and lacks
    // the witness. The rerun logged with no reservation command fails the minted rule first, and the witness read
    // from the list is unreached. The rerun's tenure publishes at its open, so its Publish goes with the activation.
    let unactivated: fn(&mut Report) = |r| {
        let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
        let mut seen = false;
        (r.evidence.activations)
            .retain(|(of, ..)| *of != s3 || !std::mem::replace(&mut seen, true));
        for tenure in hosts::publishers(r, SHARD) {
            hosts::carried(r, SHARD, tenure, None);
        }
    };
    assert_eq!(missing(unactivated), unwitnessed);
    assert_eq!(
        witness(|r| r.degraded.restarts.incarnations[1].commands.clear()),
        unreached
    );
    // The refusal is the failed step-1 read's: of the unavailable class and holding nothing, after the two reads of
    // the volume record and the two of the shard record that the role read and step 1 send, with no write and no
    // request of another key. Each alteration breaks one of these and no rule of the cell: a refusal with no store
    // class, one that holds the boot tenure, and one read of either record fewer.
    let refusal: [fn(&mut Report); 4] = [
        |r| {
            let Ending::Refused { store, .. } = &mut r.degraded.restarts.incarnations[0].ending
            else {
                panic!("a refused restart");
            };
            *store = None;
        },
        |r| {
            let mut activations = r.evidence.activations.iter();
            let boot = activations.find(|(shard, ..)| shard.get() == SHARD);
            let boot = boot
                .map(|(_, tenure, _, _)| *tenure)
                .expect("the boot tenure");
            let Ending::Refused { held, .. } = &mut r.degraded.restarts.incarnations[0].ending
            else {
                panic!("a refused restart");
            };
            *held = Some(boot);
        },
        |r| {
            let volume = Key::Volume(r.degraded.restarts.incarnations[0].volume);
            send_fewer(r, 0, volume);
        },
        |r| {
            let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
            send_fewer(r, 0, Key::Shard(s3));
        },
    ];
    assert_eq!(refusal.map(missing), [unwitnessed; 4]);
    // A restart refused at its step-1 record read sent its role read and step 1's reads: at most two reads of the
    // volume record and two of the shard record, on those keys and with no write. A third read of the volume
    // record, a write of the shard record and a read of a coverage page, each within a whole restart's intended
    // operations and counted in the whole-run counts, fail the request bound, and the witness read from the list
    // is unreached by the write and by the page read.
    let beyond: [fn(&mut Report); 3] = [
        |r| {
            let volume = Key::Volume(r.degraded.restarts.incarnations[0].volume);
            send_more(r, 0, volume, (1, 0));
        },
        |r| {
            let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
            send_more(r, 0, Key::Shard(s3), (0, 1));
        },
        |r| {
            let s3 = crate::net::ownership::Shard::new(SHARD).expect("s3");
            send_more(r, 0, Key::Page(s3, 0), (1, 0));
        },
    ];
    assert_eq!(beyond.map(rule), [Some(oracles::RESTART_BOUND); 3]);
    assert_eq!([beyond[1], beyond[2]].map(witness), [unreached; 2]);
}

/// The live control of the record-read cell, run by the scheduled aggregate on root 1: with each rerun of a refused
/// restart dropped (plant `DroppedRerun`), the restart that step 1's failed record read refused has no next
/// incarnation, s3 is never restarted, and the run fails [`oracles::RESTART_RERUN`] by its clause for a cell with no
/// store window.
pub(super) fn record_read_control_on(root: u64) {
    let report = planted(
        Config::restart(root, Cell::RecordReadFails),
        Plant::DroppedRerun,
        0,
    );
    assert_eq!(judged(&report), Some(oracles::RESTART_RERUN));
    assert!(rerun_place(&report).ends_with("no next incarnation"));
    let [refused] = incarnations(&report) else {
        panic!("one refused restart: {:?}", incarnations(&report));
    };
    assert_eq!(
        refused.ending.clone(),
        Ending::Refused {
            check: Some(RecoveryCheck::Records),
            store: Some(StoreClass::Unavailable),
            held: None,
        }
    );
    assert!(report.hosts.rerun_dropped >= 1);
    assert_eq!(report.hosts.refused_reruns, 0);
    assert_eq!(activated(&report), Vec::<Tenure>::new());
}

#[test]
fn a_dropped_bump_and_a_stale_current_read_end_the_restart_in_a_regression_that_mints_nothing() {
    kill_cells_on(1);
}

/// The restart cells' live planted controls on the outage cell, run by the scheduled aggregate: a Report after each
/// refused restart, a request storm inside the window and a heal the run drops each fail their rule.
pub(super) fn restart_planted_controls_on(root: u64) {
    let texts = [
        (
            oracles::RESTART_DEVICE,
            "a restart that a store fault or a regressed read ended at its bump or before it logged a reservation command after its Report #1",
        ),
        (
            oracles::RESTART_BOUND,
            "a restart sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run",
        ),
        (
            oracles::RESTART_UNRECOVERED,
            "the first restart after a restart cell's store window healed did not return a tenure",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    let outage = Config::restart(root, Cell::Outage);
    let controls = [
        (outage, Plant::DeviceAhead, oracles::RESTART_DEVICE),
        (outage, Plant::RequestStorm, oracles::RESTART_BOUND),
        (outage, Plant::Unhealed, oracles::RESTART_UNRECOVERED),
    ];
    for (config, plant, rule) in controls {
        let report = planted(config, plant, 0);
        assert_eq!(judged(&report), Some(rule), "{plant:?}");
    }
}

pub(super) fn scheduled_controls_on(root: u64) {
    let texts = [
        (
            oracles::RESTART_HEAL_BOUND,
            "a restart sent more requests of a record in one incarnation than its intended operations, or its store actor sent a request outside an incarnation, in the first recovery window",
        ),
        (
            oracles::RESTART_DEVICE,
            "a restart that a store fault or a regressed read ended at its bump or before it logged a reservation command after its Report #1",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    let controls = [
        (Cell::Outage, Plant::HealBurst, oracles::RESTART_HEAL_BOUND),
        (
            Cell::Unknown { commit: true },
            Plant::DeviceAhead,
            oracles::RESTART_DEVICE,
        ),
        (Cell::Latency, Plant::DeviceAhead, oracles::RESTART_LATENCY),
    ];
    for (cell, plant, rule) in controls {
        let report = planted(Config::restart(root, cell), plant, 0);
        assert_eq!(judged(&report), Some(rule), "{} {plant:?}", cell.name());
    }
    let latency = Config::takeover(root, super::restarting::Takeover::Latency);
    let report = planted(latency, Plant::DeviceAhead, 0);
    assert_eq!(judged(&report), Some(oracles::TAKEOVER_LATENCY));
    let outage = Config::takeover(root, super::restarting::Takeover::Outage);
    let report = planted(outage, Plant::Unhealed, 0);
    assert_eq!(judged(&report), Some(oracles::TAKEOVER_UNRECOVERED));
}

/// The Report the `DeviceAhead` plant logs after a refused incarnation carries that incarnation's pair, as each
/// command its own device double logged does. s3's reservation table shows a foreign pair holding, so H3's restart
/// issues its Report #1 and refuses; the plant then logs one more Report, and the tally by issuing pair counts both
/// for H3's pair. An incarnation of s3's named standby that ends unread logs the plant's Report under the standby's
/// pair, and the table holds an issuer for each logged command.
#[test]
fn the_report_logged_after_a_refused_incarnation_carries_the_incarnations_pair() {
    use crate::failover::fresh::tests::registrant;
    const AT: usize = hosts::FAULTED;
    let config = Config::restart(1, Cell::Outage).hostile(Plant::DeviceAhead, 0);
    let mut draws = Draws::record(config.root);
    let mut fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    fleet.start_hosts();
    let _inline = Inline::set();
    let (member, pair) = (fleet.cells[AT].placement.owner, fleet.cells[AT].pair);
    let foreign = fleet.cells[(AT + 1) % fleet.cells.len()].pair;
    fleet.cells[AT].world.reservation.borrow_mut().entries =
        vec![registrant(foreign, 1, true), registrant(pair, 2, false)];

    let grounds = [Grounds::shared(fleet.share_on(member))];
    let pools = [Pools::new(&grounds[0])];
    let mut slots = Slots {
        grounds: &grounds,
        pools: &pools,
        members: vec![member],
        used: vec![false],
    };
    let mut live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let restarted = fleet.restart_by(&mut live, &mut slots, (AT, false, false), member);
    assert!(matches!(restarted, Ok(super::volumes::Restarted::Held)));
    assert_eq!(fleet.cells[AT].blockers, ["NotHolding"]);
    assert!(fleet.planted, "the plant logged its Report");

    let table = std::rc::Rc::clone(&fleet.cells[AT].world.reservation);
    let logged = super::owners::commands_since(&table, 0);
    assert_eq!(logged, ["report", "report"], "Report #1, then the plant's");
    assert_eq!(table.borrow().reports_by(pair), 2);

    let (standby, standby_pair) = (
        fleet.cells[AT].placement.standby,
        fleet.cells[AT].standby_pair,
    );
    assert_ne!(standby_pair, pair);
    let start = fleet.restart_start((AT, standby), false);
    let closed = fleet.restart_close(AT, start);
    let unread = Ending::Unread {
        store: StoreClass::Unavailable,
    };
    fleet.restart_end(AT, closed, unread);
    assert_eq!(table.borrow().reports_by(standby_pair), 1);
    assert_eq!(table.borrow().issuers, [pair, pair, standby_pair]);
}

#[test]
fn each_restart_rule_fails_an_altered_report_and_each_witness_needs_its_event() {
    let texts = [
        (
            oracles::RESTART_DEVICE,
            "a restart that a store fault or a regressed read ended at its bump or before it logged a reservation command after its Report #1",
        ),
        (
            oracles::RESTART_MINTED,
            "a restart cell's shard activated a tenure that no incarnation of its restart returned",
        ),
        (
            oracles::RESTART_BUMP,
            "a restart returned a tenure other than one attempt above the record it read, or sent other than one write of the shard record",
        ),
        (
            oracles::RESTART_LATENCY,
            "a restart inside a store latency window started its bring-up before the rounds its requests were charged passed, or was charged other than the latency of each request it sent, or its process ran another incarnation in the latency cell",
        ),
        (
            oracles::RESTART_BOUND,
            "a restart sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run",
        ),
        (
            oracles::RESTART_HEAL_BOUND,
            "a restart sent more requests of a record in one incarnation than its intended operations, or its store actor sent a request outside an incarnation, in the first recovery window",
        ),
        (
            oracles::RESTART_UNRECOVERED,
            "the first restart after a restart cell's store window healed did not return a tenure",
        ),
        (
            oracles::RESTART_KILLED,
            "a restart under a store-kill arm returned a tenure before a regressed read ended an incarnation",
        ),
        (
            oracles::RESTART_OTHERS,
            "a shard other than a restart cell's restarting shard changed its tenure or missed a GET",
        ),
        (
            oracles::RESTART_UNJUDGED,
            "a restart cell lacks the incarnations or the closed store window its judgment reads, or holds a store window over its owner that its script does not name",
        ),
        (
            oracles::UNCOUNTED,
            "a dependency-fault window lacks the counts its judgment reads",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    let outage = passing(&Config::restart(1, Cell::Outage));
    let rule = |alter: fn(&mut Report)| {
        let mut report = outage.clone();
        alter(&mut report);
        judged(&report)
    };
    fn restarts(report: &mut Report) -> &mut Vec<Incarnation> {
        &mut report.degraded.restarts.incarnations
    }
    assert_eq!(
        rule(|r| restarts(r).clear()),
        Some(oracles::RESTART_UNJUDGED)
    );
    assert_eq!(
        rule(|r| r.degraded.windows.clear()),
        Some(oracles::RESTART_UNJUDGED)
    );
    assert_eq!(
        rule(|r| restarts(r)[0].commands.push("preempt")),
        Some(oracles::RESTART_DEVICE)
    );
    assert_eq!(
        rule(|r| {
            let at = r.evidence.activations.len() - 1;
            r.evidence.activations[at].1.a += 2;
        }),
        Some(oracles::RESTART_MINTED)
    );
    assert_eq!(
        rule(|r| {
            let last = restarts(r).last_mut().expect("a restart");
            if let Ending::Tenure { tenure, .. } = &mut last.ending {
                tenure.a += 2;
            }
        }),
        Some(oracles::RESTART_BUMP)
    );
    assert_eq!(
        rule(|r| {
            let other = r.evidence.activations[0];
            r.evidence.activations.push(other);
        }),
        Some(oracles::RESTART_OTHERS)
    );
    assert_eq!(
        rule(|r| r.shards[0].neighbour.offered += 1),
        Some(oracles::RESTART_OTHERS)
    );
    assert_eq!(
        rule(|r| restarts(r)[0].sent[0].1.reads += 1),
        Some(oracles::RESTART_BOUND)
    );
    // A stopped request is one of the incarnation's requests: two stopped of one sent, counted on both sides of
    // each sum, is no history of the store double.
    assert_eq!(
        rule(|r| {
            let (at, key) = stopped_at(r);
            stop_more(r, at, key);
        }),
        Some(oracles::RESTART_BOUND)
    );
    // A read of another shard's volume, counted on both sides of the window's sum, is past every intended operation.
    assert_eq!(
        rule(|r| {
            let other = Key::Volume(r.shards[0].placement.volume);
            let read = crate::storage::store::sim::Sent {
                reads: 1,
                ..Default::default()
            };
            restarts(r)[0].sent.push((other, read));
            let actor = restarts(r)[0].actor;
            let super::faults::Close::Healed { counts, after, .. } =
                &mut r.degraded.windows[0].close
            else {
                unreachable!("a healed window");
            };
            // The snapshots are cumulative, so the later one counts the read too.
            for snapshot in [Some(counts), after.as_mut()].into_iter().flatten() {
                snapshot.entry((actor, other)).or_default().reads += 1;
            }
        }),
        Some(oracles::RESTART_BOUND)
    );
    assert_eq!(
        rule(|r| {
            let last = restarts(r).last_mut().expect("a restart");
            last.sent[0].1.reads += 9;
        }),
        Some(oracles::RESTART_HEAL_BOUND)
    );
    // The fleet's rerun after the heal serves in the window's last round, so a window the run ended in would count
    // that rerun inside the fault; a rerun after the heal that returns nothing fails the recovery rule instead.
    assert_eq!(
        rule(|r| {
            restarts(r).last_mut().expect("a restart").ending = Ending::Refused {
                check: None,
                store: None,
                held: None,
            };
            // The run so logged ended ahead of its fence, so its page rows go with its ending.
            let last = restarts(r).len() - 1;
            drop_pages(r, last);
            let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
            let activations = &mut r.evidence.activations;
            let mut seen = false;
            activations.retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
        }),
        Some(oracles::RESTART_UNRECOVERED)
    );
    let rerun = "an incarnation of a restart cell's restarting process for its shard ran as a takeover; or the cell's host returned other than once, at or before its first incarnation, and once more after it where the cell's script returns the host twice; or an incarnation after the first ran other than one round after one a failed record read ended, and other than on that second return; or the host returned after an incarnation a failed record read ended and at or before the next one; or the fleet counted other than one rerun for each incarnation that followed a failed record read; or the last incarnation was one such a read ended in a cell whose store window healed, or in a cell with no store window, other than one of the lost-write cell that ran in the round of the host loop's last check for a due rerun";
    assert_eq!(oracles::RESTART_RERUN, rerun);
    let place = |alter: fn(&mut Report)| {
        let mut report = outage.clone();
        alter(&mut report);
        rerun_place(&report)
    };
    // The outage cell's script returns H3 once, at or before its first restart: a second return at the round of the
    // restart that serves, and the one return moved to that round.
    let returns = place(|r| {
        let round = restarts(r).last().expect("a restart").round;
        r.degraded.restarts.boots.push(round);
    });
    assert!(returns.starts_with("returns at rounds"), "{returns}");
    let moved = place(|r| {
        let round = restarts(r).last().expect("a restart").round;
        r.degraded.restarts.boots[0] = round;
    });
    assert!(moved.starts_with("returns at rounds"), "{moved}");
    // The fleet's count one below and one above the incarnations that follow a refused one.
    for counted in [
        place(|r| r.hosts.refused_reruns -= 1),
        place(|r| r.hosts.refused_reruns += 1),
    ] {
        assert!(counted.contains("reruns of"), "{counted}");
    }
    // A rerun two rounds after the incarnation the failed read ended, with the returns and the fleet's count
    // unchanged: in the fault span, and for the restart that serves after the heal.
    for late in [
        place(|r| restarts(r)[1].round += 1),
        place(|r| restarts(r).last_mut().expect("a restart").round += 1),
    ] {
        assert!(late.contains("the next ran at round"), "{late}");
    }
    // One more incarnation of H3's process after the restart that serves: it follows neither a failed record read nor
    // a return of H3. It logs no request, so the request sums hold.
    let uncaused = place(|r| {
        let mut after = restarts(r).last().expect("a restart").clone();
        after.round += 1;
        after.ending = Ending::Waits;
        after.sent.clear();
        after.commands.clear();
        restarts(r).push(after);
    });
    assert!(
        uncaused.ends_with("no failed record read or return"),
        "{uncaused}"
    );
    // The same incarnation logged as a takeover: every incarnation of H3's process for s3 is a restart.
    let taking = place(|r| {
        let mut after = restarts(r).last().expect("a restart").clone();
        after.round += 1;
        after.takeover = true;
        after.ending = Ending::Waits;
        after.sent.clear();
        after.commands.clear();
        restarts(r).push(after);
    });
    assert!(taking.ends_with("ran as a takeover"), "{taking}");
    // The same incarnation with a return of H3 logged at its round fails by the returns: the outage cell's script
    // makes one.
    let returned = place(|r| {
        let mut after = restarts(r).last().expect("a restart").clone();
        after.round += 1;
        after.ending = Ending::Waits;
        after.sent.clear();
        after.commands.clear();
        r.degraded.restarts.boots.push(after.round);
        restarts(r).push(after);
    });
    assert!(returned.starts_with("returns at rounds"), "{returned}");
    // The clause on a refused incarnation with no next one is reached by the live `DroppedRerun` control on the
    // scheduled row (`rerun_and_retake_controls_on`): an altered report that drops incarnations unbalances the window's
    // request sums first.
    assert_eq!(judged(&outage), None);
    let mut returned = outage.clone();
    let round = restarts(&mut returned).last().expect("a restart").round;
    returned.degraded.restarts.boots.push(round);
    let witnesses = oracles::restart_witnesses(&returned, Cell::Outage);
    assert!(witnesses.contains(&(false, hosts::RERUN_AFTER_REFUSED_READ)));
    let mut late = outage.clone();
    restarts(&mut late).last_mut().expect("a restart").round += 1;
    let witnesses = oracles::restart_witnesses(&late, Cell::Outage);
    assert!(witnesses.contains(&(false, hosts::RERUN_AFTER_REFUSED_READ)));
    // The same with the refused incarnation before it and the one that serves both logged at the last round a report
    // can hold: a rerun one round after the refused one lies past that range, so the serving one is no such rerun.
    let mut last = outage.clone();
    let before = restarts(&mut last).len() - 2;
    for at in [before, before + 1] {
        restarts(&mut last)[at].round = u64::MAX;
    }
    let witnesses = oracles::restart_witnesses(&last, Cell::Outage);
    assert!(witnesses.contains(&(false, hosts::RERUN_AFTER_REFUSED_READ)));
    // With every refused incarnation logged as refused with no check, and its stopped read kept, the rerun rule
    // fails first, so the witness is read from the list. Logged as a wait, each would fail the request bound ahead
    // of it: an incarnation that waited holds no stopped read.
    let unchecked = Ending::Refused {
        check: None,
        store: None,
        held: None,
    };
    let mut unrefused = outage.clone();
    let last = restarts(&mut unrefused).len() - 1;
    restarts(&mut unrefused)[..last]
        .iter_mut()
        .for_each(|of| of.ending = unchecked.clone());
    assert_eq!(judged(&unrefused), Some(oracles::RESTART_RERUN));
    let witnesses = oracles::restart_witnesses(&unrefused, Cell::Outage);
    assert!(witnesses.contains(&(false, hosts::RESTART_REFUSED)));
    let mut waiting = outage.clone();
    restarts(&mut waiting).last_mut().expect("a restart").ending = Ending::Waits;
    let witnesses = oracles::restart_witnesses(&waiting, Cell::Outage);
    assert!(witnesses.contains(&(false, hosts::RESTART_AFTER_HEAL)));
    let witnesses = oracles::restart_witnesses(&outage, Cell::Outage);
    assert!(
        witnesses.iter().all(|(reached, _)| *reached),
        "{witnesses:?}"
    );
    // The cell whose unknown bump committed: its script returns H3 twice. One more return with an incarnation of
    // H3's process after the restart that serves, which logs no request, and that return alone.
    let committed = passing(&Config::restart(1, Cell::Unknown { commit: true }));
    assert_eq!(committed.degraded.restarts.boots.len(), 2);
    let mut again = committed.clone();
    let at = *own_at(&committed).last().expect("the restart that serves");
    let mut after = again.degraded.restarts.incarnations[at].clone();
    after.round += 1;
    after.ending = Ending::Waits;
    after.sent.clear();
    after.commands.clear();
    again.degraded.restarts.boots.push(after.round);
    again.degraded.restarts.incarnations.push(after);
    assert!(rerun_place(&again).starts_with("returns at rounds"));
    let mut thrice = committed.clone();
    let last = *thrice.degraded.restarts.boots.last().expect("a return");
    thrice.degraded.restarts.boots.push(last + 1);
    assert!(rerun_place(&thrice).starts_with("returns at rounds"));
    // Both returns at or before the first restart: the second return logged at the first's round. The first return
    // stands in its place, so the report fails by the second return's place alone.
    let mut merged = committed.clone();
    merged.degraded.restarts.boots[1] = merged.degraded.restarts.boots[0];
    assert!(rerun_place(&merged).starts_with("returns at rounds"));
    // Two returns in one round: the first return logged at the second's round, after the first restart.
    let mut doubled = committed;
    doubled.degraded.restarts.boots[0] = doubled.degraded.restarts.boots[1];
    assert!(rerun_place(&doubled).starts_with("returns at rounds"));
    let latency = passing(&Config::restart(1, Cell::Latency));
    // A last incarnation that a failed record read ended has no next one in any cell whose store window healed, at
    // whatever round the read failed. The cell's one restart is logged in the heal's round as ended by its role
    // read's one stopped read of the volume record, with H3's return in that round, the tenure it activated removed
    // and the request counts of the window and of the whole run summed again.
    let mut unread = latency.clone();
    let healed = window(&latency).healed().expect("a heal");
    let of = &mut unread.degraded.restarts.incarnations[0];
    let (actor, volume) = (of.actor, Key::Volume(of.volume));
    (of.round, of.to, of.returned) = (healed, of.from, None);
    of.ending = Ending::Unread {
        store: StoreClass::Unavailable,
    };
    of.commands.clear();
    let stopped = crate::storage::store::sim::Sent {
        reads: 1,
        writes: 0,
        stopped: 1,
    };
    of.sent = vec![(volume, stopped)];
    unread.degraded.restarts.boots = vec![healed];
    let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
    let mut seen = false;
    (unread.evidence.activations)
        .retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
    retotal(&mut unread);
    let faulted = (unread.degraded.windows.iter_mut()).find(|window| window.reach.holds(actor));
    let faulted = faulted.expect("the restart cell's store window");
    let super::faults::Close::Healed {
        counts,
        after: Some(after),
        ..
    } = &mut faulted.close
    else {
        unreachable!("a closed first recovery window");
    };
    // The owner actor sent nothing inside the fault, and the one stopped read in the first recovery window.
    for snapshot in [&mut *counts, &mut *after] {
        snapshot.retain(|(of, _), _| *of != actor);
        let fired = faulted.at_fire.iter().filter(|((of, _), _)| *of == actor);
        snapshot.extend(fired.map(|(at, sent)| (*at, *sent)));
    }
    let read = after.entry((actor, volume)).or_default();
    (read.reads, read.stopped) = (read.reads + 1, read.stopped + 1);
    assert!(rerun_place(&unread).ends_with("no next incarnation"));
    // The cell's window heals its episode's rounds after it fired: a heal one round earlier, with the counts kept, is
    // another episode than the script's.
    let mut early = latency.clone();
    let super::faults::Close::Healed { round, .. } = &mut early.degraded.windows[0].close else {
        unreachable!("a healed window");
    };
    *round -= 1;
    assert_eq!(judged(&early), Some(oracles::UNSCRIPTED));
    // The latency cell's owner process runs its one restart: a second incarnation that waits as standby and sends
    // nothing is another history than the cell's.
    let mut twice = latency.clone();
    let mut waiting = twice.degraded.restarts.incarnations[0].clone();
    (waiting.round, waiting.ending) = (waiting.round + 1, Ending::Waits);
    (waiting.sent, waiting.commands) = (Vec::new(), Vec::new());
    twice.degraded.restarts.incarnations.push(waiting);
    assert_eq!(judged(&twice), Some(oracles::RESTART_LATENCY));
    // A count one past the ceiling fails the uncounted rule before any sum reads it. Each later sum holds that count
    // without overflow, so with no ceiling the judgments answer this report by the latency rule and not by a panic.
    let mut vast = latency.clone();
    let row = vast.degraded.restarts.incarnations[0].sent[0];
    let more = crate::storage::store::sim::Sent {
        reads: oracles::COUNT_CEILING + 1,
        ..Default::default()
    };
    (vast.degraded.restarts.incarnations[0].sent).push((row.0, more));
    assert_eq!(judged(&vast), Some(oracles::UNCOUNTED));
    // The host rules build the cell's witnesses ahead of the ceiling, and the witnesses sum the same rows checked:
    // this row passes no sum over `u64`, so they read the incarnation by its counts, and the count failure stands.
    assert_eq!(hosts::expected(&vast).rule(), Some(oracles::UNCOUNTED));
    let mut undeferred = latency;
    if let Ending::Tenure { deferred, .. } =
        &mut undeferred.degraded.restarts.incarnations[0].ending
    {
        *deferred = 0;
    }
    assert_eq!(judged(&undeferred), Some(oracles::RESTART_LATENCY));
    let stale =
        run_shared(&Config::restart(1, Cell::StaleCurrentRead)).expect("a run inside the limits");
    let mut minted = stale.clone();
    minted.degraded.restarts.incarnations[0].ending = Ending::Tenure {
        tenure: Tenure { g: 0, a: 0 },
        charged: 0,
        deferred: 0,
    };
    assert_eq!(judged(&minted), Some(oracles::RESTART_KILLED));
    let mut commanded = stale.clone();
    commanded.degraded.restarts.incarnations[0]
        .commands
        .push("report");
    assert_eq!(judged(&commanded), Some(oracles::RESTART_DEVICE));
    let mut unbounded = stale.clone();
    unbounded.degraded.restarts.incarnations[0].sent[0].1.reads += 2;
    assert_eq!(judged(&unbounded), Some(oracles::RESTART_BOUND));
    let mut unpublished = stale.clone();
    for tenure in hosts::publishers(&stale, SHARD) {
        hosts::carried(&mut unpublished, SHARD, tenure, None);
    }
    assert_eq!(
        (hosts::expected(&unpublished), unrun(&unpublished)),
        (hosts::expected(&stale), None),
        "the Publishes taken out alone change no verdict and miss no witness"
    );
    let mut unregressed = stale;
    let regression = Ending::Unread {
        store: StoreClass::Regression,
    };
    let incarnations = &mut unregressed.degraded.restarts.incarnations;
    let at = incarnations.iter().position(|of| of.ending == regression);
    incarnations.truncate(at.expect("the regressed read") + 1);
    incarnations.last_mut().expect("the regressed read").ending = Ending::Waits;
    // With no regressed read the report holds no rerun, so the fleet's count of reruns is none.
    unregressed.hosts.refused_reruns = 0;
    retotal(&mut unregressed);
    let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
    let activations = &mut unregressed.evidence.activations;
    let ended: Vec<Tenure> = (activations.iter())
        .filter(|(of, ..)| *of == shard)
        .skip(1)
        .map(|(_, tenure, ..)| *tenure)
        .collect();
    let mut seen = false;
    activations.retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
    let published = hosts::publishers(&unregressed, SHARD);
    assert!(
        !published.is_empty() && published.iter().all(|tenure| ended.contains(tenure)),
        "the tenures behind the regressed read publish at their open: {published:?} of {ended:?}"
    );
    for tenure in published {
        hosts::carried(&mut unregressed, SHARD, tenure, None);
    }
    assert_eq!(unrun(&unregressed), Some(hosts::RESTART_REGRESSED));
}

#[test]
fn a_restart_kill_arm_takes_only_the_first_request_of_its_key_and_kind() {
    use super::restarting::OnKey;
    use crate::storage::store::sim::{Arm, Shared};
    use crate::storage::store::{Outcome, Store, Write};
    let store = Shared::new();
    let shard = crate::net::ownership::Shard::new(1).expect("a shard");
    let key = Key::Shard(shard);
    let write = Write::Create(b"v1".to_vec());
    let mut armed = OnKey {
        inner: store.clone(),
        arm: Some((key, true, Arm::LostWrite)),
        pass: 0,
    };
    assert!(matches!(armed.read(&key), Ok(None)));
    assert!(matches!(
        armed.write(&Key::Page(shard, 0), &write),
        Outcome::Committed(_)
    ));
    assert!(matches!(armed.write(&key, &write), Outcome::Committed(_)));
    assert!(store.0.borrow().current(&key).is_none());
    assert!(armed.arm.is_none());
    assert!(matches!(armed.write(&key, &write), Outcome::Committed(_)));
    assert!(store.0.borrow().current(&key).is_some());
}

#[test]
fn a_restart_record_arm_passes_the_role_read_and_takes_the_second_shard_record_read() {
    use super::restarting::OnKey;
    use crate::storage::store::sim::{Arm, Shared};
    use crate::storage::store::{Outcome, Store, Write};
    let store = Shared::new();
    let shard = crate::net::ownership::Shard::new(1).expect("a shard");
    let key = Key::Shard(shard);
    let write = Write::Create(b"v1".to_vec());
    assert!(matches!(
        store.clone().write(&key, &write),
        Outcome::Committed(_)
    ));
    let mut armed = OnKey {
        inner: store.clone(),
        arm: Some((key, false, Arm::Unavailable)),
        pass: 1,
    };
    assert!(matches!(
        armed.write(&key, &write),
        Outcome::NotCommitted(_)
    ));
    assert!(matches!(armed.read(&Key::Page(shard, 0)), Ok(None)));
    assert!(matches!(armed.read(&key), Ok(Some(_))));
    assert!(armed.arm.is_some());
    assert!(armed.read(&key).is_err());
    assert!(armed.arm.is_none());
    assert!(matches!(armed.read(&key), Ok(Some(_))));
}

#[test]
fn each_restart_cell_has_its_own_identity_and_name() {
    use std::collections::BTreeSet;
    let identities: BTreeSet<String> = (Cell::ALL.iter())
        .map(|&cell| Config::restart(1, cell).identity())
        .collect();
    let names: BTreeSet<&str> = Cell::ALL.iter().map(|cell| cell.name()).collect();
    assert_eq!(
        (identities.len(), names.len()),
        (Cell::ALL.len(), Cell::ALL.len())
    );
    let kill = Cell::ALL.iter().filter(|cell| cell.arm().is_some());
    assert_eq!(kill.count(), 2);
}

const TAKEN: u32 = hosts::TAKEN as u32 + 1;

fn takeovers(report: &Report) -> Vec<&Incarnation> {
    let incarnations = incarnations(report).iter();
    incarnations.filter(|of| of.shard == TAKEN).collect()
}

fn takeover_cell(config: &Config) -> Report {
    let report = passing(config);
    let last = *takeovers(&report).last().expect("a takeover of s2");
    let tenure = served(last).expect("the last incarnation serves");
    assert_eq!(activated_on(&report, TAKEN), [tenure]);
    assert_eq!(last.commands, ["report", "register", "lineage", "report"]);
    assert_eq!(last.host, 1006);
    // The incarnation that serves sends exactly its intended operations on its two records: a takeover's, or a
    // lineage restart's after a compare-and-swap that committed with an unknown reply.
    let intended = match last.takeover {
        true => [(4, 0), (4, 1)],
        false => [(5, 0), (5, 1)],
    };
    assert_eq!(records_sent(&report, last), intended, "{last:?}");
    report
}

#[test]
fn a_takeover_under_a_store_outage_refuses_before_its_compare_and_swap_and_completes_after_the_heal()
 {
    takeover_outage_on(1);
}

pub(super) fn takeover_outage_on(root: u64) {
    use super::restarting::Takeover;
    let report = takeover_cell(&Config::takeover(root, Takeover::Outage));
    let window = report
        .degraded
        .windows
        .iter()
        .find(|window| window.reach.holds(owner_actor(hosts::TAKER)));
    let window = window.expect("the takeover cell's store window");
    let healed = window.healed().expect("a heal");
    assert_eq!(healed, window.fired + Takeover::Outage.rounds());
    let all = takeovers(&report);
    let (refused, served_after) = all.split_at(all.len() - 1);
    assert!(
        refused.len() as u64 >= FAULT_ROUNDS / 2,
        "the witness stays valid: {}",
        refused.len()
    );
    // The host loop's sweep of H3's two recoveries leaves one gap in H5's periods, and the outage outlasts it.
    let rounds: Vec<u64> = refused.iter().map(|of| of.round).collect();
    let long: Vec<_> = rounds
        .windows(2)
        .filter(|pair| pair[1] - pair[0] > 2)
        .collect();
    assert!(
        matches!(long[..], [pair] if pair[1] + 2 < healed),
        "{rounds:?}"
    );
    for of in refused {
        assert!(
            of.takeover && window.fired <= of.round && of.round < healed,
            "{of:?}"
        );
        assert_eq!(of.commands, Vec::<&str>::new());
        let [(Key::Volume(_), sent)] = of.sent.as_slice() else {
            panic!("one stopped volume-record read: {of:?}");
        };
        assert_eq!((sent.reads, sent.writes, sent.stopped), (1, 0, 1));
    }
    let [after] = served_after else {
        unreachable!("one last takeover");
    };
    assert!(after.takeover && after.round == healed + 1, "{after:?}");
    let (rounds, _) = window.first().expect("a closed first recovery window");
    assert!(rounds.contains(&after.round), "{rounds:?}");
}

/// The one longer gap between the outage's refused takeovers is the host loop's sweeps of the lost host's other
/// shards (`HostLog::sweeps`). On root 1 the refused takeovers of s2's successor run one or two rounds apart but for
/// one gap, which the sweeps of s0 and then s1 fill: the first starts at most two rounds after the gap's first
/// takeover, the second starts where the first ends, and the gap's last takeover runs at most two rounds after it
/// ends. With the refused takeovers from the fourth one to twelve rounds past the gap removed, each with its one
/// read out of its process's whole-run counts and of the window's closing counts (`drop_reads`), the one gap holds
/// more than the sweeps, and with the sweep of s1 removed the gap is no longer filled: each reads the witness
/// `takeover-refused-in-store-outage` missing. A sweep row fills the gap only as the recovery sweep of a takeover of
/// its shard that the report bears out. The witness is missing as well when a copy of s1's row stands beside it, two
/// rows for the shard's one takeover, when a second row for s0 spans the widened gap, when s1's row ends twelve
/// rounds later over the takeovers removed there, when s1's row names a shard no host took over, when s1's report
/// lacks the recovery of its takeover's tenure, and when s1's takeover began after its sweep. Every judgment passes
/// each of these reports but the last one, and the hosts' expectation reads the witness unrun
/// ([`hosts::TAKEOVER_REFUSED`]).
#[test]
fn the_refused_takeovers_longer_gap_is_the_host_loops_sweeps() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Outage));
    let refused = |report: &Report| {
        let witnesses = oracles::takeover_witnesses(report, Takeover::Outage);
        (witnesses.iter()).any(|&(held, witness)| held && witness == hosts::TAKEOVER_REFUSED)
    };
    assert!(refused(&report));
    let ran = |report: &Report| -> Vec<u64> {
        let takeovers = takeovers(report);
        takeovers.iter().map(|of| of.round).collect()
    };
    let longer = |rounds: &[u64]| -> Vec<(u64, u64)> {
        let pairs = rounds.windows(2).map(|pair| (pair[0], pair[1]));
        pairs.filter(|(before, after)| after - before > 2).collect()
    };
    let rounds = ran(&report);
    let [(before, after)] = longer(&rounds)[..] else {
        panic!("one longer gap: {rounds:?}");
    };
    let [(1, from, between), (2, then, to)] = report.hosts.sweeps[..2] else {
        panic!("the sweeps of s0 and s1: {:?}", report.hosts.sweeps);
    };
    assert_eq!(between, then);
    assert!(before < from && from <= before + 2, "{rounds:?}");
    assert!(to <= after && after <= to + 2, "{rounds:?}");
    // The takeovers after the third one, up to twelve rounds past the gap.
    let kept = rounds[2];
    assert!(kept < before);
    let resumed = (rounds.iter().copied()).find(|&round| round >= after + 12);
    let resumed = resumed.expect("a refused takeover twelve rounds past the gap");
    let without = |rounds: std::ops::Range<u64>| {
        let mut skipped = report.clone();
        let removed =
            |of: &Incarnation| of.shard == TAKEN && of.takeover && rounds.contains(&of.round);
        let at: Vec<usize> = (incarnations(&skipped).iter().enumerate())
            .filter(|(_, of)| removed(of))
            .map(|(at, _)| at)
            .collect();
        for at in at {
            drop_reads(&mut skipped, at);
        }
        let log = &mut skipped.degraded.restarts.incarnations;
        log.retain(|of| !removed(of));
        skipped
    };
    let skipped = without(kept + 1..resumed);
    assert_eq!(longer(&ran(&skipped)), [(kept, resumed)]);
    assert!(!refused(&skipped));
    let mut unswept = report.clone();
    unswept.hosts.sweeps.remove(1);
    assert!(!refused(&unswept));
    // A copy of s1's row: two rows of the shard beside its one takeover, and the report bears out neither.
    let mut doubled = report.clone();
    doubled.hosts.sweeps.push((2, then, to));
    assert!(!refused(&doubled));
    let mut fabricated = skipped.clone();
    fabricated.hosts.sweeps.push((1, kept + 1, resumed - 2));
    assert!(!refused(&fabricated));
    let mut stretched = without(after..resumed);
    assert_eq!(longer(&ran(&stretched)), [(before, resumed)]);
    stretched.hosts.sweeps[1].2 = resumed;
    assert!(!refused(&stretched));
    let mut untaken = report.clone();
    untaken.hosts.sweeps[1].0 = 4;
    assert!(!refused(&untaken));
    let mut unrecovered = report.clone();
    let recoveries = &mut unrecovered.shards[1].recoveries;
    assert_eq!(recoveries.len(), 2);
    recoveries.pop();
    assert!(!refused(&unrecovered));
    let mut early = report.clone();
    let mut incarnations = early.degraded.restarts.incarnations.iter_mut();
    let taking = incarnations.find(|of| of.takeover && of.shard == 2);
    taking.expect("the takeover of s1").round = then + 1;
    assert!(!refused(&early));
    // Each altered report but the last keeps its requests balanced, so every judgment passes it and the hosts'
    // expectation reads the witness unrun. The report with s1's takeover moved fails the judgment of the window's
    // firing ahead of the witness.
    let cases = [
        ("skipped", &skipped),
        ("unswept", &unswept),
        ("doubled", &doubled),
        ("fabricated", &fabricated),
        ("stretched", &stretched),
        ("untaken", &untaken),
        ("unrecovered", &unrecovered),
    ];
    for (name, case) in cases {
        assert_eq!(judged(case), None, "{name}");
        assert_eq!(unrun(case), Some(hosts::TAKEOVER_REFUSED), "{name}");
    }
}

#[test]
fn a_takeover_under_store_latency_waits_its_charged_rounds_and_completes_later() {
    takeover_latency_on(1);
}

pub(super) fn takeover_latency_on(root: u64) {
    use super::restarting::Takeover;
    let report = takeover_cell(&Config::takeover(root, Takeover::Latency));
    let [taken] = takeovers(&report)[..] else {
        panic!("one takeover: {:?}", takeovers(&report));
    };
    let Ending::Tenure {
        charged, deferred, ..
    } = taken.ending
    else {
        unreachable!("the takeover serves");
    };
    let requests: u64 = taken
        .sent
        .iter()
        .map(|(_, sent)| sent.reads + sent.writes)
        .sum();
    assert!(taken.takeover);
    assert_eq!((charged, deferred), (requests * LATENCY_ROUNDS, charged));
}

#[test]
fn an_unknown_takeover_compare_and_swap_that_committed_ends_in_a_lineage_restart_that_serves_warm()
{
    takeover_unknown_on(1, true);
}

#[test]
fn an_unknown_takeover_compare_and_swap_that_did_not_commit_is_taken_again_at_the_record_s_attempt()
{
    takeover_unknown_on(1, false);
}

pub(super) fn takeover_unknown_on(root: u64, commit: bool) {
    use super::restarting::Takeover;
    let config = Config::takeover(root, Takeover::Unknown { commit });
    let report = match commit {
        true => takeover_cell(&config),
        false => passing(&config),
    };
    let all = takeovers(&report);
    let [unknown, next, ..] = all[..] else {
        panic!("a takeover and the next incarnation: {all:?}");
    };
    assert_eq!(all.len(), 2 + usize::from(!commit), "{all:?}");
    assert!(unknown.takeover && !next.takeover);
    assert_eq!(
        unknown.ending,
        Ending::Refused {
            check: Some(RecoveryCheck::TakeOver),
            store: Some(StoreClass::Unknown),
            held: None,
        }
    );
    assert_eq!(unknown.commands, Vec::<&str>::new());
    // The unknown reply ends the takeover with no hold: the same takeover logged as held at a tenure fails the rule
    // and reaches no witness.
    let mut held = report.clone();
    let log = &mut held.degraded.restarts.incarnations;
    let at = log.iter().position(|of| of.shard == TAKEN && of.takeover);
    log[at.expect("the unknown takeover")].ending = Ending::Refused {
        check: Some(RecoveryCheck::TakeOver),
        store: Some(StoreClass::Unknown),
        held: Some(Tenure { g: 1, a: 2 }),
    };
    assert_eq!(judged(&held), Some(oracles::TAKEOVER_UNKNOWN));
    let witnesses = oracles::takeover_witnesses(&held, Takeover::Unknown { commit });
    assert!(witnesses.contains(&(false, hosts::UNKNOWN_TAKEOVER_CAS)));
    match commit {
        true => {
            assert_eq!(next.from, unknown.from + 1);
            let tenure = served(next).expect("the lineage restart serves");
            assert_eq!(tenure.a, 2 * (u64::from(next.from) + 1));
            let recovered = &report.shards[hosts::TAKEN].recoveries;
            let last = recovered.last().expect("the successor's recovery");
            assert_eq!(last.tenure, tenure);
            assert!(
                last.sweep
                    .is_some_and(|(found, kept)| found == kept && found > 0),
                "{last:?}"
            );
        }
        false => {
            assert_eq!((next.from, &next.ending), (unknown.from, &Ending::Waits));
            assert_eq!(next.commands, Vec::<&str>::new());
            // The agent sends its kept nomination again, and H5's next takeover of s2 takes it over and serves.
            let again = all.last().expect("the repeated takeover");
            let tenure = served(again).expect("the repeated takeover serves");
            assert!(again.takeover && again.from == unknown.from);
            assert_eq!(activated_on(&report, TAKEN), [tenure]);
            let attempts: Vec<_> = (report.hosts.takeovers.iter())
                .filter(|attempt| attempt.shard == TAKEN)
                .map(|attempt| attempt.refused.as_deref())
                .collect();
            assert_eq!(attempts, [Some("TakeOver"), None]);
            let at = (report.degraded.restarts.incarnations.iter())
                .position(|of| of.shard == TAKEN && !of.takeover)
                .expect("the waiting incarnation");
            let mut commanded = report.clone();
            commanded.degraded.restarts.incarnations[at]
                .commands
                .push("report");
            assert_eq!(judged(&commanded), Some(oracles::TAKEOVER_UNKNOWN));
            let mut moved = report.clone();
            moved.degraded.restarts.incarnations[at].from += 1;
            assert_eq!(judged(&moved), Some(oracles::TAKEOVER_UNKNOWN));
            // The waiting incarnation read the predecessor's record by its two role reads: with them out of its log
            // and of the whole-run counts, it waits under no record it read.
            let mut unread = report.clone();
            let of = &mut unread.degraded.restarts.incarnations[at];
            let (actor, sent) = (of.actor, std::mem::take(&mut of.sent));
            for (key, sent) in sent {
                total(&mut unread, actor, key).reads -= sent.reads;
            }
            assert_eq!(judged(&unread), Some(oracles::TAKEOVER_UNKNOWN));
            // The next incarnation runs as a second takeover, or returns the tenure the repeated takeover returned.
            let mut retried = report.clone();
            retried.degraded.restarts.incarnations[at].takeover = true;
            assert_eq!(judged(&retried), Some(oracles::TAKEOVER_UNKNOWN));
            let mut adopted = report.clone();
            adopted.degraded.restarts.incarnations[at].ending = Ending::Tenure {
                tenure,
                charged: 0,
                deferred: 0,
            };
            assert_eq!(judged(&adopted), Some(oracles::TAKEOVER_UNKNOWN));
            // A next incarnation whose role read returned `Role::Unnamed` logs `Ending::Unnamed`; the unknown rule
            // fails it and the standby witness reads unreached.
            let mut unnamed = report.clone();
            unnamed.degraded.restarts.incarnations[at].ending =
                Fleet::waiting_ending(&crate::host::Role::Unnamed);
            assert_eq!(judged(&unnamed), Some(oracles::TAKEOVER_UNKNOWN));
            let lost = Takeover::Unknown { commit: false };
            let standby = |report: &Report| {
                let witnesses = oracles::takeover_witnesses(report, lost);
                witnesses.contains(&(true, hosts::TAKEOVER_STANDBY))
            };
            assert!(standby(&report) && !standby(&commanded) && !standby(&adopted));
            assert!(!standby(&unnamed));
            // The waiting incarnation's role read returned the predecessor's record: the boot tenure's generation
            // and host, at the attempt count the refused takeover read.
            let activations = report.evidence.activations.iter();
            let mut of_shard = activations.filter(|(shard, ..)| shard.get() == TAKEN);
            let (_, boot, predecessor, _) = *of_shard.next().expect("the boot tenure");
            let target = next.standby.expect("the standby role's target");
            assert_eq!(owners::tenure_at(target), boot);
            assert_eq!((target.owner, target.attempts), (predecessor, unknown.from));
            let mut others = report.evidence.activations.iter();
            let other = others.find(|(_, _, host, _)| *host != predecessor);
            let (_, _, other, _) = *other.expect("another host's tenure");
            let generation = crate::net::ownership::ShardGeneration::new(boot.g + 1);
            let generation = generation.expect("a generation");
            type Role = crate::failover::retire::Target;
            let roles: [fn(Role, Role) -> Option<Role>; 4] = [
                |_, _| None,
                |target, wrong| {
                    Some(Role {
                        generation: wrong.generation,
                        ..target
                    })
                },
                |target, wrong| {
                    Some(Role {
                        owner: wrong.owner,
                        ..target
                    })
                },
                |target, wrong| {
                    Some(Role {
                        attempts: wrong.attempts,
                        ..target
                    })
                },
            ];
            let wrong = Role {
                generation,
                owner: other,
                attempts: target.attempts + 1,
            };
            for role in roles {
                let mut renamed = report.clone();
                renamed.degraded.restarts.incarnations[at].standby = role(target, wrong);
                assert_eq!(
                    judged(&renamed),
                    Some(oracles::TAKEOVER_UNKNOWN),
                    "{:?}",
                    role(target, wrong)
                );
                assert!(!standby(&renamed), "{:?}", role(target, wrong));
            }
            retake_altered(&report);
        }
    }
}

/// The retake rule and its witness against altered reports of the takeover cell whose compare-and-swap did not
/// commit: a repeated takeover whose bring-up opened no session, one from another record, a refused takeover logged
/// as a wait, or with the record one attempt above the one it read or with the retake's returned target, a
/// reservation command on the refused attempt's row of the host log and the taken attempt's row with no command, a
/// third attempt in the host log, a repeated takeover whose tenure the shard never activated, one logged in the round
/// of the standby wait, a third takeover in the incarnation log alone, under the retake's host and process or under
/// another host and another process, a fourth incarnation of the shard that is no takeover and returns no tenure,
/// after the retake in its process or under another host and process, a returned target that names another host,
/// generation or attempt count, a retake whose record, as the store held it and as its reply and its witnesses carry
/// it, tenure, returned target and activation stand one generation above the boot tenure's,
/// that tenure activated twice and a second activation of a tenure another incarnation returned each fail
/// [`oracles::TAKEOVER_RETAKEN`], and a repeated takeover whose bring-up opened no session lacks the witness.
/// Each clause of the retake also fails alone: a retake from the version of the record one attempt below the
/// predecessor's, with its reply, tenure, returned target, activation and witnesses to match, and one whose tenure
/// is two attempts above the record it read fail the retake rule, and a retake logged
/// under another host fails [`oracles::TAKEOVER_MINTED`]. The retake also needs its repeated nomination: the
/// witness the retake's host was addressed for s2 in the wait's round or later and before the retake's, named for
/// another shard, logged a round before the wait, in the retake's round or under another host, or naming another
/// attempt count, owner or generation than the record the retake read, fails the rule, and so do witness rows that
/// number other than the hosts' count of addressed witnesses, one row more than the count and one row fewer. The
/// refused takeover needs the first nomination: the
/// witness its host was addressed for s2 before its round, taken out of the rows and of the hosts' count, logged in
/// the refused takeover's round, named for another shard, logged under another host, or naming another attempt
/// count, owner or generation, fails the rule. The record the retake read is the one the store held:
/// a reply with another attempt count, owner or generation whose target the witnesses name, a reply with another
/// checkpoint cut or standby, and a stored version, with the reply alike, that names another host standby or holds
/// another generation than the target the retake returned, each fail the rule at that clause's place, and so does
/// the retake logged with no returned target, its ending and the shard's activation as they are.
fn retake_altered(report: &Report) {
    use super::restarting::Takeover;
    let text = "in the takeover cell whose compare-and-swap did not commit, the shard logged no takeover refused with its reply unknown, or that takeover left the record's attempt count other than it read it or returned a target; or after it and the successor's standby wait, the successor's next takeover did not take the shard over from the predecessor's record and serve, or ran no later than that wait, the first reply to its read of the shard's record was other than the last version of that record at the attempt count it read or that version named another standby than its host or another generation than the target it returned, the target it returned named another tenure or host than the one it served, the shard's activations after its boot tenure were other than that takeover's tenure on its host, or the shard's takeover attempts with their commands were other than the refused one and that takeover, or its incarnations over every host and process of the log were other than the refused takeover, that wait and that takeover; or from that wait's round to before that takeover's round, that host's agent addressed it no nomination witness for the shard that names the target of the record that takeover read, or that agent addressed it none that names that target before the refused takeover's round, or the rows of the witnesses the agents addressed numbered other than the hosts' count of them";
    assert_eq!(oracles::TAKEOVER_RETAKEN, text);
    let cell = Takeover::Unknown { commit: false };
    let witnesses = oracles::takeover_witnesses(report, cell);
    assert!(witnesses.contains(&(true, hosts::RETAKEN_AFTER_NOMINATION)));
    let retake = (report.degraded.restarts.incarnations.iter())
        .rposition(|of| of.shard == TAKEN && of.takeover)
        .expect("the repeated takeover");
    let rule = |alter: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        judged(&altered)
    };
    type Record = crate::failover::records::ShardRecord;
    type Target = crate::failover::retire::Target;
    /// The last version of s2's record at `attempts` in the store's history: the record a takeover that read that
    /// attempt count read.
    fn version(r: &mut Report, attempts: u32) -> &mut Record {
        let mut histories = r.evidence.histories.iter_mut();
        let (_, history) = (histories.find(|(of, _)| of.get() == TAKEN)).expect("s2's history");
        let mut versions = history.iter_mut();
        let read = versions.rfind(|record| record.attempts == attempts);
        read.expect("a version at the attempt count")
    }
    /// Names `target` in each witness for s2 that the agent of `host` addressed.
    fn renamed(r: &mut Report, host: u64, target: Target) {
        let rows = r.hosts.addressed_witnesses.iter_mut();
        for row in rows.filter(|row| (row.1, row.2) == (host, TAKEN)) {
            row.3 = target;
        }
    }
    /// Logs incarnation `at` with another reply to its read of s2's record: the version the store held at the attempt
    /// count it read, altered by `alter`, with each witness for s2 by its host naming the altered record's target.
    /// With `stored` the store's history holds the altered version in that version's place.
    fn reread(r: &mut Report, at: usize, stored: bool, alter: &dyn Fn(&mut Record)) {
        let (host, from) = {
            let of = &r.degraded.restarts.incarnations[at];
            (of.host, of.from)
        };
        let mut read = *version(r, from);
        alter(&mut read);
        if stored {
            *version(r, from) = read;
        }
        renamed(r, host, Target::of(&read));
        r.degraded.restarts.incarnations[at].replied = Some(read);
    }
    fn above(
        generation: crate::net::ownership::ShardGeneration,
    ) -> crate::net::ownership::ShardGeneration {
        crate::net::ownership::ShardGeneration::new(generation.get() + 1).expect("a generation")
    }
    let unserved = |r: &mut Report| {
        r.degraded.restarts.incarnations[retake].ending = Ending::Unopened;
        let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
        let activations = &mut r.evidence.activations;
        let mut seen = false;
        activations.retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
    };
    assert_eq!(rule(&unserved), Some(oracles::TAKEOVER_RETAKEN));
    let mut waiting = report.clone();
    unserved(&mut waiting);
    let witnesses = oracles::takeover_witnesses(&waiting, cell);
    assert!(witnesses.contains(&(false, hosts::RETAKEN_AFTER_NOMINATION)));
    assert_eq!(
        rule(&|r| r.degraded.restarts.incarnations[retake].from += 1),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // Each clause of the retake alone: another host with the record and the tenure kept, and a tenure two attempts
    // above the record the retake read, the returned target raised with the tenure so the target still names the
    // tenure. The judgment reads the shard through H5's own incarnations, so the retake logged under another host
    // leaves its activation with no incarnation that returned it and fails the minted rule. The retake from another
    // record stands below, with the controls of the record the retake read.
    let raised = |r: &mut Report| {
        let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
        let of = &mut r.degraded.restarts.incarnations[retake];
        if let Ending::Tenure { tenure, .. } = &mut of.ending {
            tenure.a += 2;
        }
        of.returned.as_mut().expect("the retake's target").attempts += 1;
        let mut activations = r.evidence.activations.iter_mut();
        let last = activations.rfind(|(of, ..)| *of == shard);
        last.expect("the retake's activation").1.a += 2;
    };
    let clauses: [&dyn Fn(&mut Report); 2] = [
        &|r| r.degraded.restarts.incarnations[retake].host += 1,
        &raised,
    ];
    let failed = [oracles::TAKEOVER_MINTED, oracles::TAKEOVER_RETAKEN];
    for (clause, (alter, failed)) in clauses.into_iter().zip(failed).enumerate() {
        assert_eq!(rule(alter), Some(failed), "{clause}");
    }
    assert_eq!(
        rule(&|r| {
            let again = r.hosts.takeovers.last().expect("an attempt").clone();
            r.hosts.takeovers.push(again);
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    assert_eq!(
        rule(&|r| {
            let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
            let activations = &mut r.evidence.activations;
            let mut seen = false;
            activations.retain(|(of, ..)| *of != shard || !std::mem::replace(&mut seen, true));
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The retake's tenure activated twice: s2 has two activations after its boot tenure.
    let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
    assert_eq!(
        rule(&|r| {
            let activations = &mut r.evidence.activations;
            let again = *(activations.iter().rfind(|(of, ..)| *of == shard)).expect("the retake");
            activations.push(again);
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    let first = (report.degraded.restarts.incarnations.iter())
        .position(|of| of.shard == TAKEN && of.takeover)
        .expect("the refused takeover");
    // The refused takeover logged as a wait: the cell then holds no takeover refused with its reply unknown, and the
    // retake rule fails the report itself.
    assert_eq!(
        rule(&|r| r.degraded.restarts.incarnations[first].ending = Ending::Waits),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The refused takeover's compare-and-swap did not commit: logged with the record one attempt above the one it
    // read, or with a returned target, it fails the rule.
    assert_eq!(
        rule(&|r| r.degraded.restarts.incarnations[first].to += 1),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    assert_eq!(
        rule(&|r| {
            let returned = r.degraded.restarts.incarnations[retake].returned;
            r.degraded.restarts.incarnations[first].returned = returned;
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // Each attempt row of the host log holds the reservation commands of its takeover: a command on the refused
    // attempt's row, and the taken attempt's row with none.
    let rows: Vec<usize> = (report.hosts.takeovers.iter().enumerate())
        .filter(|(_, attempt)| attempt.shard == TAKEN)
        .map(|(at, _)| at)
        .collect();
    let [refused_row, taken_row] = rows[..] else {
        panic!("two attempt rows: {rows:?}");
    };
    assert_eq!(
        rule(&|r| r.hosts.takeovers[refused_row].commands.push("report")),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    assert_eq!(
        rule(&|r| r.hosts.takeovers[taken_row].commands.clear()),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The retake logged in the round of the standby wait: the repeated nomination comes after the wait.
    let wait = (report.degraded.restarts.incarnations.iter())
        .rposition(|of| of.shard == TAKEN && !of.takeover)
        .expect("the standby wait");
    assert!(wait < retake);
    assert_eq!(
        rule(&|r| {
            let incarnations = &mut r.degraded.restarts.incarnations;
            incarnations[retake].round = incarnations[wait].round;
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // A third takeover of s2 in the incarnation log alone: one more refused takeover and its standby wait after the
    // retake, with the request totals summed again and the host's attempt rows unchanged.
    let refused = (report.degraded.restarts.incarnations.iter())
        .position(|of| of.shard == TAKEN && of.takeover)
        .expect("the refused takeover");
    assert!(refused < wait);
    assert_eq!(
        rule(&|r| {
            let incarnations = &mut r.degraded.restarts.incarnations;
            let round = incarnations[retake].round;
            for (from, later) in [(refused, 1), (wait, 1)] {
                let mut again = incarnations[from].clone();
                again.round = round + later;
                incarnations.push(again);
            }
            retotal(r);
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The first word of the place at which an altered report fails the retake rule, which names the clause.
    let clause = |alter: &dyn Fn(&mut Report)| {
        let mut altered = report.clone();
        alter(&mut altered);
        match oracles::degraded(&altered) {
            Some(Verdict::Fail(rule, at)) if rule == oracles::TAKEOVER_RETAKEN => {
                at.split(' ').next().map(str::to_owned)
            }
            _ => None,
        }
    };
    // An incarnation of s2 under another host and another process: the standby wait, logged as one that H1's owner
    // process ran on H1 and sent nothing in, with the request totals and the host's attempt rows unchanged. It is
    // outside the incarnations of H5's process, so the count of the shard's incarnations over the whole log alone
    // fails it: logged as a third takeover, and logged as no takeover.
    let foreign = |r: &mut Report, takeover: bool| {
        let h1 = r.config.shape.host_of(1).expect("H1").get();
        let incarnations = &mut r.degraded.restarts.incarnations;
        let mut foreign = incarnations[wait].clone();
        foreign.takeover = takeover;
        foreign.host = h1;
        foreign.actor = super::restarting::owner_actor(1);
        foreign.sent.clear();
        foreign.commands.clear();
        assert_ne!((foreign.host, foreign.actor), {
            let of = &incarnations[wait];
            (of.host, of.actor)
        });
        incarnations.push(foreign);
    };
    // A fourth incarnation of s2 in H5's process after the retake that is no takeover and returns no tenure: the
    // standby wait, logged one round after the retake as a wait under no record that names its host, with no
    // request.
    let unnamed = |r: &mut Report| {
        let incarnations = &mut r.degraded.restarts.incarnations;
        let mut after = incarnations[wait].clone();
        after.round = incarnations[retake].round + 1;
        after.ending = Ending::Unnamed;
        after.standby = None;
        after.sent.clear();
        after.commands.clear();
        incarnations.push(after);
    };
    let fourth = [
        clause(&|r| foreign(r, true)),
        clause(&|r| foreign(r, false)),
        clause(&unnamed),
    ];
    let fourth = fourth.each_ref().map(|at| at.as_deref());
    assert_eq!(fourth, [Some("incarnations"); 3]);
    // The target the retake returned names another host, another generation or another attempt count than the
    // tenure it served. The target's generation is also the one the record the retake read holds, so the attempt
    // count is the alteration that leaves that record's binding whole.
    let other = (report.evidence.activations.iter())
        .map(|(_, _, host, _)| *host)
        .find(|host| host.get() != report.degraded.restarts.incarnations[retake].host)
        .expect("another host's tenure");
    assert_eq!(
        rule(&|r| {
            let returned = &mut r.degraded.restarts.incarnations[retake].returned;
            returned.as_mut().expect("the retake's target").owner = other;
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    assert_eq!(
        rule(&|r| {
            let returned = &mut r.degraded.restarts.incarnations[retake].returned;
            let target = returned.as_mut().expect("the retake's target");
            target.generation = above(target.generation);
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    assert_eq!(
        rule(&|r| {
            let returned = &mut r.degraded.restarts.incarnations[retake].returned;
            returned.as_mut().expect("the retake's target").attempts += 1;
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The retake keeps the boot tenure's generation: with the record it read, as the store held it, as its reply
    // carried it and as its witnesses name it, its tenure, the target it returned and the shard's activation of that
    // tenure all one generation above, the reply is the stored record, the target still names the tenure and the
    // activation is still the retake's, and the generation alone fails the rule.
    assert_eq!(
        rule(&|r| {
            reread(r, retake, true, &|record| {
                record.generation = above(record.generation)
            });
            let of = &mut r.degraded.restarts.incarnations[retake];
            let Ending::Tenure { tenure, .. } = &mut of.ending else {
                panic!("the retake serves");
            };
            tenure.g += 1;
            let target = of.returned.as_mut().expect("the retake's target");
            target.generation = above(target.generation);
            let mut activations = r.evidence.activations.iter_mut();
            let last = activations.rfind(|(of, ..)| *of == shard);
            last.expect("the retake's activation").1.g += 1;
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // An incarnation after the standby wait that is no takeover returns a tenure of its own, and s2 activates it
    // before the retake's: every activation is a returned tenure and the last one is the retake's.
    assert_eq!(
        rule(&|r| {
            let mut extra = r.degraded.restarts.incarnations[retake].clone();
            extra.takeover = false;
            let Ending::Tenure { tenure, .. } = &mut extra.ending else {
                panic!("the retake serves");
            };
            tenure.a += 2;
            let other = *tenure;
            r.degraded.restarts.incarnations.insert(retake, extra);
            let activations = &mut r.evidence.activations;
            let at = (activations.iter().rposition(|(of, ..)| *of == shard)).expect("the retake");
            let (_, _, host, _) = activations[at];
            activations.insert(at, (shard, other, host, BringUp::Served));
            retotal(r);
        }),
        Some(oracles::TAKEOVER_RETAKEN)
    );
    // The retake runs on the repeated nomination: with no witness for s2 addressed by the retake's host in the wait's
    // round or later and before the retake's round that names the target of the record the retake read, whether the
    // repeated one is named for another shard, logged before the wait, in the retake's own round or by another host,
    // or names another attempt count, owner or generation, the retake fails the rule.
    type Row = (u64, u64, u32, crate::failover::retire::Target);
    let retaking = report.degraded.restarts.incarnations[retake].clone();
    let waited = report.degraded.restarts.incarnations[wait].round;
    let read = (retaking.replied.as_ref()).map(crate::failover::retire::Target::of);
    let repeated = |row: &Row| {
        let &(round, host, of, target) = row;
        (host, of) == (retaking.host, TAKEN)
            && waited <= round
            && round < retaking.round
            && read == Some(target)
    };
    let rows = &report.hosts.addressed_witnesses;
    assert!(rows.iter().any(repeated), "{rows:?}");
    let moved = |of: &dyn Fn(&Row) -> bool, to: &dyn Fn(&mut Row)| {
        rule(&|r| {
            for row in r.hosts.addressed_witnesses.iter_mut().filter(|row| of(row)) {
                to(row);
            }
        })
    };
    let other = report.shards[0].owner.get();
    assert_ne!(other, retaking.host);
    let unread = crate::failover::records::Host::new(retaking.host).expect("the retake's host");
    assert_ne!(Some(unread), read.map(|read| read.owner));
    // A witness named for another shard or logged by another host, or one that names another attempt count, owner
    // or generation than the record the retake read.
    let misnamed: [&dyn Fn(&mut Row); 5] = [
        &|row| row.2 = u32::MAX,
        &|row| row.1 = other,
        &|row| row.3.attempts += 1,
        &|row| row.3.owner = unread,
        &|row| row.3.generation = above(row.3.generation),
    ];
    let unrepeated: [&dyn Fn(&mut Row); 2] =
        [&|row| row.0 = waited - 1, &|row| row.0 = retaking.round];
    for (clause, to) in unrepeated.into_iter().chain(misnamed).enumerate() {
        let moved = moved(&repeated, to);
        assert_eq!(moved, Some(oracles::TAKEOVER_RETAKEN), "{clause}");
    }
    // The refused takeover ran on the first nomination: before its round the agent of its host addressed it a
    // witness for s2 that names the same target. With that witness out of the rows and of the hosts' count, logged
    // in the refused takeover's own round, named for another shard, logged by another host, or naming another
    // attempt count, owner or generation, the rule fails though the repeated nomination stands. The refused
    // takeover's write did not commit, so its reply is the record the retake read.
    let refusing = &report.degraded.restarts.incarnations[first];
    assert_eq!(refusing.replied, retaking.replied);
    let nominating = |row: &Row| {
        let &(round, host, of, target) = row;
        (host, of) == (refusing.host, TAKEN) && round < refusing.round && read == Some(target)
    };
    assert!(rows.iter().any(nominating), "{rows:?}");
    let unnominated = rule(&|r| {
        let rows = &mut r.hosts.addressed_witnesses;
        let logged = rows.len();
        rows.retain(|row| !nominating(row));
        r.hosts.addressed -= u32::try_from(logged - rows.len()).expect("a count of rows");
    });
    assert_eq!(unnominated, Some(oracles::TAKEOVER_RETAKEN));
    let late: [&dyn Fn(&mut Row); 1] = [&|row| row.0 = refusing.round];
    for (clause, to) in late.into_iter().chain(misnamed).enumerate() {
        let moved = moved(&nominating, to);
        assert_eq!(moved, Some(oracles::TAKEOVER_RETAKEN), "{clause}");
    }
    // The record the retake read is the one the store held: its first reply is the last version of s2's record at
    // the attempt count it read. A reply altered in its target, the attempt count, the owner or the generation, with
    // each witness for s2 by the retake's host naming the altered target, and a reply altered outside its target,
    // in the checkpoint's cut or the standby, is no version the store held: the witness and the reply agree, and the
    // rule fails.
    let mut held = report.clone();
    assert_eq!(
        retaking.replied.as_ref(),
        Some(&*version(&mut held, retaking.from))
    );
    let replies: [&dyn Fn(&mut Record); 5] = [
        &|record| record.attempts += 1,
        &|record| record.owner = unread,
        &|record| record.generation = above(record.generation),
        &|record| record.cut += 1,
        &|record| record.standby = None,
    ];
    // The stored version altered as the reply is: the reply is then the record the store held, and a version that
    // names another host standby, or one of another generation than the target the retake returned, fails the rule.
    let elsewhere = report.shards[0].owner;
    let stored: [&dyn Fn(&mut Record); 2] =
        [&|record| record.standby = Some(elsewhere), &|record| {
            record.generation = above(record.generation)
        }];
    // Every clause of the rule returns one text, so these eight controls name their clause by the failure's place.
    // The place states the clause's whole condition: the reply of a stored control is the version the store held,
    // and the clause reads the returned target ahead of the stored version.
    let unheld = format!(
        "no returned target, or the reply is not the last version at attempt count {}, or that version names another standby than host {} or another generation than that target",
        retaking.from, retaking.host
    );
    // The retake logged with no returned target: its ending and the shard's activation still name its tenure, so
    // no rule ahead of this one fails.
    let mut unreturned = report.clone();
    unreturned.degraded.restarts.incarnations[retake].returned = None;
    let (failed, at) = failed_at(&unreturned);
    assert_eq!(failed, oracles::TAKEOVER_RETAKEN);
    assert!(at.ends_with(&unheld), "{at}");
    let replies = replies.into_iter().map(|alter| (false, alter));
    let stored = stored.into_iter().map(|alter| (true, alter));
    for (clause, (stored, alter)) in replies.chain(stored).enumerate() {
        let mut altered = report.clone();
        reread(&mut altered, retake, stored, alter);
        let (failed, at) = failed_at(&altered);
        assert_eq!(failed, oracles::TAKEOVER_RETAKEN, "{clause}");
        assert!(at.ends_with(&unheld), "{clause}: {at}");
    }
    // A retake from another record, the version one attempt below the predecessor's: its reply is that version, its
    // tenure is one attempt above it, and the target it returned, the shard's activation and each witness for s2 by
    // its host name them, so the record it read alone, another than the refused takeover read, fails the rule.
    let below = |r: &mut Report| {
        let from = retaking.from - 1;
        let read = *version(r, from);
        renamed(r, retaking.host, Target::of(&read));
        let of = &mut r.degraded.restarts.incarnations[retake];
        (of.from, of.replied) = (from, Some(read));
        if let Ending::Tenure { tenure, .. } = &mut of.ending {
            tenure.a -= 2;
        }
        of.returned.as_mut().expect("the retake's target").attempts -= 1;
        let mut activations = r.evidence.activations.iter_mut();
        let last = activations.rfind(|(of, ..)| *of == shard);
        last.expect("the retake's activation").1.a -= 2;
    };
    assert_eq!(rule(&below), Some(oracles::TAKEOVER_RETAKEN));
    // Each addressed witness has one row: a second copy of the repeated row that the hosts' count lacks and a count
    // one below the rows, each one row more than the count, and a count one above the rows fail the rule.
    assert_eq!(rows.len(), report.hosts.addressed as usize);
    let uncounted = rule(&|r| {
        let row = *(r.hosts.addressed_witnesses.iter())
            .find(|row| repeated(row))
            .expect("the repeated row");
        r.hosts.addressed_witnesses.push(row);
    });
    assert_eq!(uncounted, Some(oracles::TAKEOVER_RETAKEN));
    let short = rule(&|r| r.hosts.addressed -= 1);
    assert_eq!(short, Some(oracles::TAKEOVER_RETAKEN));
    let long = rule(&|r| r.hosts.addressed += 1);
    assert_eq!(long, Some(oracles::TAKEOVER_RETAKEN));
}

/// The live controls of the two rules the fleet's reruns and repeated nominations reach, run by the scheduled
/// aggregate: with each rerun of a refused restart dropped, the outage cell's refused incarnation has no next one and
/// fails [`oracles::RESTART_RERUN`]; with the repeated nomination dropped, the lost compare-and-swap's standby takes
/// nothing over and fails [`oracles::TAKEOVER_RETAKEN`].
pub(super) fn rerun_and_retake_controls_on(root: u64) {
    use super::restarting::Takeover;
    let report = planted(Config::restart(root, Cell::Outage), Plant::DroppedRerun, 0);
    // The rule's clauses share one text, so the failure's place names the clause: a refused incarnation before the
    // heal with no next one.
    let Some(Verdict::Fail(rule, at)) = oracles::degraded(&report) else {
        panic!("the rerun rule fails");
    };
    assert_eq!(rule, oracles::RESTART_RERUN);
    assert!(at.ends_with("no next incarnation"), "{at}");
    assert!(report.hosts.rerun_dropped >= 1);
    assert_eq!(report.hosts.refused_reruns, 0);
    let lost = Config::takeover(root, Takeover::Unknown { commit: false });
    let report = planted(lost, Plant::DroppedNomination, 0);
    let Some(Verdict::Fail(rule, at)) = oracles::degraded(&report) else {
        panic!("the retake rule fails");
    };
    assert_eq!(rule, oracles::TAKEOVER_RETAKEN);
    assert_eq!(at, "no takeover after the standby wait");
    let attempts: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.shard == TAKEN)
        .map(|attempt| attempt.refused.as_deref())
        .collect();
    assert_eq!(attempts, [Some("TakeOver")]);
}

/// The takeover cells' live planted controls on the outage cell, run by the scheduled aggregate: a Report after each
/// refused takeover and a request storm inside the window each fail their rule.
pub(super) fn takeover_planted_controls_on(root: u64) {
    let texts = [
        (
            oracles::TAKEOVER_DEVICE,
            "a takeover that a store fault refused at or before its compare-and-swap logged a reservation command",
        ),
        (
            oracles::TAKEOVER_BOUND,
            "a takeover sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    use super::restarting::Takeover;
    let outage = Config::takeover(root, Takeover::Outage);
    let controls = [
        (outage, Plant::DeviceAhead, oracles::TAKEOVER_DEVICE),
        (outage, Plant::RequestStorm, oracles::TAKEOVER_BOUND),
    ];
    for (config, plant, rule) in controls {
        let report = planted(config, plant, 0);
        assert_eq!(judged(&report), Some(rule), "{plant:?}");
    }
}

#[test]
fn each_takeover_rule_fails_an_altered_report_and_each_witness_needs_its_event() {
    let texts = [
        (
            oracles::TAKEOVER_DEVICE,
            "a takeover that a store fault refused at or before its compare-and-swap logged a reservation command",
        ),
        (
            oracles::TAKEOVER_MINTED,
            "a takeover cell's shard activated a tenure that no takeover or restart of its successor returned",
        ),
        (
            oracles::TAKEOVER_UNKNOWN,
            "after a takeover compare-and-swap with an unknown reply, the successor's next incarnation neither took the lineage arm one attempt above the committed write nor waited as standby under the predecessor's record",
        ),
        (
            oracles::TAKEOVER_SWAP,
            "a takeover or the restart that followed it acquired a tenure other than one attempt above the record it read, or sent other than one write of the shard record",
        ),
        (
            oracles::TAKEOVER_LATENCY,
            "a takeover inside a store latency window started its bring-up before the rounds its requests were charged passed, or was charged other than the latency of each request it sent, or its process ran another incarnation in the latency cell",
        ),
        (
            oracles::TAKEOVER_BOUND,
            "a takeover sent more requests of a record in one incarnation than its intended operations, its store actor sent a request outside an incarnation, or an incarnation names another host than its store actor's, during its store fault or over the whole run",
        ),
        (
            oracles::TAKEOVER_HEAL_BOUND,
            "a takeover sent more requests of a record in one incarnation than its intended operations, or its store actor sent a request outside an incarnation, in the first recovery window",
        ),
        (
            oracles::TAKEOVER_UNRECOVERED,
            "the first takeover after a takeover cell's store window healed did not return a tenure",
        ),
        (
            oracles::TAKEOVER_UNJUDGED,
            "a takeover cell lacks the takeover attempts or the closed store window its judgment reads, or holds a store window over its taker that its script does not name",
        ),
    ];
    for (rule, text) in texts {
        assert_eq!(rule, text);
    }
    use super::restarting::Takeover;
    let committed = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let at = |report: &Report| {
        let incarnations = &report.degraded.restarts.incarnations;
        let at = incarnations.iter().position(|of| of.shard == TAKEN);
        at.expect("a takeover of s2")
    };
    let rule = |report: &Report, alter: &dyn Fn(&mut Report, usize)| {
        let mut altered = report.clone();
        let first = at(report);
        alter(&mut altered, first);
        judged(&altered)
    };
    assert_eq!(judged(&committed), None);
    // A second row of `u64::MAX` writes under the key of the takeover's compare-and-swap: the takeover witnesses,
    // which the host rules build ahead of the ceiling, read a sum past `u64` as no write of the record, and the
    // run's count failure stands.
    let mut vast = committed.clone();
    let taken = &mut vast.degraded.restarts.incarnations[at(&committed)];
    let swap = taken
        .sent
        .iter()
        .find(|(key, sent)| matches!(key, Key::Shard(_)) && sent.writes == 1);
    let key = swap.expect("the compare-and-swap's row").0;
    let more = crate::storage::store::sim::Sent {
        writes: u64::MAX,
        ..Default::default()
    };
    taken.sent.push((key, more));
    assert_eq!(hosts::expected(&vast).rule(), Some(oracles::UNCOUNTED));
    assert_eq!(
        rule(&committed, &|r, at| r.degraded.restarts.incarnations[at]
            .commands
            .push("lineage")),
        Some(oracles::TAKEOVER_DEVICE)
    );
    assert_eq!(
        rule(&committed, &|r, at| r.degraded.restarts.incarnations
            [at + 1]
            .to += 1),
        Some(oracles::TAKEOVER_SWAP)
    );
    assert_eq!(
        rule(&committed, &|r, _| {
            let last = r.evidence.activations.len() - 1;
            r.evidence.activations[last].1.a += 2;
        }),
        Some(oracles::TAKEOVER_MINTED)
    );
    assert_eq!(
        rule(&committed, &|r, at| r.degraded.restarts.incarnations
            [at + 1]
            .from += 1),
        Some(oracles::TAKEOVER_UNKNOWN)
    );
    assert_eq!(
        rule(&committed, &|r, _| r
            .degraded
            .restarts
            .incarnations
            .retain(|of| of.shard != TAKEN)),
        Some(oracles::TAKEOVER_UNJUDGED)
    );
    assert_eq!(
        rule(&committed, &|r, at| r.degraded.restarts.incarnations
            [at + 1]
            .sent[0]
            .1
            .reads += 9),
        Some(oracles::TAKEOVER_BOUND)
    );
    let outage = passing(&Config::takeover(1, Takeover::Outage));
    assert_eq!(judged(&outage), None);
    let mut overstopped = outage.clone();
    let (stopped, key) = stopped_at(&outage);
    stop_more(&mut overstopped, stopped, key);
    assert_eq!(judged(&overstopped), Some(oracles::TAKEOVER_BOUND));
    assert_eq!(
        rule(&outage, &|r, _| {
            let last = r.degraded.restarts.incarnations.last_mut();
            last.expect("a takeover").ending = Ending::Unopened;
            r.evidence.activations.retain(|(of, ..)| of.get() != TAKEN);
            let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
            let boot = (
                Tenure { g: 3, a: 10 },
                crate::failover::records::Host::new(1001),
            );
            r.evidence
                .activations
                .push((shard, boot.0, boot.1.expect("H0"), BringUp::Served));
        }),
        Some(oracles::TAKEOVER_UNRECOVERED)
    );
    assert_eq!(
        rule(&outage, &|r, at| r.degraded.restarts.incarnations[at]
            .sent[0]
            .1
            .reads += 1),
        Some(oracles::TAKEOVER_BOUND)
    );
    assert_eq!(
        rule(&outage, &|r, _| {
            let last = r
                .degraded
                .restarts
                .incarnations
                .last_mut()
                .expect("a takeover");
            last.sent[0].1.reads += 9;
        }),
        Some(oracles::TAKEOVER_HEAL_BOUND)
    );
    assert_eq!(
        rule(&outage, &|r, _| {
            let window = &mut r.degraded.windows[0];
            let super::faults::Close::Healed { round, counts, .. } = window.close.clone() else {
                unreachable!("a healed window");
            };
            window.close = super::faults::Close::Ended { round, counts };
        }),
        Some(oracles::TAKEOVER_UNRECOVERED)
    );
    let latency = passing(&Config::takeover(1, Takeover::Latency));
    assert_eq!(
        rule(&latency, &|r, at| {
            if let Ending::Tenure { deferred, .. } =
                &mut r.degraded.restarts.incarnations[at].ending
            {
                *deferred = 0;
            }
        }),
        Some(oracles::TAKEOVER_LATENCY)
    );
    // The latency cell's taker process runs its one takeover: a second incarnation that waits as standby and sends
    // nothing is another history than the cell's.
    assert_eq!(
        rule(&latency, &|r, at| {
            let mut waiting = r.degraded.restarts.incarnations[at].clone();
            (waiting.round, waiting.ending) = (waiting.round + 1, Ending::Waits);
            (waiting.sent, waiting.commands) = (Vec::new(), Vec::new());
            r.degraded.restarts.incarnations.push(waiting);
        }),
        Some(oracles::TAKEOVER_LATENCY)
    );
    let mut silent = committed.clone();
    let first = at(&silent);
    silent.degraded.restarts.incarnations[first].ending = Ending::Waits;
    let witnesses = oracles::takeover_witnesses(&silent, Takeover::Unknown { commit: true });
    assert!(witnesses.contains(&(false, hosts::UNKNOWN_TAKEOVER_CAS)));
    let mut stopped = outage.clone();
    for of in &mut stopped.degraded.restarts.incarnations {
        of.sent.iter_mut().for_each(|(_, sent)| sent.stopped = 0);
    }
    let witnesses = oracles::takeover_witnesses(&stopped, Takeover::Outage);
    assert!(witnesses.contains(&(false, hosts::TAKEOVER_REFUSED)));
    let mut quiet = outage.clone();
    let super::faults::Close::Healed { counts, after, .. } = &mut quiet.degraded.windows[0].close
    else {
        unreachable!("a healed window");
    };
    *after = Some(counts.clone());
    let witnesses = oracles::takeover_witnesses(&quiet, Takeover::Outage);
    assert!(witnesses.contains(&(false, hosts::FIRST_TAKEOVER_REQUEST)));
    for (report, cell) in [
        (&outage, Takeover::Outage),
        (&latency, Takeover::Latency),
        (&committed, Takeover::Unknown { commit: true }),
    ] {
        let witnesses = oracles::takeover_witnesses(report, cell);
        assert!(
            witnesses.iter().all(|(reached, _)| *reached),
            "{witnesses:?}"
        );
    }
}

#[test]
fn each_takeover_cell_has_its_own_identity_and_name() {
    use super::restarting::Takeover;
    use std::collections::BTreeSet;
    let identities: BTreeSet<String> = (Takeover::ALL.iter())
        .map(|&cell| Config::takeover(1, cell).identity())
        .collect();
    let names: BTreeSet<&str> = Takeover::ALL.iter().map(|cell| cell.name()).collect();
    assert_eq!(
        (identities.len(), names.len()),
        (Takeover::ALL.len(), Takeover::ALL.len())
    );
}

/// Each clause of a restart rule fails alone on a legal report altered to break it, beside the clauses
/// `each_restart_rule_fails_an_altered_report_and_each_witness_needs_its_event` alters: a serving restart that wrote
/// its shard record twice or not at all fails the bump rule; a charge other than the latency of each request, with
/// the bring-up waiting the whole charge, fails the latency rule; a second Report of a restart whose bump's reply was
/// unknown fails the device rule and its second write of the shard record fails the bump rule; one more volume-record
/// read and one more shard-record read of the restart that serves, its read of another shard's record or of another
/// shard's volume record, a read of the coverage page behind the key at the record's page count, a write of that key,
/// a read of it past the rounds of a fence, and a request of the restart's actor
/// outside every incarnation each fail the bound of their span; and one read more than the two of a role read
/// that a regressed read ended fails the bound of the cell with no store window. That cell's bound reads the actor's
/// whole-run counts: an incarnation logged with no request, one more request of the actor than its incarnations
/// logged and a log with no counts each fail it, and one more read of a coverage page below the record's page count,
/// logged and counted, passes. Under a kill arm an incarnation before the regressed read that acquired a tenure
/// whose bring-up opened no session, or that the fleet dropped, fails the kill rule. In the outage cell such a tenure
/// fails the bump rule with no shard-record write, with the record at another attempt count at the restart's return,
/// and with no returned tenure or one that names another attempt, as a served tenure does with either of the last
/// two; the serving restart's volume-record reads logged in two rows of the one key fail the bound of their span;
/// and the judgment reads the faulted cell's shard through its owner's incarnations: with another shard's
/// incarnation logged first a minted activation of s3 still fails the minted rule, and a log with no incarnation of
/// s3 fails the unjudged rule. A first activation of s3 at another attempt than its boot tenure's fails the minted
/// rule, and a restart logged with one page more than the shard record it read holds, with a read of the page at
/// that record's count, fails the bound of its span. The unknown bump's witnesses read unreached when the
/// incarnation with the unknown ending sent no write. Each witness reads unreached by its name when its event is
/// removed: the unknown bump,
/// the later restart one attempt above it, the bring-up that waited exactly its charge, the restart's request in the
/// first recovery window, and the closed first recovery window.
#[test]
fn each_restart_clause_fails_alone_and_each_restart_witness_reads_unreached_without_its_event() {
    let actor = owner_actor(hosts::FAULTED);
    let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
    let record = Key::Shard(shard);
    let altered = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        report
    };
    let outage = passing(&Config::restart(1, Cell::Outage));
    let volume = Key::Volume(outage.shards[hosts::FAULTED].placement.volume);
    let last = incarnations(&outage).len() - 1;
    let writes = |delta: i64| {
        move |r: &mut Report| {
            let sent = &mut r.degraded.restarts.incarnations[last].sent;
            let (_, sent) = sent
                .iter_mut()
                .find(|(key, _)| *key == record)
                .expect("the bump");
            sent.writes = sent.writes.checked_add_signed(delta).expect("a count");
        }
    };
    for delta in [1, -1] {
        let rule = judged(&altered(&outage, &writes(delta)));
        assert_eq!(rule, Some(oracles::RESTART_BUMP), "{delta}");
    }
    let over = altered(&outage, &|r| send_more(r, last, volume, (1, 0)));
    assert_eq!(judged(&over), Some(oracles::RESTART_HEAL_BOUND));
    // The restart that serves reads its shard record twice, so a third read is one past its intended operations.
    let reread = altered(&outage, &|r| send_more(r, last, record, (1, 0)));
    assert_eq!(judged(&reread), Some(oracles::RESTART_HEAL_BOUND));
    let other = (outage.shards.iter())
        .find(|of| of.placement.shard != shard)
        .expect("another shard");
    for key in [
        Key::Volume(other.placement.volume),
        Key::Shard(other.placement.shard),
    ] {
        let foreign = altered(&outage, &|r| send_more(r, last, key, (1, 0)));
        assert_eq!(
            judged(&foreign),
            Some(oracles::RESTART_HEAL_BOUND),
            "{key:?}"
        );
    }
    let pages = incarnations(&outage)[last].pages;
    // The fence reads the key at the page count behind its last page write and never writes it: once where the
    // store answers, and at the fleet's store, which has no clock, at most `FENCE_ROUNDS` times. So a write of that
    // key, a read of it past those rounds and a read of the key behind it are each past the bound, and the reads up
    // to those rounds are inside it.
    let rounds = crate::failover::restart::FENCE_ROUNDS as u64;
    let at_the_count = Key::Page(shard, pages);
    let past = altered(&outage, &|r| {
        send_more(r, last, Key::Page(shard, pages + 1), (1, 0))
    });
    assert_eq!(judged(&past), Some(oracles::RESTART_HEAL_BOUND));
    let written = altered(&outage, &|r| send_more(r, last, at_the_count, (0, 1)));
    assert_eq!(judged(&written), Some(oracles::RESTART_HEAL_BOUND));
    let again = altered(&outage, &|r| send_more(r, last, at_the_count, (rounds, 0)));
    assert_eq!(judged(&again), Some(oracles::RESTART_HEAL_BOUND));
    let retried = altered(&outage, &|r| {
        send_more(r, last, at_the_count, (rounds - 1, 0))
    });
    assert_eq!(judged(&retried), None);
    let inside = altered(&outage, &|r| {
        send_more(r, last, Key::Page(shard, pages - 1), (1, 0))
    });
    assert_eq!(judged(&inside), None);
    // The serving restart's volume-record reads, logged in two rows of the one key, are within the bound row by row
    // and twice the intended reads together.
    let twice = altered(&outage, &|r| {
        send_more(r, last, volume, (4, 0));
        let sent = &mut r.degraded.restarts.incarnations[last].sent;
        let row = sent.iter_mut().find(|(key, _)| *key == volume);
        row.expect("the volume-record reads").1.reads -= 4;
        let reads = crate::storage::store::sim::Sent {
            reads: 4,
            ..Default::default()
        };
        sent.push((volume, reads));
    });
    assert_eq!(judged(&twice), Some(oracles::RESTART_HEAL_BOUND));
    // The verdict judges the faulted cell's shard through its owner's incarnations, whatever the log holds first.
    let foreign = altered(&outage, &|r| {
        let mut other = r.degraded.restarts.incarnations[0].clone();
        (other.shard, other.actor) = (1, owner_actor(0));
        (other.sent, other.ending) = (Vec::new(), Ending::Waits);
        r.degraded.restarts.incarnations.insert(0, other);
        let served = r.evidence.activations.len() - 1;
        r.evidence.activations[served].1.a += 2;
    });
    assert_eq!(judged(&foreign), Some(oracles::RESTART_MINTED));
    let elsewhere = altered(&outage, &|r| {
        let restarts = r.degraded.restarts.incarnations.iter_mut();
        restarts.for_each(|of| of.shard = 1);
    });
    assert_eq!(judged(&elsewhere), Some(oracles::RESTART_UNJUDGED));
    // The serving restart logged under another host is no restart of the faulted cell's owner.
    let rehosted = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].host += 1
    });
    assert_eq!(judged(&rehosted), Some(oracles::RESTART_MINTED));
    // A tenure whose bring-up opened no session, and one the fleet dropped, are held to the bump rule as a served
    // one is: one write of the shard record, the record one attempt above, and a returned tenure that names it.
    for acquired in [Ending::Unopened, Ending::Discarded] {
        let unwritten = altered(&outage, &|r| {
            r.degraded.restarts.incarnations[0].ending = acquired.clone()
        });
        assert_eq!(judged(&unwritten), Some(oracles::RESTART_BUMP));
        let unserved = |alter: &dyn Fn(&mut Incarnation)| {
            let report = altered(&outage, &|r| {
                let of = &mut r.degraded.restarts.incarnations[last];
                of.ending = acquired.clone();
                alter(of);
            });
            judged(&report)
        };
        // The serving restart's evidence passes the bump rule under either ending; its activation then has no
        // incarnation that opened a session under it.
        assert_eq!(unserved(&|_| {}), Some(oracles::RESTART_MINTED));
        assert_eq!(unserved(&|of| of.to += 1), Some(oracles::RESTART_BUMP));
        assert_eq!(unserved(&|of| of.to -= 1), Some(oracles::RESTART_BUMP));
        assert_eq!(
            unserved(&|of| of.returned = None),
            Some(oracles::RESTART_BUMP)
        );
        let misnamed = |of: &mut Incarnation| {
            let returned = of.returned.as_mut().expect("the returned tenure's target");
            returned.attempts += 1;
        };
        assert_eq!(unserved(&misnamed), Some(oracles::RESTART_BUMP));
    }
    let stored = altered(&outage, &|r| r.degraded.restarts.incarnations[last].to += 1);
    assert_eq!(judged(&stored), Some(oracles::RESTART_BUMP));
    let unreturned = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].returned = None
    });
    assert_eq!(judged(&unreturned), Some(oracles::RESTART_BUMP));
    // The first activation of the shard is its boot tenure, the tenure of the record the first restart read: a
    // first row at another attempt is an activation no restart returned.
    let unbooted = altered(&outage, &|r| {
        let mut rows = r.evidence.activations.iter_mut();
        let boot = rows.find(|(of, ..)| *of == shard);
        boot.expect("the boot tenure").1.a += 2;
    });
    assert_eq!(judged(&unbooted), Some(oracles::RESTART_MINTED));
    // The page bound is the page count of the shard record the restart read: a restart logged with one page more,
    // and a read of the page at the record's count, fails the bound of its span.
    let repaged = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].pages += 1;
        send_more(r, last, Key::Page(shard, pages), (1, 0));
    });
    assert_eq!(judged(&repaged), Some(oracles::RESTART_HEAL_BOUND));
    // A role read the outage refused is its one stopped read of the volume record: the same request logged and
    // counted on the shard record is past the role read's footprint.
    let rekeyed = altered(&outage, &|r| {
        let row = &mut r.degraded.restarts.incarnations[0].sent[0];
        assert_eq!(row.0, volume);
        row.0 = record;
        let moved = row.1;
        let mut snapshots = vec![&mut r.degraded.restarts.totals];
        let mut counts = Vec::new();
        if let super::faults::Close::Healed {
            counts: at, after, ..
        } = &mut r.degraded.windows[0].close
        {
            counts.extend([Some(at), after.as_mut()].into_iter().flatten());
        }
        for count in counts {
            let from = count.get_mut(&(actor, volume)).expect("the volume reads");
            (from.reads, from.stopped) = (from.reads - moved.reads, from.stopped - moved.stopped);
            let to = count.entry((actor, record)).or_default();
            (to.reads, to.stopped) = (to.reads + moved.reads, to.stopped + moved.stopped);
        }
        for totals in snapshots.drain(..) {
            let from = totals.iter_mut().find(|(at, _)| *at == (actor, volume));
            let from = &mut from.expect("the volume reads").1;
            (from.reads, from.stopped) = (from.reads - moved.reads, from.stopped - moved.stopped);
            let to = totals.iter_mut().find(|(at, _)| *at == (actor, record));
            let to = &mut to.expect("the shard-record requests").1;
            (to.reads, to.stopped) = (to.reads + moved.reads, to.stopped + moved.stopped);
        }
    });
    assert_eq!(judged(&rekeyed), Some(oracles::RESTART_BOUND));
    // The returned tenure's whole target is the record the restart read, one attempt above, under its own host.
    let other = outage.shards[0].owner;
    assert_ne!(other, outage.shards[hosts::FAULTED].owner);
    let retargeted = altered(&outage, &|r| {
        let returned = r.degraded.restarts.incarnations[last].returned.as_mut();
        returned.expect("the returned tenure's target").owner = other;
    });
    assert_eq!(judged(&retargeted), Some(oracles::RESTART_BUMP));
    let regenerated = altered(&outage, &|r| {
        let returned = r.degraded.restarts.incarnations[last].returned.as_mut();
        let returned = returned.expect("the returned tenure's target");
        let next = crate::net::ownership::ShardGeneration::new(returned.generation.get() + 1);
        returned.generation = next.expect("a generation");
    });
    assert_eq!(judged(&regenerated), Some(oracles::RESTART_BUMP));
    // The volume record a restart reads is its shard record's active volume: a restart logged under another shard's
    // volume, with its volume-record reads logged and counted there, fails the bound of its span.
    let elsewhere = Key::Volume(outage.shards[0].placement.volume);
    let moved = altered(&outage, &|r| {
        let of = &mut r.degraded.restarts.incarnations[last];
        of.volume = r.shards[0].placement.volume;
        let row = of.sent.iter_mut().find(|(key, _)| *key == volume);
        let row = row.expect("the volume-record reads");
        row.0 = elsewhere;
        let reads = row.1;
        if let super::faults::Close::Healed { after, .. } = &mut r.degraded.windows[0].close {
            let after = after.as_mut().expect("a closed first recovery window");
            let from = after.get_mut(&(actor, volume)).expect("the volume reads");
            from.reads -= reads.reads;
            after.entry((actor, elsewhere)).or_default().reads += reads.reads;
        }
        total(r, actor, volume).reads -= reads.reads;
        total(r, actor, elsewhere).reads += reads.reads;
    });
    assert_eq!(judged(&moved), Some(oracles::RESTART_HEAL_BOUND));
    // Every other shard's one activation is its boot tenure on its owner's host: a row at another attempt, with a
    // record that would authorize it, is a changed tenure.
    let changed = altered(&outage, &|r| {
        let other = r.shards[0].placement.shard;
        let mut rows = r.evidence.activations.iter_mut();
        let row = rows.find(|(of, ..)| *of == other).expect("the boot tenure");
        row.1.a += 2;
        let histories = r.evidence.histories.iter_mut();
        for (_, records) in histories.filter(|(of, _)| *of == other) {
            let mut next = *records.last().expect("a record");
            next.attempts += 1;
            records.push(next);
        }
    });
    assert_eq!(judged(&changed), Some(oracles::RESTART_OTHERS));
    // A takeover by the owner's process is no restart of the cell: its tenure has no restart that returned it.
    let taken = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].takeover = true
    });
    assert_eq!(judged(&taken), Some(oracles::RESTART_MINTED));
    let outside = altered(&outage, &|r| stray(r, actor, record, false));
    assert_eq!(judged(&outside), Some(oracles::RESTART_BOUND));
    let late = altered(&outage, &|r| stray(r, actor, record, true));
    assert_eq!(judged(&late), Some(oracles::RESTART_HEAL_BOUND));
    let witnessed = |report: &Report, cell: Cell, witness: &'static str| {
        let witnesses = oracles::restart_witnesses(report, cell);
        assert!(
            witnesses.iter().any(|(_, name)| *name == witness),
            "{witness}"
        );
        witnesses.contains(&(true, witness))
    };
    let unclosed = |r: &mut Report| {
        if let super::faults::Close::Healed { after, .. } = &mut r.degraded.windows[0].close {
            *after = None;
        }
    };
    assert!(witnessed(&outage, Cell::Outage, oracles::FAULT_HEALED));
    // The refused role read's witness needs an incarnation that sent its stopped read of the volume record.
    assert!(witnessed(&outage, Cell::Outage, hosts::RESTART_REFUSED));
    let silent = altered(&outage, &|r| {
        let refused = r.degraded.restarts.incarnations.iter_mut();
        refused
            .filter(|of| served(of).is_none())
            .for_each(|of| of.sent.clear());
    });
    assert!(!witnessed(&silent, Cell::Outage, hosts::RESTART_REFUSED));
    // The outage refuses every restart inside it: one of them logged and counted with no request leaves the
    // witness unreached, whatever the others sent.
    let second = own_at(&outage)[1];
    assert!(served(&incarnations(&outage)[second]).is_none());
    let quiet = altered(&outage, &|r| drop_reads(r, second));
    assert_eq!(judged(&quiet), None);
    assert!(!witnessed(&quiet, Cell::Outage, hosts::RESTART_REFUSED));
    // A restart logged as refused with no check, its stopped read kept, is followed by an incarnation that no failed
    // record read caused, so the rerun rule fails the report as well. Logged as a wait it would fail the request
    // bound first: an incarnation that waited holds no stopped read.
    let waiting = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[second].ending = Ending::Refused {
            check: None,
            store: None,
            held: None,
        }
    });
    assert_eq!(judged(&waiting), Some(oracles::RESTART_RERUN));
    assert!(!witnessed(&waiting, Cell::Outage, hosts::RESTART_REFUSED));
    // The fleet reruns a refused restart a round later for the whole outage: a report that keeps the first refused
    // restart alone, with the others out of the log and of the counts, leaves the witness unreached.
    let inside: Vec<usize> = (own_at(&outage).into_iter())
        .filter(|&at| served(&incarnations(&outage)[at]).is_none())
        .collect();
    // The restart after the heal then runs many rounds after the one refused restart, so the rerun rule fails the
    // report as well.
    let once = altered(&outage, &|r| keep_first(r, &inside));
    assert_eq!(judged(&once), Some(oracles::RESTART_RERUN));
    assert!(!witnessed(&once, Cell::Outage, hosts::RESTART_REFUSED));
    // The reruns are a round apart: the same restarts all logged in the first one's round leave the witness
    // unreached.
    let bunched = altered(&outage, &|r| {
        let round = r.degraded.restarts.incarnations[inside[0]].round;
        for &at in &inside {
            r.degraded.restarts.incarnations[at].round = round;
        }
    });
    // No rerun then runs one round after the restart before it, so the rerun rule fails the report as well.
    assert_eq!(judged(&bunched), Some(oracles::RESTART_RERUN));
    assert!(!witnessed(&bunched, Cell::Outage, hosts::RESTART_REFUSED));
    // The restart judged after the heal is the first by round: a refused restart with no request in the heal's round,
    // logged after the serving one, whose rerun one round later serves, recovered nothing. The fleet counted that
    // rerun, so the rerun rule holds and the recovery rule judges the report.
    let healed = outage.degraded.windows[0].healed().expect("a heal");
    let first_after = altered(&outage, &|r| {
        let log = &mut r.degraded.restarts;
        let serving = log.incarnations.len() - 1;
        assert_eq!(log.incarnations[serving].round, healed);
        let mut refused = log.incarnations[inside[0]].clone();
        refused.round = healed;
        refused.sent.clear();
        log.incarnations[serving].round = healed + 1;
        log.incarnations.push(refused);
        r.hosts.refused_reruns += 1;
    });
    assert_eq!(judged(&first_after), Some(oracles::RESTART_UNRECOVERED));
    // A restart that acquired a tenure read its volume record and its shard record before its one write.
    let unread = altered(&outage, &|r| drop_reads(r, last));
    assert_eq!(judged(&unread), Some(oracles::RESTART_BUMP));
    // The restart after the heal recovers the shard when the shard activated the tenure it returned.
    let unactivated = altered(&outage, &|r| {
        let rows = &mut r.evidence.activations;
        let at = rows.iter().rposition(|(of, ..)| *of == shard);
        rows.remove(at.expect("the restart's activation"));
    });
    assert_eq!(judged(&unactivated), Some(oracles::RESTART_UNRECOVERED));
    assert!(!witnessed(
        &unactivated,
        Cell::Outage,
        hosts::RESTART_AFTER_HEAL
    ));
    // The request in the first recovery window is the first restart's after the heal: with that restart past the
    // window, a takeover logged for the owner's process inside the window is no witness.
    assert!(witnessed(
        &outage,
        Cell::Outage,
        hosts::FIRST_RESTART_REQUEST
    ));
    // The takeover `delay` logs for H3's process in the restart's old round is an incarnation of the restarting
    // process for s3, and every such incarnation is a restart, so the rerun rule fails the report at that clause.
    let delayed = altered(&outage, &|r| delay(r, last));
    assert!(rerun_place(&delayed).ends_with("ran as a takeover"));
    assert!(!witnessed(
        &delayed,
        Cell::Outage,
        hosts::FIRST_RESTART_REQUEST
    ));
    // An incarnation past the first recovery window holds the bound as one inside a span does: a standby wait
    // logged there with nine reads of the shard record, counted in the whole-run counts, is over its two.
    let past = altered(&outage, &|r| wait_later(r, last, record));
    assert_eq!(judged(&past), Some(oracles::RESTART_BOUND));
    // A restart that serves logged its arm's whole command sequence: with no reservation command, or with no
    // Report #2, its tenure is none a restart returned.
    let silent = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].commands.clear()
    });
    assert_eq!(judged(&silent), Some(oracles::RESTART_MINTED));
    let partial = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].commands.pop();
    });
    assert_eq!(judged(&partial), Some(oracles::RESTART_MINTED));
    // A restart that serves sent its arm's record reads whole: with one read of its volume record fewer, in its log
    // and in the counts, its tenure is none a restart returned.
    let short = altered(&outage, &|r| send_fewer(r, last, volume));
    assert_eq!(judged(&short), Some(oracles::RESTART_MINTED));
    // A restart's bound is its own arm's: the serving restart preempts its own key, so a lineage preempt in its
    // command log leaves its shard-record reads bounded at two.
    let relined = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last]
            .commands
            .push("lineage");
        send_more(r, last, record, (3, 0));
    });
    assert_eq!(judged(&relined), Some(oracles::RESTART_HEAL_BOUND));
    assert!(!witnessed(
        &altered(&outage, &unclosed),
        Cell::Outage,
        oracles::FAULT_HEALED
    ));

    let latency = passing(&Config::restart(1, Cell::Latency));
    let charge = |charge: u64, wait: u64| {
        move |r: &mut Report| {
            let ending = &mut r.degraded.restarts.incarnations[0].ending;
            if let Ending::Tenure {
                charged, deferred, ..
            } = ending
            {
                (*charged, *deferred) = (*charged + charge, *deferred + wait);
            }
        }
    };
    assert_eq!(
        judged(&altered(&latency, &charge(1, 1))),
        Some(oracles::RESTART_LATENCY)
    );
    let waited = altered(&latency, &charge(0, 1));
    assert_eq!(judged(&waited), None);
    assert_eq!(unrun(&waited), Some(hosts::RESTART_DEFERRED));
    assert_eq!(unrun(&latency), None);
    // The deferred bring-up is one of a tenure the shard activated.
    let unactivated = altered(&latency, &|r| {
        let rows = &mut r.evidence.activations;
        let at = rows.iter().rposition(|(of, ..)| *of == shard);
        rows.remove(at.expect("the restart's activation"));
    });
    assert_eq!(judged(&unactivated), None);
    assert!(!witnessed(
        &unactivated,
        Cell::Latency,
        hosts::RESTART_DEFERRED
    ));
    // The deferred bring-up is of a restart inside the latency window: the same restart logged past the window and
    // its first recovery window, with its requests out of the window's counts, is no witness.
    let later = altered(&latency, &|r| {
        let round = r.degraded.windows[0].healed().expect("a heal") + 8;
        move_past(r, 0, round)
    });
    assert_eq!(judged(&later), None);
    assert!(!witnessed(&later, Cell::Latency, hosts::RESTART_DEFERRED));
    // The cell's window is the fault its script names: a window of an outage, or of another latency, is another
    // run's.
    use super::faults::Action;
    for action in [Action::Outage, Action::Latency(1)] {
        let other = altered(&latency, &|r| r.degraded.windows[0].action = action.clone());
        assert_eq!(judged(&other), Some(oracles::RESTART_UNJUDGED));
    }
    // The cell's script fires one window over the owner actor: a second one, of an outage or of the cell's own
    // fault, is another run's.
    for action in [Action::Outage, Action::Latency(LATENCY_ROUNDS)] {
        let twice = altered(&latency, &|r| {
            let mut second = r.degraded.windows[0].clone();
            second.action = action.clone();
            r.degraded.windows.push(second);
        });
        assert_eq!(judged(&twice), Some(oracles::RESTART_UNJUDGED));
    }

    let cell = Cell::Unknown { commit: true };
    let unknown = passing(&Config::restart(1, cell));
    let [bumped, rebumped] = own_at(&unknown)[..] else {
        panic!("two restarts: {:?}", restarts(&unknown));
    };
    let (first, second) = (
        &incarnations(&unknown)[bumped],
        &incarnations(&unknown)[rebumped],
    );
    assert!(first.ending.unknown_bump() && served(second).is_some());
    let reported = altered(&unknown, &|r| {
        r.degraded.restarts.incarnations[bumped]
            .commands
            .push("report")
    });
    assert_eq!(judged(&reported), Some(oracles::RESTART_DEVICE));
    // A restart that ended at its bump sent one write of the shard record: a second one fails the bump rule.
    let rewritten = altered(&unknown, &|r| send_more(r, bumped, record, (0, 1)));
    assert_eq!(judged(&rewritten), Some(oracles::RESTART_BUMP));
    for witness in [
        hosts::RESTART_REFUSED,
        hosts::RESTART_REBUMPED,
        hosts::FIRST_RESTART_REQUEST,
        hosts::RESTART_AFTER_HEAL,
        oracles::FAULT_HEALED,
    ] {
        assert!(witnessed(&unknown, cell, witness), "{witness}");
    }
    let waits = |at: usize| {
        move |r: &mut Report| r.degraded.restarts.incarnations[at].ending = Ending::Waits
    };
    assert!(!witnessed(
        &altered(&unknown, &waits(bumped)),
        cell,
        hosts::RESTART_REFUSED
    ));
    assert!(!witnessed(
        &altered(&unknown, &waits(rebumped)),
        cell,
        hosts::RESTART_REBUMPED
    ));
    // Every restart that ends at an unknown bump sent that bump after its Report #1: a second one inside the window
    // with its record reads and no write, counted in the span and the whole run, leaves the witness unreached, and
    // so does the real one logged with no Report.
    let unbumped = altered(&unknown, &|r| {
        let log = &mut r.degraded.restarts;
        let mut second = log.incarnations[bumped].clone();
        second.round += 1;
        second.to = second.from;
        second.sent.clear();
        log.incarnations.insert(bumped + 1, second);
        send_more(r, bumped + 1, volume, (3, 0));
        send_more(r, bumped + 1, record, (2, 0));
    });
    assert_eq!(judged(&unbumped), Some(oracles::RESTART_BUMP));
    assert!(!witnessed(&unbumped, cell, hosts::RESTART_REFUSED));
    let unreported = altered(&unknown, &|r| {
        r.degraded.restarts.incarnations[bumped].commands.clear()
    });
    assert_eq!(judged(&unreported), Some(oracles::RESTART_DEVICE));
    assert!(!witnessed(&unreported, cell, hosts::RESTART_REFUSED));
    // A restart that ended at its bump reached it, whatever store class its ending names: one logged inside the
    // window with an unavailable bump, no request and no command fails the bump rule.
    let unreached = altered(&unknown, &|r| {
        let log = &mut r.degraded.restarts;
        let mut second = log.incarnations[bumped].clone();
        second.round += 1;
        second.to = second.from;
        second.sent.clear();
        second.commands.clear();
        second.ending = Ending::Refused {
            check: Some(RecoveryCheck::Bump),
            store: Some(StoreClass::Unavailable),
            held: None,
        };
        log.incarnations.insert(bumped + 1, second);
    });
    assert_eq!(judged(&unreached), Some(oracles::RESTART_BUMP));
    // The unknown bump is the incarnation that sent it: with the real restart logged as a wait and an incarnation
    // with the unknown ending and no request in its place, no witness of the unknown bump is reached.
    let unsent = altered(&unknown, &|r| {
        let mut empty = r.degraded.restarts.incarnations[bumped].clone();
        empty.sent.clear();
        r.degraded.restarts.incarnations[bumped].ending = Ending::Waits;
        r.degraded.restarts.incarnations.insert(bumped + 1, empty);
    });
    assert!(!witnessed(&unsent, cell, hosts::RESTART_REFUSED));
    assert!(!witnessed(&unsent, cell, hosts::RESTART_REBUMPED));
    let unbumped = altered(&unknown, &|r| {
        r.degraded.restarts.incarnations[rebumped].from -= 1
    });
    assert!(!witnessed(&unbumped, cell, hosts::RESTART_REBUMPED));
    let quiet = altered(&unknown, &|r| {
        if let super::faults::Close::Healed { counts, after, .. } = &mut r.degraded.windows[0].close
        {
            *after = Some(counts.clone());
        }
    });
    assert!(!witnessed(&quiet, cell, hosts::FIRST_RESTART_REQUEST));

    let stale =
        run_shared(&Config::restart(1, Cell::StaleCurrentRead)).expect("a run inside the limits");
    let regressed = Ending::Unread {
        store: StoreClass::Regression,
    };
    let at = incarnations(&stale)
        .iter()
        .position(|of| of.ending == regressed);
    let at = at.expect("the regressed read");
    assert_eq!(
        records_sent(&stale, &incarnations(&stale)[at]),
        [(1, 0), (1, 0)]
    );
    let reread = altered(&stale, &|r| send_more(r, at, volume, (1, 0)));
    assert_eq!(judged(&reread), Some(oracles::RESTART_BOUND));
    // The cell has no store window, so its bound reads the actor's whole-run counts.
    assert!(stale.degraded.windows.is_empty());
    let unlogged = altered(&stale, &|r| {
        r.degraded.restarts.incarnations[at].sent.clear()
    });
    assert_eq!(judged(&unlogged), Some(oracles::RESTART_BOUND));
    assert!(witnessed(
        &stale,
        Cell::StaleCurrentRead,
        hosts::RESTART_REGRESSED
    ));
    assert!(!witnessed(
        &unlogged,
        Cell::StaleCurrentRead,
        hosts::RESTART_REGRESSED
    ));
    // A role read that a regressed read ended sent both role reads: with its volume-record read out of the
    // incarnation and of the whole-run counts, the witness reads unreached.
    let half = altered(&stale, &|r| {
        let of = &mut r.degraded.restarts.incarnations[at];
        let read = Key::Volume(of.volume);
        let row = of.sent.iter().position(|(key, _)| *key == read);
        let (_, sent) = of.sent.remove(row.expect("the volume-record read"));
        total(r, actor, read).reads -= sent.reads;
    });
    assert_eq!(judged(&half), None);
    assert!(!witnessed(
        &half,
        Cell::StaleCurrentRead,
        hosts::RESTART_REGRESSED
    ));
    let strayed = altered(&stale, &|r| total(r, actor, record).reads += 1);
    assert_eq!(judged(&strayed), Some(oracles::RESTART_BOUND));
    // The cell's script fires no store window: a report that holds one over the owner actor, the outage cell's, is
    // another run's.
    let windowed = altered(&stale, &|r| {
        r.degraded.windows.push(outage.degraded.windows[0].clone())
    });
    assert_eq!(judged(&windowed), Some(oracles::RESTART_UNJUDGED));
    // A store window at the owner's host index reaches its owner process too: the same window scoped to H3's index
    // is as unscripted, in this cell and beside the latency cell's own window.
    let hosted = |report: &Report| {
        altered(report, &|r| {
            let mut window = outage.degraded.windows[0].clone();
            window.reach = super::faults::Reach::Listed(vec![hosts::FAULTED as u32]);
            r.degraded.windows.push(window);
        })
    };
    assert_eq!(judged(&hosted(&stale)), Some(oracles::RESTART_UNJUDGED));
    assert_eq!(judged(&hosted(&latency)), Some(oracles::RESTART_UNJUDGED));
    // The rerun that serves logged its arm's whole command sequence: with none, the shard's activation is a tenure
    // no restart returned.
    let uncommanded = altered(&stale, &|r| {
        let rerun = r.degraded.restarts.incarnations.len() - 1;
        r.degraded.restarts.incarnations[rerun].commands.clear()
    });
    assert_eq!(judged(&uncommanded), Some(oracles::RESTART_MINTED));
    let uncounted = altered(&stale, &|r| r.degraded.restarts.totals.clear());
    assert_eq!(judged(&uncounted), Some(oracles::RESTART_BOUND));
    let serving = incarnations(&stale).len() - 1;
    let paged = altered(&stale, &|r| {
        send_more(r, serving, Key::Page(shard, pages - 1), (1, 0))
    });
    assert_eq!(judged(&paged), None);
    // The whole-run counts are summed by actor and key: a second row of one key, ahead of the real one, counts.
    let recounted = altered(&stale, &|r| {
        let extra = crate::storage::store::sim::Sent {
            reads: 1,
            ..Default::default()
        };
        r.degraded
            .restarts
            .totals
            .insert(0, ((actor, record), extra));
    });
    assert_eq!(judged(&recounted), Some(oracles::RESTART_BOUND));
    let lost = run_shared(&Config::restart(1, Cell::LostWrite)).expect("a run inside the limits");
    assert_eq!(own_at(&lost)[0], 0, "the held restart");
    assert!(witnessed(&lost, Cell::LostWrite, hosts::RESTART_REGRESSED));
    let unlooped = altered(&lost, &|r| {
        r.degraded.restarts.incarnations.truncate(1);
        r.hosts.refused_reruns = 0;
        retotal(r);
    });
    assert!(!witnessed(
        &unlooped,
        Cell::LostWrite,
        hosts::RESTART_REGRESSED
    ));
    let healed = window(&lost).healed().expect("a healed window");
    let held = |alter: &dyn Fn(&mut Incarnation)| {
        altered(&lost, &|r| alter(&mut r.degraded.restarts.incarnations[0]))
    };
    let elsewhere = [
        (
            "a hold at another check",
            held(&|of| {
                let Ending::Refused { check, .. } = &mut of.ending else {
                    unreachable!("a held restart");
                };
                assert_eq!(*check, Some(RecoveryCheck::Coverage));
                *check = Some(RecoveryCheck::Preempt);
            }),
        ),
        (
            "a hold under the tenure of the record the restart read",
            held(&|of| {
                let Ending::Refused {
                    held: Some(held), ..
                } = &mut of.ending
                else {
                    unreachable!("a held restart");
                };
                held.a -= 2;
            }),
        ),
        (
            "a record one attempt above the one the restart read",
            held(&|of| of.to += 1),
        ),
        (
            "a restart at the heal's round",
            held(&|of| of.round = healed),
        ),
    ];
    for (clause, elsewhere) in &elsewhere {
        assert!(
            !witnessed(elsewhere, Cell::LostWrite, hosts::RESTART_REGRESSED),
            "{clause} leaves the witness unreached"
        );
    }
    for acquired in [Ending::Unopened, Ending::Discarded] {
        let before = altered(&stale, &|r| {
            let restarts = &mut r.degraded.restarts.incarnations;
            let mut earlier = restarts[at].clone();
            earlier.ending = acquired.clone();
            restarts.insert(at, earlier);
        });
        assert_eq!(
            judged(&before),
            Some(oracles::RESTART_KILLED),
            "{acquired:?}"
        );
        let bumped = altered(&lost, &|r| {
            r.degraded.restarts.incarnations[0].ending = acquired.clone();
        });
        assert_eq!(
            judged(&bumped),
            Some(oracles::RESTART_KILLED),
            "{acquired:?}"
        );
    }
}

/// Each clause of a takeover rule fails alone on a legal report altered to break it, beside the clauses
/// `each_takeover_rule_fails_an_altered_report_and_each_witness_needs_its_event` alters. After a compare-and-swap
/// that committed with an unknown reply, a next incarnation that runs as a takeover, one that logged no lineage
/// preempt, and one whose tenure is not one attempt above the committed write each fail the unknown rule. A window
/// cell with no store window fails the unjudged rule; a charge other than the latency of each request, with the
/// bring-up waiting the whole charge, fails the latency rule; one more volume-record read and one more shard-record
/// read of the takeover that serves, its read of another shard's record or of another shard's volume record, a
/// second request of a takeover whose one read the outage stopped, and a request of the taker's actor outside every
/// incarnation fail the bound of their span; in the committed cell, which has no store window, a refused takeover
/// logged with no request fails the unknown rule, and one more request of the taker's actor than its incarnations
/// logged fails the bound over the whole run.
/// The takeover that serves and the lineage restart hold the swap rule: the record at another attempt
/// count at the run's return, no returned tenure or one that names another attempt, and a takeover with no write of
/// the shard record each fail it. The judgment reads the taken shard through H5's own incarnations: the lineage
/// restart or the serving takeover logged under another actor or another host fails the minted rule, as does a first
/// activation of s2 at another attempt than its boot tenure's; a takeover logged with one page more than the shard
/// record it read holds, with a read of the page at that record's count, fails the bound of its span; and the
/// unknown compare-and-swap's witness reads unreached when the takeover with the unknown ending sent no write. Each
/// witness reads unreached by its name when its event is removed: the lineage restart, the takeover after the heal,
/// the bring-up that waited exactly its charge, and the closed first recovery window of the outage and latency
/// cells.
#[test]
fn each_takeover_clause_fails_alone_and_each_takeover_witness_reads_unreached_without_its_event() {
    use super::restarting::Takeover;
    let actor = owner_actor(hosts::TAKER);
    let shard = crate::net::ownership::Shard::new(TAKEN).expect("the taken shard");
    let altered = |report: &Report, alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        report
    };
    let witnessed = |report: &Report, cell: Takeover, witness: &'static str| {
        let witnesses = oracles::takeover_witnesses(report, cell);
        assert!(
            witnesses.iter().any(|(_, name)| *name == witness),
            "{witness}"
        );
        witnesses.contains(&(true, witness))
    };
    let first = |report: &Report| {
        let incarnations = report.degraded.restarts.incarnations.iter();
        let at = incarnations.clone().position(|of| of.shard == TAKEN);
        at.expect("a takeover of the taken shard")
    };
    let cell = Takeover::Unknown { commit: true };
    let committed = passing(&Config::takeover(1, cell));
    let next = first(&committed) + 1;
    let lineage = &incarnations(&committed)[next];
    assert!(!lineage.takeover && lineage.commands.contains(&"lineage"));
    let retried = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].takeover = true
    });
    assert_eq!(judged(&retried), Some(oracles::TAKEOVER_UNKNOWN));
    let plain = |r: &mut Report| {
        let commands = &mut r.degraded.restarts.incarnations[next].commands;
        commands.retain(|command| *command != "lineage");
    };
    assert_eq!(
        judged(&altered(&committed, &plain)),
        Some(oracles::TAKEOVER_UNKNOWN)
    );
    // The next incarnation and the shard's activation name one tenure, two attempts above the committed write.
    let above = altered(&committed, &|r| {
        let ending = &mut r.degraded.restarts.incarnations[next].ending;
        if let Ending::Tenure { tenure, .. } = ending {
            tenure.a += 2;
        }
        let mut activations = r.evidence.activations.iter_mut();
        let last = activations.rfind(|(of, ..)| *of == shard);
        last.expect("the lineage restart's activation").1.a += 2;
    });
    assert_eq!(judged(&above), Some(oracles::TAKEOVER_UNKNOWN));
    assert!(witnessed(&committed, cell, hosts::TAKEOVER_LINEAGE));
    assert!(!witnessed(
        &altered(&committed, &plain),
        cell,
        hosts::TAKEOVER_LINEAGE
    ));
    let waiting = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].ending = Ending::Waits;
    });
    assert!(!witnessed(&waiting, cell, hosts::TAKEOVER_LINEAGE));
    // The cell has no store window, so its bound reads the taker's whole-run counts.
    assert!(committed.degraded.windows.is_empty());
    let refused = first(&committed);
    // The takeover's unknown reply is of the compare-and-swap it sent: logged with no request, it fails the rule.
    let unlogged = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[refused].sent.clear()
    });
    assert_eq!(judged(&unlogged), Some(oracles::TAKEOVER_UNKNOWN));
    let strayed = altered(&committed, &|r| {
        total(r, actor, Key::Shard(shard)).reads += 1
    });
    assert_eq!(judged(&strayed), Some(oracles::TAKEOVER_BOUND));
    // Every takeover whose compare-and-swap's reply was unknown has its next incarnation: a second such takeover,
    // logged after the lineage restart at the record that restart left and counted in the whole-run counts, has
    // none.
    let again = altered(&committed, &|r| {
        let log = &mut r.degraded.restarts;
        let mut second = log.incarnations[refused].clone();
        let lineage = &log.incarnations[next];
        (second.round, second.from, second.to) = (lineage.round + 4, lineage.to, lineage.to);
        let sent = second.sent.clone();
        log.incarnations.push(second);
        for (key, sent) in sent {
            let sum = total(r, actor, key);
            (sum.reads, sum.writes) = (sum.reads + sent.reads, sum.writes + sent.writes);
        }
    });
    assert_eq!(judged(&again), Some(oracles::TAKEOVER_UNKNOWN));
    // An unknown reply is the reply of a compare-and-swap the takeover sent: a second such takeover logged with no
    // request, followed by a copy of the lineage restart counted in the whole-run counts, fails the rule.
    let empty = altered(&committed, &|r| {
        let log = &mut r.degraded.restarts;
        let (mut second, mut copy) = (
            log.incarnations[refused].clone(),
            log.incarnations[next].clone(),
        );
        second.sent.clear();
        (second.round, copy.round) = (copy.round + 4, copy.round + 5);
        let sent = copy.sent.clone();
        log.incarnations.extend([second, copy]);
        for (key, sent) in sent {
            let sum = total(r, actor, key);
            (sum.reads, sum.writes) = (sum.reads + sent.reads, sum.writes + sent.writes);
        }
    });
    assert_eq!(judged(&empty), Some(oracles::TAKEOVER_UNKNOWN));

    // The judgment reads the incarnations in the order they ran: the lineage restart logged a round before the
    // takeover ran first, so the shard's boot tenure is read at the record that restart read and is none the shard
    // activated.
    let earlier = altered(&committed, &|r| {
        let log = &mut r.degraded.restarts;
        log.incarnations[next].round = log.incarnations[refused].round - 1;
    });
    assert_eq!(judged(&earlier), Some(oracles::TAKEOVER_MINTED));
    // The incarnation judged after an unknown compare-and-swap is the next one by round: with the lineage restart
    // two rounds after the takeover, a standby wait with its two role reads, logged after that restart with the
    // round between and counted in the whole-run counts, ran before it and continues nothing.
    let between = altered(&committed, &|r| {
        let log = &mut r.degraded.restarts;
        let after = log.incarnations[refused].round;
        log.incarnations[next].round = after + 2;
        let mut wait = log.incarnations[next].clone();
        wait.round = after + 1;
        (wait.to, wait.returned, wait.standby) = (wait.from, None, None);
        wait.commands.clear();
        wait.ending = Ending::Waits;
        let read = crate::storage::store::sim::Sent {
            reads: 1,
            ..Default::default()
        };
        let keys = [Key::Volume(wait.volume), Key::Shard(shard)];
        wait.sent = keys.map(|key| (key, read)).to_vec();
        log.incarnations.push(wait);
        for key in keys {
            total(r, actor, key).reads += 1;
        }
    });
    assert_eq!(judged(&between), Some(oracles::TAKEOVER_UNKNOWN));
    // The lineage restart's bump holds the swap rule: the record one attempt above at its return, and a returned
    // tenure that names that attempt.
    let moved = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].to += 1
    });
    assert_eq!(judged(&moved), Some(oracles::TAKEOVER_SWAP));
    let unreturned = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].returned = None
    });
    assert_eq!(judged(&unreturned), Some(oracles::TAKEOVER_SWAP));
    // The judgment reads the taken shard through H5's own incarnations: the lineage restart under another actor or
    // another host is no incarnation of the successor, so the tenure it served has none that returned it.
    let foreign = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].actor = owner_actor(0)
    });
    assert_eq!(judged(&foreign), Some(oracles::TAKEOVER_MINTED));
    let elsewhere = altered(&committed, &|r| {
        r.degraded.restarts.incarnations[next].host += 1
    });
    assert_eq!(judged(&elsewhere), Some(oracles::TAKEOVER_MINTED));

    // The first activation of the taken shard is its boot tenure, the tenure of the record the takeover read.
    let unbooted = altered(&committed, &|r| {
        let mut rows = r.evidence.activations.iter_mut();
        let boot = rows.find(|(of, ..)| *of == shard);
        boot.expect("the boot tenure").1.a += 2;
    });
    assert_eq!(judged(&unbooted), Some(oracles::TAKEOVER_MINTED));
    // The unknown compare-and-swap is the takeover that sent it: with the real takeover logged as a wait and a
    // takeover with the unknown ending and no request in its place, its witness is unreached.
    let unsent = altered(&committed, &|r| {
        let mut empty = r.degraded.restarts.incarnations[refused].clone();
        empty.sent.clear();
        r.degraded.restarts.incarnations[refused].ending = Ending::Waits;
        r.degraded.restarts.incarnations.insert(refused + 1, empty);
    });
    assert!(!witnessed(&unsent, cell, hosts::UNKNOWN_TAKEOVER_CAS));

    let outage = passing(&Config::takeover(1, Takeover::Outage));
    let volume = Key::Volume(outage.shards[hosts::TAKEN].placement.volume);
    let unwindowed = altered(&outage, &|r| r.degraded.windows.clear());
    assert_eq!(judged(&unwindowed), Some(oracles::TAKEOVER_UNJUDGED));
    // The unknown cell's script fires no store window: a report that holds one over the taker's owner actor, the
    // outage cell's, is another run's.
    let windows = outage.degraded.windows.iter();
    let over = windows.clone().find(|window| window.reach.holds(actor));
    let over = over.expect("the outage cell's window");
    let windowed = altered(&committed, &|r| r.degraded.windows.push(over.clone()));
    assert_eq!(judged(&windowed), Some(oracles::TAKEOVER_UNJUDGED));
    // A store window at the taker's host index reaches its owner process too: the same window scoped to H5's index
    // is as unscripted, in this cell and beside the outage cell's own window.
    let hosted = |report: &Report| {
        altered(report, &|r| {
            let mut window = over.clone();
            window.reach = super::faults::Reach::Listed(vec![hosts::TAKER as u32]);
            r.degraded.windows.push(window);
        })
    };
    assert_eq!(
        judged(&hosted(&committed)),
        Some(oracles::TAKEOVER_UNJUDGED)
    );
    assert_eq!(judged(&hosted(&outage)), Some(oracles::TAKEOVER_UNJUDGED));
    let last = incarnations(&outage).len() - 1;
    assert!(incarnations(&outage)[last].takeover && incarnations(&outage)[last].shard == TAKEN);
    // The takeover that serves holds the swap rule: one compare-and-swap, the record one attempt above at its
    // return, and a returned tenure and a served tenure that name that attempt.
    let taker = incarnations(&outage)[last].clone();
    let swapped = taker.returned.expect("the returned tenure's target");
    assert_eq!(
        (taker.to, swapped.attempts),
        (taker.from + 1, taker.from + 1)
    );
    assert_eq!(taker.host, outage.shards[hosts::TAKEN].standby.get());
    let swap = |alter: &dyn Fn(&mut Incarnation)| {
        judged(&altered(&outage, &|r| {
            alter(&mut r.degraded.restarts.incarnations[last])
        }))
    };
    assert_eq!(swap(&|of| of.to -= 1), Some(oracles::TAKEOVER_SWAP));
    assert_eq!(swap(&|of| of.to += 1), Some(oracles::TAKEOVER_SWAP));
    assert_eq!(swap(&|of| of.returned = None), Some(oracles::TAKEOVER_SWAP));
    let misnamed = |of: &mut Incarnation| {
        let returned = of.returned.as_mut().expect("the returned tenure's target");
        returned.attempts += 1;
    };
    assert_eq!(swap(&misnamed), Some(oracles::TAKEOVER_SWAP));
    let other = outage.shards[hosts::TAKEN].owner;
    let retargeted = |of: &mut Incarnation| {
        let returned = of.returned.as_mut().expect("the returned tenure's target");
        returned.owner = other;
    };
    assert_eq!(swap(&retargeted), Some(oracles::TAKEOVER_SWAP));
    let regenerated = |of: &mut Incarnation| {
        let returned = of.returned.as_mut().expect("the returned tenure's target");
        let next = crate::net::ownership::ShardGeneration::new(returned.generation.get() + 1);
        returned.generation = next.expect("a generation");
    };
    assert_eq!(swap(&regenerated), Some(oracles::TAKEOVER_SWAP));
    let unwritten = |of: &mut Incarnation| {
        let record = Key::Shard(shard);
        let row = of.sent.iter_mut().find(|(key, _)| *key == record);
        row.expect("the compare-and-swap").1.writes = 0;
    };
    assert_eq!(swap(&unwritten), Some(oracles::TAKEOVER_SWAP));
    // A takeover that acquired a tenure read its volume record and its shard record before its one write.
    let unread = altered(&outage, &|r| drop_reads(r, last));
    assert_eq!(judged(&unread), Some(oracles::TAKEOVER_SWAP));
    // A takeover that serves logged the lineage arm's whole command sequence: with no reservation command, or with
    // no lineage preempt, its tenure is none a takeover returned.
    let silent = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].commands.clear()
    });
    assert_eq!(judged(&silent), Some(oracles::TAKEOVER_MINTED));
    let unpreempted = altered(&outage, &|r| {
        let commands = &mut r.degraded.restarts.incarnations[last].commands;
        commands.retain(|command| *command != "lineage");
    });
    assert_eq!(judged(&unpreempted), Some(oracles::TAKEOVER_MINTED));
    let unregistered = altered(&outage, &|r| {
        let commands = &mut r.degraded.restarts.incarnations[last].commands;
        commands.retain(|command| *command != "register");
    });
    assert_eq!(judged(&unregistered), Some(oracles::TAKEOVER_MINTED));
    // A takeover that serves sent its arm's record reads whole: with one read of its volume record fewer, in its
    // log and in the counts, its tenure is none a takeover returned.
    let short = altered(&outage, &|r| send_fewer(r, last, volume));
    assert_eq!(judged(&short), Some(oracles::TAKEOVER_MINTED));
    // The takeover after the heal recovers the shard when the shard activated the tenure it returned.
    let unactivated = altered(&outage, &|r| {
        let rows = &mut r.evidence.activations;
        let at = rows.iter().rposition(|(of, ..)| *of == shard);
        rows.remove(at.expect("the takeover's activation"));
    });
    assert_eq!(judged(&unactivated), Some(oracles::TAKEOVER_UNRECOVERED));
    assert!(!witnessed(
        &unactivated,
        Takeover::Outage,
        hosts::TAKEOVER_AFTER_HEAL
    ));
    // The outage refuses every takeover inside it: one of them logged and counted with no request leaves the
    // witness unreached, whatever the others sent.
    let refused: Vec<usize> = (0..last)
        .filter(|&at| incarnations(&outage)[at].shard == TAKEN)
        .collect();
    assert!(refused.len() >= 2, "{refused:?}");
    assert!(witnessed(
        &outage,
        Takeover::Outage,
        hosts::TAKEOVER_REFUSED
    ));
    let quiet = altered(&outage, &|r| drop_reads(r, refused[1]));
    assert_eq!(judged(&quiet), None);
    assert!(!witnessed(
        &quiet,
        Takeover::Outage,
        hosts::TAKEOVER_REFUSED
    ));
    // The agent delivers the witness each period for the whole outage: a report that keeps the first refused
    // takeover alone, with the others out of the log and of the counts, leaves the witness unreached.
    let once = altered(&outage, &|r| keep_first(r, &refused));
    assert_eq!(judged(&once), None);
    assert!(!witnessed(&once, Takeover::Outage, hosts::TAKEOVER_REFUSED));
    // The attempts are a period apart: the same takeovers all logged in the first one's round leave the witness
    // unreached.
    let bunched = altered(&outage, &|r| {
        let round = r.degraded.restarts.incarnations[refused[0]].round;
        for &at in &refused {
            r.degraded.restarts.incarnations[at].round = round;
        }
    });
    assert_eq!(judged(&bunched), None);
    assert!(!witnessed(
        &bunched,
        Takeover::Outage,
        hosts::TAKEOVER_REFUSED
    ));
    // The takeover judged after the heal is the first by round: a refused takeover with no request, logged after
    // the serving one with the heal's round, ran first and recovered nothing.
    let windows = outage.degraded.windows.iter();
    let window = windows.clone().find(|window| window.reach.holds(actor));
    let healed = window.and_then(|window| window.healed()).expect("a heal");
    let first_after = altered(&outage, &|r| {
        let log = &mut r.degraded.restarts;
        let mut empty = log.incarnations[refused[0]].clone();
        empty.round = healed;
        empty.sent.clear();
        log.incarnations.push(empty);
    });
    assert_eq!(judged(&first_after), Some(oracles::TAKEOVER_UNRECOVERED));
    // The outage ends a takeover at its role read: the same attempts logged as ended at an unknown compare-and-swap
    // leave the witness unreached.
    let swapped_ending = altered(&outage, &|r| {
        for &at in &refused {
            r.degraded.restarts.incarnations[at].ending = Ending::Refused {
                check: Some(RecoveryCheck::TakeOver),
                store: Some(StoreClass::Unknown),
                held: None,
            };
        }
    });
    assert!(!witnessed(
        &swapped_ending,
        Takeover::Outage,
        hosts::TAKEOVER_REFUSED
    ));
    // The request in the first recovery window is the first takeover's after the heal: with that takeover past the
    // window, a restart of the successor's process inside the window is no witness.
    assert!(witnessed(
        &outage,
        Takeover::Outage,
        hosts::FIRST_TAKEOVER_REQUEST
    ));
    let delayed = altered(&outage, &|r| delay(r, last));
    assert_eq!(judged(&delayed), None);
    assert!(!witnessed(
        &delayed,
        Takeover::Outage,
        hosts::FIRST_TAKEOVER_REQUEST
    ));
    // An incarnation past the first recovery window holds the bound as one inside a span does: a standby wait
    // logged there with nine reads of the shard record, counted in the whole-run counts, is over its two.
    let past = altered(&outage, &|r| wait_later(r, last, Key::Shard(shard)));
    assert_eq!(judged(&past), Some(oracles::TAKEOVER_BOUND));
    // The takeover that serves, logged under another host, is no takeover of H5: the activation has no incarnation
    // of the successor that returned it.
    assert_eq!(swap(&|of| of.host += 1), Some(oracles::TAKEOVER_MINTED));
    let over = altered(&outage, &|r| send_more(r, last, volume, (1, 0)));
    assert_eq!(judged(&over), Some(oracles::TAKEOVER_HEAL_BOUND));
    // The takeover that serves reads its shard record four times and writes it once.
    assert_eq!(
        records_sent(&outage, &incarnations(&outage)[last]),
        [(4, 0), (4, 1)]
    );
    let reread = altered(&outage, &|r| send_more(r, last, Key::Shard(shard), (1, 0)));
    assert_eq!(judged(&reread), Some(oracles::TAKEOVER_HEAL_BOUND));
    let other = (outage.shards.iter())
        .find(|of| of.placement.shard != shard)
        .expect("another shard");
    for key in [
        Key::Volume(other.placement.volume),
        Key::Shard(other.placement.shard),
    ] {
        let foreign = altered(&outage, &|r| send_more(r, last, key, (1, 0)));
        assert_eq!(
            judged(&foreign),
            Some(oracles::TAKEOVER_HEAL_BOUND),
            "{key:?}"
        );
    }
    // A takeover the outage refused sent the one read the outage stopped, and a second request is one past it.
    let mut windows = outage.degraded.windows.iter();
    let window = windows.find(|window| window.reach.holds(actor));
    let healed = window.and_then(|window| window.healed()).expect("the heal");
    let refused = incarnations(&outage).iter().position(|of| {
        let stopped = of.sent.iter().any(|(_, sent)| sent.stopped > 0);
        of.takeover && of.shard == TAKEN && of.round < healed && stopped
    });
    let refused = refused.expect("a takeover the outage refused");
    let sent = &incarnations(&outage)[refused].sent;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (sent[0].1.reads, sent[0].1.writes, sent[0].1.stopped),
        (1, 0, 1)
    );
    let second = altered(&outage, &|r| send_more(r, refused, volume, (1, 0)));
    assert_eq!(judged(&second), Some(oracles::TAKEOVER_BOUND));
    let pages = incarnations(&outage)[last].pages;
    let repaged = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].pages += 1;
        send_more(r, last, Key::Page(shard, pages), (1, 0));
    });
    assert_eq!(judged(&repaged), Some(oracles::TAKEOVER_HEAL_BOUND));
    let outside = altered(&outage, &|r| stray(r, actor, Key::Shard(shard), false));
    assert_eq!(judged(&outside), Some(oracles::TAKEOVER_BOUND));
    let late = altered(&outage, &|r| stray(r, actor, Key::Shard(shard), true));
    assert_eq!(judged(&late), Some(oracles::TAKEOVER_HEAL_BOUND));
    for witness in [hosts::TAKEOVER_AFTER_HEAL, oracles::FAULT_HEALED] {
        assert!(witnessed(&outage, Takeover::Outage, witness), "{witness}");
    }
    let unserved = altered(&outage, &|r| {
        r.degraded.restarts.incarnations[last].ending = Ending::Waits
    });
    assert!(!witnessed(
        &unserved,
        Takeover::Outage,
        hosts::TAKEOVER_AFTER_HEAL
    ));
    let unclosed = |r: &mut Report| {
        if let super::faults::Close::Healed { after, .. } = &mut r.degraded.windows[0].close {
            *after = None;
        }
    };
    assert!(!witnessed(
        &altered(&outage, &unclosed),
        Takeover::Outage,
        oracles::FAULT_HEALED
    ));

    let latency = passing(&Config::takeover(1, Takeover::Latency));
    let taken = first(&latency);
    let charge = |charge: u64, wait: u64| {
        move |r: &mut Report| {
            let ending = &mut r.degraded.restarts.incarnations[taken].ending;
            if let Ending::Tenure {
                charged, deferred, ..
            } = ending
            {
                (*charged, *deferred) = (*charged + charge, *deferred + wait);
            }
        }
    };
    assert_eq!(
        judged(&altered(&latency, &charge(1, 1))),
        Some(oracles::TAKEOVER_LATENCY)
    );
    let waited = altered(&latency, &charge(0, 1));
    assert_eq!(judged(&waited), None);
    assert_eq!(unrun(&waited), Some(hosts::TAKEOVER_DEFERRED));
    assert_eq!(unrun(&latency), None);
    // The deferred bring-up is one of a tenure the shard activated.
    let unactivated = altered(&latency, &|r| {
        let rows = &mut r.evidence.activations;
        let at = rows.iter().rposition(|(of, ..)| *of == shard);
        rows.remove(at.expect("the takeover's activation"));
    });
    assert_eq!(judged(&unactivated), None);
    assert!(!witnessed(
        &unactivated,
        Takeover::Latency,
        hosts::TAKEOVER_DEFERRED
    ));
    // The deferred bring-up is of a takeover inside the latency window: the same takeover logged past the window
    // and its first recovery window, with its requests out of the window's counts, is no witness.
    let later = altered(&latency, &|r| {
        let window = r
            .degraded
            .windows
            .iter()
            .find(|window| window.reach.holds(actor));
        let round = window.and_then(|window| window.healed()).expect("a heal") + 8;
        move_past(r, taken, round)
    });
    assert_eq!(judged(&later), None);
    assert!(!witnessed(
        &later,
        Takeover::Latency,
        hosts::TAKEOVER_DEFERRED
    ));
    // The cell's window is the fault its script names: a window of an outage, or of another latency, is another
    // run's.
    use super::faults::Action;
    for action in [Action::Outage, Action::Latency(1)] {
        let other = altered(&latency, &|r| {
            let mut windows = r.degraded.windows.iter_mut();
            let window = windows.find(|window| window.reach.holds(actor));
            window.expect("the takeover cell's window").action = action.clone();
        });
        assert_eq!(judged(&other), Some(oracles::TAKEOVER_UNJUDGED));
    }
    // The cell's script fires one window over the taker's owner actor: a second one, of an outage or of the cell's
    // own fault, is another run's.
    for action in [Action::Outage, Action::Latency(LATENCY_ROUNDS)] {
        let twice = altered(&latency, &|r| {
            let windows = r.degraded.windows.iter();
            let first = windows.clone().find(|window| window.reach.holds(actor));
            let mut second = first.expect("the takeover cell's window").clone();
            second.action = action.clone();
            r.degraded.windows.push(second);
        });
        assert_eq!(judged(&twice), Some(oracles::TAKEOVER_UNJUDGED));
    }
    // The witness is the takeover's own deferred bring-up: the same incarnation logged as a restart reaches none.
    let restarted = altered(&latency, &|r| {
        let all = r.degraded.restarts.incarnations.iter_mut();
        all.filter(|of| of.shard == TAKEN)
            .for_each(|of| of.takeover = false);
    });
    assert!(!witnessed(
        &restarted,
        Takeover::Latency,
        hosts::TAKEOVER_DEFERRED
    ));
    assert!(witnessed(
        &latency,
        Takeover::Latency,
        oracles::FAULT_HEALED
    ));
    assert!(!witnessed(
        &altered(&latency, &unclosed),
        Takeover::Latency,
        oracles::FAULT_HEALED
    ));
}

#[test]
#[ignore = "a drawn root of the held restart after an unknown bump reply; the search-nightly lane's row fleet-scheduled-roots runs it with --ignored"]
fn a_restart_held_on_an_unknown_bump_is_taken_over_by_its_standby_at_the_record_s_attempt() {
    use super::cycles::{FIRST_ROUND, Kind, Kinds, SPAN_ROUNDS};
    use crate::failover::report::{RecoveryKind, RecoveryNext, RecoveryOutcome};
    let config = Config {
        drawn: Kinds::ELEVEN.with(Kind::RestartUnknown),
        ..Config::large(6)
    };
    let shard_of = |report: &Report, id: u32| {
        let mut shards = report.shards.iter();
        let shard = shards.find(|shard| shard.placement.shard.get() == id);
        shard.unwrap_or_else(|| panic!("shard {id}")).clone()
    };
    let tenures = |report: &Report, shard: &ShardReport| -> Vec<(u64, u64)> {
        let activated = report.activated(shard.placement.shard);
        activated
            .iter()
            .map(|(tenure, host)| (tenure.a, host.get()))
            .collect()
    };
    let report = run(&config).expect("a run inside the limits");
    // H1003 is member 2 of the layout.
    let drawn = &report.cycles.kinds;
    assert!(drawn.contains(&(Kind::RestartUnknown, 2)), "{drawn:?}");
    let held = &report.hosts.held;
    assert!(
        (held.iter()).any(|&(_, host, shard)| (host, shard) == (1003, 6)),
        "{held:?}"
    );
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.verdicts.settles, Verdict::Pass);
    let reruns = |report: &Report| {
        (
            report.hosts.refused_reruns,
            report.hosts.rerun_shards.clone(),
        )
    };
    assert_eq!(reruns(&report), (0, vec![]), "{}", report.summary());
    let shard = shard_of(&report, 6);
    assert!(
        shard.blockers.iter().any(|blocker| blocker == "Bump"),
        "{:?}",
        shard.blockers
    );
    assert_eq!(shard.standby.get(), 1006);
    // The boot tenure at attempt 5 on H1003, then H1006's takeover from the bumped attempt 6 to attempt 7.
    assert_eq!(tenures(&report, &shard), [(10, 1003), (14, 1006)]);
    assert_eq!(shard.attempts, 7);

    let planted = run(&config.hostile(Plant::UnreadBump, 0)).expect("a run inside the limits");
    assert!(planted.planted);
    assert_eq!(
        oracles::UNRECOVERED,
        "a shard did not serve with an enrolled standby when a dependency-fault run ended"
    );
    assert_eq!(
        oracles::degraded(&planted),
        Some(Verdict::Fail(oracles::UNRECOVERED, "shard 3".to_owned())),
        "{}",
        planted.summary()
    );
    for (name, verdict) in planted.verdicts.named() {
        match planted.config.scenario.judges(name) {
            true => assert_eq!(*verdict, Verdict::Pass, "{name}"),
            false => assert_eq!(verdict.rule(), None, "{name}"),
        }
    }
    assert_eq!(reruns(&planted), (0, vec![]), "{}", planted.summary());
    let shard = shard_of(&planted, 6);
    assert_eq!(shard.blockers, ["Bump"]);
    assert_eq!(tenures(&planted, &shard), [(10, 1003)]);
    assert_eq!(shard.attempts, 6);
    // The draw's second such restart is H1001's, member 0, in round 13. H1001's report starts one held entry of shard
    // 3, in that round's span, with the recovery of a restart whose bump refused as a hold under the store class of an
    // unknown reply.
    assert_eq!(planted.cycles.kinds[12], (Kind::RestartUnknown, 0));
    let unknown = (
        Some(RecoveryKind::Restart),
        Some(RecoveryOutcome::Refused),
        Some(RecoveryCheck::Bump),
        Some(RecoveryNext::Hold),
        Some(StoreClass::Unknown),
    );
    let held: Vec<_> = (planted.hosts.held.iter().zip(&planted.hosts.held_recovery))
        .filter(|((_, host, shard), _)| (*host, *shard) == (1001, 3))
        .map(|(&(round, ..), recovery)| {
            (round.saturating_sub(FIRST_ROUND) / SPAN_ROUNDS, *recovery)
        })
        .collect();
    assert_eq!(held, [(12, unknown)]);
    // The bump committed, and the plant leaves shard 3 on its boot tenure alone, at the bumped attempt 6, as it leaves
    // shard 6: each logged takeover period of shard 3 is H1004's, its standby's, names the record ahead of the bump, at
    // attempt 5, reads the bumped record and ends `Stopped` with no write and no command.
    let shard = shard_of(&planted, 3);
    assert_eq!(shard.blockers, ["Bump"]);
    assert_eq!(tenures(&planted, &shard), [(10, 1001)]);
    assert_eq!(shard.attempts, 6);
    assert_eq!(shard.standby.get(), 1004);
    let periods: BTreeSet<_> = (planted.hosts.takeovers.iter())
        .filter(|period| period.shard == 3)
        .map(|period| {
            let consumed = period.consumed.expect("the period's own row");
            let named = consumed.nomination.3.attempts;
            let read = consumed.read.map(|read| read.attempts);
            let ended = (period.refused.as_deref(), &period.commands[..]);
            (period.host, ended, named, read, consumed.wrote.is_some())
        })
        .collect();
    let stopped = (Some("Stopped"), &[][..]);
    assert_eq!(
        periods,
        BTreeSet::from([(1004, stopped, 5, Some(6), false)])
    );
    println!("fleet: scheduled unknown-bump standby-takeover root 6: pass");
}

#[test]
fn a_superseding_takeover_past_its_intended_operations_fails_the_restart_bound() {
    let cell = Cell::Unknown { commit: false };
    let mut report = run_shared(&Config::restart(1, cell)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass, "{cell:?}");
    let at = superseding_at(&report).expect("the superseding takeover");
    let page = Key::Page(crate::net::ownership::Shard::new(SHARD).expect("s3"), 0);
    send_more(&mut report, at, page, (40, 40));
    assert_eq!(judged(&report), Some(oracles::RESTART_BOUND), "{cell:?}");
}

/// Every owner process holds the whole-run request bound, the faulted one and each other host's: one read the
/// whole-run counts hold for a host whose owner process ran no incarnation, and an incarnation of that process with
/// forty more reads and writes of a coverage page than its operations intend, each fail the restart bound in a
/// restart cell and the takeover bound in a takeover cell.
#[test]
fn a_request_of_another_host_s_owner_process_outside_its_intended_operations_fails_the_bound() {
    use super::restarting::Takeover;
    let other = owner_actor(1);
    let restarted = Cell::ALL.map(|cell| (Config::restart(1, cell), oracles::RESTART_BOUND));
    let taken = Takeover::ALL.map(|cell| (Config::takeover(1, cell), oracles::TAKEOVER_BOUND));
    for (config, bound) in restarted.into_iter().chain(taken) {
        let name = format!("{:?}", config.scenario);
        let report = run_shared(&config).expect("a run inside the limits");
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{name}");
        assert!(
            incarnations(&report).iter().all(|of| of.actor != other),
            "{name}"
        );
        let own = &incarnations(&report)[0];
        let shard = crate::net::ownership::Shard::new(own.shard).expect("a shard");
        let record = Key::Shard(shard);
        let mut uncounted = report.clone();
        total(&mut uncounted, other, record).reads += 1;
        assert_eq!(judged(&uncounted), Some(bound), "{name}");
        // The same incarnation in the other host's process, its requests in that process's whole-run counts.
        let mut over = report.clone();
        let mut copied = own.clone();
        let host = config.shape.host_of(1).expect("H1");
        (copied.actor, copied.host) = (other, host.get());
        for (key, sent) in copied.sent.clone() {
            *total(&mut over, other, key) = sent;
        }
        over.degraded.restarts.incarnations.push(copied);
        let at = incarnations(&over).len() - 1;
        let page = Key::Page(shard, 0);
        let own = &mut over.degraded.restarts.incarnations[at];
        let row = own.sent.iter().position(|(key, _)| *key == page);
        let row = row.unwrap_or_else(|| {
            own.sent.push((page, Default::default()));
            own.sent.len() - 1
        });
        (own.sent[row].1.reads, own.sent[row].1.writes) = (40, 40);
        let sum = total(&mut over, other, page);
        (sum.reads, sum.writes) = (40, 40);
        assert_eq!(judged(&over), Some(bound), "{name}");
    }
}

/// Each incarnation of the log runs in the owner process of the host it names: a copy of a logged incarnation under
/// a host's own store actor, and one under another host's owner actor, each with its requests in that actor's
/// whole-run counts, fail the restart bound in a restart cell and the takeover bound in a takeover cell.
#[test]
fn an_incarnation_under_an_actor_that_is_not_its_host_s_owner_process_fails_the_bound() {
    use super::restarting::Takeover;
    let restarted = (Config::restart(1, Cell::Outage), oracles::RESTART_BOUND);
    let taken = (
        Config::takeover(1, Takeover::Outage),
        oracles::TAKEOVER_BOUND,
    );
    for (config, bound) in [restarted, taken] {
        let name = format!("{:?}", config.scenario);
        let report = run_shared(&config).expect("a run inside the limits");
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{name}");
        let own = incarnations(&report)[0].clone();
        for actor in [0, owner_actor(1)] {
            assert_ne!(actor, own.actor, "{name}");
            let mut copied = report.clone();
            for (key, sent) in own.sent.clone() {
                *total(&mut copied, actor, key) = sent;
            }
            let renamed = Incarnation {
                actor,
                ..own.clone()
            };
            copied.degraded.restarts.incarnations.push(renamed);
            assert_eq!(judged(&copied), Some(bound), "{name} actor {actor}");
        }
    }
}

/// The takeover judgment checks the host each incarnation names ahead of its request bounds, which choose an
/// incarnation's arm by that host. A restart of the taker's process in the first recovery window, a copy of the
/// takeover that serves with three reads of the shard record, counted in the window and in the run, holds its bound
/// on H5, where it inherits the shard from H0's session, and is over it on H0, where it inherits nothing. Logged
/// under H0 it fails the takeover bound at its host, and not the recovery window's bound, whose text names no host.
#[test]
fn a_restart_of_the_takers_process_logged_under_another_host_fails_the_takeover_bound_at_its_host()
{
    use super::restarting::Takeover;
    let outage = passing(&Config::takeover(1, Takeover::Outage));
    let serving = *takeovers(&outage).last().expect("a takeover of s2");
    assert!(serving.takeover && served(serving).is_some());
    let actor = owner_actor(hosts::TAKER);
    let mut windows = outage.degraded.windows.iter();
    let window = windows.find(|window| window.reach.holds(actor));
    let first = window.and_then(|window| window.first());
    let (first, _) = first.expect("a first recovery window");
    assert!(first.contains(&serving.round));
    // H0 ran s2's boot tenure, the latest one at or below the record the takeover read.
    let mut activations = outage.evidence.activations.iter();
    let boot = activations.find(|(at, ..)| at.get() == TAKEN);
    let h0 = boot.expect("s2's boot activation").2.get();
    assert_ne!(h0, serving.host);
    let shard = crate::net::ownership::Shard::new(TAKEN).expect("the taken shard");
    let restart_on = |host: u64| {
        let mut report = outage.clone();
        let restart = Incarnation {
            takeover: false,
            host,
            sent: Vec::new(),
            ..serving.clone()
        };
        report.degraded.restarts.incarnations.push(restart);
        let at = report.degraded.restarts.incarnations.len() - 1;
        send_more(&mut report, at, Key::Shard(shard), (3, 0));
        report
    };
    let on_taker = restart_on(serving.host);
    let restart = on_taker.degraded.restarts.incarnations.last();
    let restart = restart.expect("the restart");
    assert!(oracles::inherits(&on_taker, restart));
    assert_eq!(oracles::restart_over(&on_taker, restart), None);
    let renamed = restart_on(h0);
    let restart = renamed.degraded.restarts.incarnations.last();
    let restart = restart.expect("the restart");
    assert!(!oracles::inherits(&renamed, restart));
    assert!(oracles::restart_over(&renamed, restart).is_some());
    let named = format!("round {}: actor {actor} on host {h0}", serving.round);
    assert_eq!(failed_at(&renamed), (oracles::TAKEOVER_BOUND, named));
}

/// An attempt count at the top of its range is no evidence of a next attempt: the unknown bump read at `u32::MAX`
/// reads `restart-rebumped` `Unrun`, another shard's first record at `u32::MAX` fails the others rule, and the
/// takeover whose unknown compare-and-swap read `u32::MAX`, with its boot record and activation there too and the
/// shard's first record one attempt below, fails the unknown-takeover rule, each with no arithmetic overflow.
#[test]
fn a_maximal_attempt_count_fails_its_rule_without_overflow() {
    use super::restarting::Takeover;
    let mut rebumped = passing(&Config::restart(1, Cell::Unknown { commit: true }));
    let own = own_at(&rebumped).into_iter();
    let bump = own
        .clone()
        .find(|&at| incarnations(&rebumped)[at].ending.unknown_bump());
    rebumped.degraded.restarts.incarnations[bump.expect("an unknown bump")].from = u32::MAX;
    let witnesses = oracles::restart_witnesses(&rebumped, Cell::Unknown { commit: true });
    assert!(witnesses.contains(&(false, hosts::RESTART_REBUMPED)));
    let mut others = passing(&Config::restart(1, Cell::Outage));
    let mut histories = others.evidence.histories.iter_mut();
    let other = histories
        .find(|(of, _)| of.get() != SHARD)
        .expect("another shard");
    other.1[0].attempts = u32::MAX;
    assert_eq!(judged(&others), Some(oracles::RESTART_OTHERS));
    let mut taken = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let shard = taken.shards[hosts::TAKEN].placement.shard;
    let owner = taken.shards[hosts::TAKEN].owner;
    let at = incarnations(&taken).iter().position(|of| {
        let unknown = Some(StoreClass::Unknown);
        of.takeover && matches!(of.ending, Ending::Refused { store, .. } if store == unknown)
    });
    let at = at.expect("the unknown compare-and-swap");
    let from = incarnations(&taken)[at].from;
    taken.degraded.restarts.incarnations[at].from = u32::MAX;
    for (of, records) in &mut taken.evidence.histories {
        let boot = records
            .iter_mut()
            .filter(|record| (record.attempts, record.owner) == (from, owner));
        boot.filter(|_| *of == shard)
            .for_each(|record| record.attempts = u32::MAX);
        // The boot is one attempt above the shard's first record, which moves with it.
        if *of == shard {
            assert_eq!(records[0].attempts + 1, from);
            records[0].attempts = u32::MAX - 1;
        }
    }
    for (of, tenure, _, _) in &mut taken.evidence.activations {
        if *of == shard && tenure.a == 2 * u64::from(from) {
            tenure.a = 2 * u64::from(u32::MAX);
        }
    }
    assert_eq!(judged(&taken), Some(oracles::TAKEOVER_UNKNOWN));
}

/// The takeover outage's retry cadence reads its endpoints at the top of the round range: the cell's run, its
/// episodes' firing rounds, its incarnations and its sweeps moved so that its window heals at `u64::MAX`, still
/// reads `takeover-refused-in-store-outage` reached, with no arithmetic overflow. The crash of H0 is the first
/// episode, and a sweep row counts from the round its recovery ended in, that recovery's rounds after the crash
/// (`oracles::sweep_start`).
#[test]
fn the_takeover_retry_cadence_holds_at_the_last_rounds_a_report_can_hold() {
    use super::restarting::Takeover;
    let mut report = passing(&Config::takeover(1, Takeover::Outage));
    let healed = report.degraded.windows[0].healed().expect("a heal");
    let shift = u64::MAX - healed;
    let window = &mut report.degraded.windows[0];
    window.fired += shift;
    let super::faults::Close::Healed { round, .. } = &mut window.close else {
        panic!("a healed window");
    };
    *round += shift;
    let fired = report.hosts.fired.iter_mut().flatten();
    fired.for_each(|fired| *fired = fired.saturating_add(shift));
    let incarnations = report.degraded.restarts.incarnations.iter_mut();
    incarnations.for_each(|of| of.round = of.round.saturating_add(shift));
    for (_, from, to) in &mut report.hosts.sweeps {
        (*from, *to) = (from.saturating_add(shift), to.saturating_add(shift));
    }
    let witnesses = oracles::takeover_witnesses(&report, Takeover::Outage);
    assert!(witnesses.contains(&(true, hosts::TAKEOVER_REFUSED)));
}

#[test]
fn an_incarnation_after_the_second_return_of_a_superseded_restart_fails_the_rerun_rule() {
    let cell = Cell::Unknown { commit: false };
    let mut report = run_shared(&Config::restart(1, cell)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass, "{cell:?}");
    let again = report.degraded.restarts.boots[1];
    let mut extra = incarnations(&report)[own_at(&report)[0]].clone();
    extra.round = again + 1;
    extra.sent.clear();
    extra.commands.clear();
    extra.ending = Ending::Unnamed;
    extra.to = extra.from;
    report.degraded.restarts.incarnations.push(extra);
    assert_eq!(judged(&report), Some(oracles::RESTART_RERUN), "{cell:?}");
}

#[test]
fn a_return_between_a_failed_record_read_and_the_next_incarnation_fails_the_rerun_rule() {
    let cell = Cell::Unknown { commit: false };
    let mut report = run_shared(&Config::restart(1, cell)).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass, "{cell:?}");
    assert_eq!(report.hosts.refused_reruns, 0, "{cell:?}");
    let at = own_at(&report)[0];
    let mut unread = incarnations(&report)[at].clone();
    let held = unread.round;
    unread.round = held - 1;
    unread.ending = Ending::Unread {
        store: StoreClass::Unavailable,
    };
    (unread.to, unread.returned, unread.standby) = (unread.from, None, None);
    unread.sent.clear();
    unread.commands.clear();
    report.degraded.restarts.incarnations.insert(at, unread);
    report.degraded.restarts.boots = vec![held - 1, held];
    report.hosts.refused_reruns = 1;
    let place = rerun_place(&report);
    let returned = format!("a return before the next at round {held}");
    assert!(place.ends_with(&returned), "{cell:?}: {place}");
}

/// The bound of an incarnation refused at its step-1 record read holds for a takeover as for a restart: two reads
/// of the shard record, where a takeover's arm run whole reads it four times. The takeover whose compare-and-swap
/// committed with an unknown reply, logged as refused at its step-1 record read with that write out of its log and
/// of the whole-run counts, passes the cell's judgment with its two reads of each record and fails the request
/// bound with a third read of the shard record.
#[test]
fn a_takeover_refused_at_its_step_one_record_read_is_bounded_at_two_reads_of_its_shard_record() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let at = incarnations(&report).iter().position(|of| {
        let unknown = Some(StoreClass::Unknown);
        of.takeover && matches!(of.ending, Ending::Refused { store, .. } if store == unknown)
    });
    let at = at.expect("the takeover whose reply was unknown");
    let record = Key::Shard(crate::net::ownership::Shard::new(TAKEN).expect("s2"));
    let mut refused = report.clone();
    refused.degraded.restarts.incarnations[at].ending = Ending::Refused {
        check: Some(RecoveryCheck::Records),
        store: Some(StoreClass::Unavailable),
        held: None,
    };
    count_more(&mut refused, at, record, &|sent| sent.writes -= 1);
    assert_eq!(
        records_sent(&refused, &incarnations(&refused)[at]),
        [(2, 0), (2, 0)]
    );
    assert_eq!(judged(&refused), None);
    send_more(&mut refused, at, record, (1, 0));
    assert_eq!(judged(&refused), Some(oracles::TAKEOVER_BOUND));
}

/// The bound of a step-1 refusal is of an incarnation refused at `RecoveryCheck::Records` that logged no reservation
/// command. `Restart::admit`'s reread of the volume record and a takeover's rereads after its compare-and-swap
/// refuse with the same check, each behind a Report that returned, so a refused incarnation that logged a command
/// is bounded as a whole arm. The outage cell's serving restart, logged as refused at that check, passes the bound
/// with its Report #1 and three reads of the volume record, and with its whole command log, its four reads and its
/// bump; a fifth read of the volume record fails it, and so does the third read with no command logged. The
/// takeover whose compare-and-swap committed, logged as refused at that check, fails the bound by its write with no
/// command logged, passes it with a Report logged and a third read of the volume record, and fails it with a
/// fifth.
#[test]
fn a_records_refusal_that_logged_a_report_is_bounded_as_a_whole_arm() {
    use super::restarting::Takeover;
    let refused = Ending::Refused {
        check: Some(RecoveryCheck::Records),
        store: Some(StoreClass::Unavailable),
        held: None,
    };
    let over =
        |report: &Report, of: &Incarnation| oracles::restart_over(report, of).map(|(key, _)| key);
    let reads = |of: &mut Incarnation, key: Key, reads: u64| {
        let row = of.sent.iter_mut().find(|(held, _)| *held == key);
        row.expect("the incarnation's requests of the key").1.reads = reads;
    };
    let writes = |of: &mut Incarnation, key: Key, writes: u64| {
        let row = of.sent.iter_mut().find(|(held, _)| *held == key);
        row.expect("the incarnation's requests of the key").1.writes = writes;
    };

    let outage = passing(&Config::restart(1, Cell::Outage));
    let mut restart = (*restarts(&outage).last().expect("a restart")).clone();
    assert_eq!(restart.commands, ["report", "preempt", "report"]);
    assert_eq!(records_sent(&outage, &restart), [(4, 0), (2, 1)]);
    let volume = Key::Volume(restart.volume);
    let record = Key::Shard(crate::net::ownership::Shard::new(SHARD).expect("s3"));
    restart.ending = refused.clone();
    // Refused at `admit`'s reread after Report #2, which stands ahead of the fence: the whole arm's requests of
    // its two records, with no page key, and one read past them.
    restart
        .sent
        .retain(|(key, _)| [volume, record].contains(key));
    assert_eq!(over(&outage, &restart), None);
    reads(&mut restart, volume, 5);
    assert_eq!(over(&outage, &restart), Some(volume));
    // Refused at `admit`'s reread after Report #1: the third read of the volume record, ahead of the bump and of
    // the coverage fencing.
    restart.commands.truncate(1);
    reads(&mut restart, volume, 3);
    writes(&mut restart, record, 0);
    assert_eq!(over(&outage, &restart), None);
    // With no command logged the refusal stood at step 1, and the third read is past its bound.
    restart.commands.clear();
    assert_eq!(over(&outage, &restart), Some(volume));
    reads(&mut restart, volume, 2);
    assert_eq!(over(&outage, &restart), None);

    let committed = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let unknown = Some(StoreClass::Unknown);
    let mut all = incarnations(&committed).iter();
    let takeover = all.find(|of| {
        of.takeover && matches!(of.ending, Ending::Refused { store, .. } if store == unknown)
    });
    let mut takeover = takeover
        .expect("the takeover whose reply was unknown")
        .clone();
    assert!(takeover.commands.is_empty(), "{:?}", takeover.commands);
    assert_eq!(records_sent(&committed, &takeover), [(2, 0), (2, 1)]);
    let volume = Key::Volume(takeover.volume);
    let record = Key::Shard(crate::net::ownership::Shard::new(TAKEN).expect("s2"));
    takeover.ending = refused;
    assert_eq!(over(&committed, &takeover), Some(record));
    // Refused at the reread after Report #1, which follows the compare-and-swap.
    takeover.commands.push("report");
    reads(&mut takeover, volume, 3);
    assert_eq!(over(&committed, &takeover), None);
    reads(&mut takeover, volume, 5);
    assert_eq!(over(&committed, &takeover), Some(volume));
}

/// The page keys are a fence's: the table of an incarnation's intended requests grants a coverage page below the
/// shard record's page count, and the key at that count, only to an incarnation whose ending shows that it reached
/// its fence. A restart whose bump's reply was unknown returned ahead of any fence, and its own report holds no
/// request of a page key. With one read of the key at the page count, and with one read of the page below it,
/// that restart is past its bound in the cell whose unknown bump committed.
///
/// A table that grants the page keys to every incarnation it does not hold to its record reads alone passes both
/// altered reports.
#[test]
fn a_restart_that_ended_at_an_unknown_bump_is_granted_no_coverage_page_and_not_the_key_at_the_page_count()
 {
    let report = passing(&Config::restart(1, Cell::Unknown { commit: true }));
    let unknown = incarnations(&report)
        .iter()
        .position(|of| of.ending.unknown_bump());
    let at = unknown.expect("the restart whose bump's reply was unknown");
    let of = &incarnations(&report)[at];
    let paged = |(key, _): &(Key, _)| matches!(key, Key::Page(..));
    assert!(!of.sent.iter().any(paged), "{:?}", of.sent);
    let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
    let rules = [of.pages, of.pages - 1].map(|page| {
        let mut fenced = report.clone();
        send_more(&mut fenced, at, Key::Page(shard, page), (1, 0));
        judged(&fenced)
    });
    assert_eq!(
        rules,
        [Some(oracles::RESTART_BOUND); 2],
        "one read of the key at the page count, and one of the page below it"
    );
}

/// The same for a takeover: one whose compare-and-swap's reply was unknown returned ahead of any fence, and its
/// own report holds no request of a page key. With one read of the key at the page count, and with one read of
/// the page below it, that takeover is past its bound in the cell whose unknown compare-and-swap committed.
///
/// A table that grants the page keys to every incarnation it does not hold to its record reads alone passes both
/// altered reports.
#[test]
fn a_takeover_that_ended_at_an_unknown_compare_and_swap_is_granted_no_coverage_page_and_not_the_key_at_the_page_count()
 {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let unknown = incarnations(&report).iter().position(|of| {
        let swap = (Some(RecoveryCheck::TakeOver), Some(StoreClass::Unknown));
        of.takeover
            && matches!(of.ending, Ending::Refused { check, store, .. } if (check, store) == swap)
    });
    let at = unknown.expect("the takeover whose compare-and-swap's reply was unknown");
    let of = &incarnations(&report)[at];
    let paged = |(key, _): &(Key, _)| matches!(key, Key::Page(..));
    assert!(!of.sent.iter().any(paged), "{:?}", of.sent);
    let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
    let rules = [of.pages, of.pages - 1].map(|page| {
        let mut fenced = report.clone();
        send_more(&mut fenced, at, Key::Page(shard, page), (1, 0));
        judged(&fenced)
    });
    assert_eq!(
        rules,
        [Some(oracles::TAKEOVER_BOUND); 2],
        "one read of the key at the page count, and one of the page below it"
    );
}

/// The fence reads the key at the page count behind its last page write, so the table grants that key only to an
/// incarnation whose rows hold a write of every page below the count. The outage cell's serving restart reached
/// its fence and read that key once. With its writes of the last page below the count taken out of its row, of
/// its actor's whole-run counts and of the window's counts, and its reads of that page and of the key kept, it is
/// past its bound.
///
/// A table that grants the key at the count to every incarnation that reached its fence, whatever it wrote,
/// passes the altered report.
#[test]
fn a_restart_whose_report_holds_no_write_of_a_page_below_the_count_is_not_granted_the_key_at_the_page_count()
 {
    let outage = passing(&Config::restart(1, Cell::Outage));
    let last = incarnations(&outage).len() - 1;
    let of = &incarnations(&outage)[last];
    let shard = crate::net::ownership::Shard::new(SHARD).expect("s3");
    let below = Key::Page(shard, of.pages - 1);
    let sent = |key: Key| {
        let row = of.sent.iter().find(|(held, _)| *held == key);
        row.map_or((0, 0), |(_, sent)| (sent.reads, sent.writes))
    };
    let (reads, writes) = sent(below);
    assert!(reads >= 1 && writes >= 1, "{:?}", of.sent);
    assert_eq!(sent(Key::Page(shard, of.pages)), (1, 0));
    let mut unwritten = outage.clone();
    count_more(&mut unwritten, last, below, &|sent| sent.writes -= writes);
    assert_eq!(judged(&unwritten), Some(oracles::RESTART_HEAL_BOUND));
}

/// The incarnations around the uncommitted takeover bind each target they return: the refused takeover returning a
/// standby target and the serving retake returning one each fail the retake rule, and the standby wait changing the
/// record's attempt count or returning an owner target fails the unknown-takeover rule.
#[test]
fn each_incarnation_of_the_retake_returns_only_the_targets_its_ending_names() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Unknown { commit: false }));
    let altered = |alter: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        alter(&mut report);
        report
    };
    let standby = incarnations(&report).iter().find_map(|of| of.standby);
    let returned = incarnations(&report).iter().find_map(|of| of.returned);
    let refused = altered(&|r| {
        let log = r.degraded.restarts.incarnations.iter_mut();
        let mut refused = log.filter(|of| {
            let unknown = Some(StoreClass::Unknown);
            of.takeover && matches!(of.ending, Ending::Refused { store, .. } if store == unknown)
        });
        refused.next().expect("the refused takeover").standby = standby;
    });
    assert_eq!(judged(&refused), Some(oracles::TAKEOVER_RETAKEN));
    let retake = altered(&|r| {
        let log = r.degraded.restarts.incarnations.iter_mut();
        let mut served = log.filter(|of| of.takeover && matches!(of.ending, Ending::Tenure { .. }));
        served.next_back().expect("the retake").standby = standby;
    });
    assert_eq!(judged(&retake), Some(oracles::TAKEOVER_RETAKEN));
    let waits = |alter: &dyn Fn(&mut Incarnation)| {
        altered(&|r| {
            let mut log = r.degraded.restarts.incarnations.iter_mut();
            alter(
                log.find(|of| of.ending == Ending::Waits)
                    .expect("the standby wait"),
            );
        })
    };
    let moved = waits(&|wait| wait.to = wait.from + 1);
    assert_eq!(judged(&moved), Some(oracles::TAKEOVER_UNKNOWN));
    let owned = waits(&|wait| wait.returned = returned);
    assert_eq!(judged(&owned), Some(oracles::TAKEOVER_UNKNOWN));
}

/// The judgment reads a store window against the script the run played: the restart outage cell's legal report,
/// read as a run whose profile removes its crash episode, with the window numbered as that run's driver numbers it,
/// passes, and numbered at the removed episode's place fails the unscripted rule. The flag beside the played script
/// (`Config::script`) reports a removed aimed reconciler read and nothing else: it is false under each plant that
/// removes the crash episode, true under `ReconcilerReadUnaimed` at the cell the read aims at, and false at another
/// cell, whose script keeps the read.
#[test]
fn a_window_is_read_against_the_episodes_the_run_played() {
    let report = passing(&Config::restart(1, Cell::Outage));
    for plant in [Plant::NoCrashEpisode, Plant::FaultUnarmed] {
        let (script, unaimed) = report.config.hostile(plant, 0).script();
        assert!(script.len() < report.config.script().0.len(), "{plant:?}");
        assert!(!unaimed, "{plant:?}");
    }
    let aimed = Config::reconciler_read(1, true);
    let unaimed = |at: u32| {
        let (script, unaimed) = aimed.hostile(Plant::ReconcilerReadUnaimed, at).script();
        (script.len(), unaimed)
    };
    assert_eq!((aimed.script().0.len(), aimed.script().1), (1, false));
    assert_eq!(unaimed(0), (0, true));
    assert_eq!(unaimed(1), (1, false));
    let played = |episode: usize| {
        let mut unarmed = report.clone();
        unarmed.config = unarmed.config.hostile(Plant::FaultUnarmed, 0);
        let (script, _) = unarmed.config.script();
        assert_eq!(script.len() + 1, report.config.script().0.len());
        unarmed.degraded.windows[0].episode = episode;
        unarmed
    };
    let outage = report.degraded.windows[0].episode;
    assert_eq!(outage, 1);
    assert_eq!(judged(&played(0)), None);
    assert_eq!(judged(&played(1)), Some(oracles::UNSCRIPTED));
}

/// Takes the requests of incarnation `at` of `report` out of its actor's whole-run counts, and each row they leave
/// with no request out of those counts.
fn uncount(report: &mut Report, at: usize) {
    let of = incarnations(report)[at].clone();
    for (key, sent) in of.sent {
        let sum = total(report, of.actor, key);
        sum.reads -= sent.reads;
        sum.writes -= sent.writes;
        sum.stopped -= sent.stopped;
    }
    let totals = &mut report.degraded.restarts.totals;
    totals.retain(|(_, sent)| *sent != Default::default());
}

/// `report` with a copy of the first incarnation of owner process `from` logged at the last round a report can hold
/// under owner process `to`, for the shard of cell `cell`, whose rules of its own shard no cell's judgment reads.
/// The whole-run counts stay as they are, so they hold none of the copy's requests.
fn logged_last(report: &Report, (from, to): (usize, usize), cell: usize) -> Report {
    let mut log = incarnations(report).iter();
    let own = log.find(|of| of.actor == owner_actor(from));
    let mut copied = own.expect("an incarnation of the process").clone();
    let host = report.config.shape.host_of(to).expect("a member");
    let placement = report.shards[cell].placement;
    (copied.actor, copied.host) = (owner_actor(to), host.get());
    (copied.shard, copied.volume) = (placement.shard.get(), placement.volume);
    copied.round = u64::MAX;
    let mut altered = report.clone();
    altered.degraded.restarts.incarnations.push(copied);
    altered
}

/// The whole-run request bound holds the incarnations of the last round a report can hold. In the takeover cell
/// whose unknown compare-and-swap committed, which has no store window, the lineage restart that serves, logged at
/// that round, fails the takeover bound with its requests taken out of the whole-run counts, and again with a page
/// count its record does not hold and forty reads and writes of a page past the record's; with its requests in the
/// whole-run counts it passes.
#[test]
fn the_whole_run_bound_holds_the_incarnations_of_the_last_round_a_report_can_hold() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Unknown { commit: true }));
    let at = incarnations(&report).len() - 1;
    let serving = &incarnations(&report)[at];
    assert_eq!((serving.shard, serving.takeover), (TAKEN, false));
    assert!(served(serving).is_some());
    let mut moved = report.clone();
    moved.degraded.restarts.incarnations[at].round = u64::MAX;
    let mut uncounted = moved.clone();
    uncount(&mut uncounted, at);
    let outside = "the whole run: requests outside an incarnation".to_string();
    assert_eq!(
        oracles::degraded(&uncounted),
        Some(Verdict::Fail(oracles::TAKEOVER_BOUND, outside))
    );
    let mut unplaced = uncounted.clone();
    let shard = crate::net::ownership::Shard::new(TAKEN).expect("s2");
    let past = Key::Page(shard, 7);
    let more = crate::storage::store::sim::Sent {
        reads: 40,
        writes: 40,
        stopped: 0,
    };
    let of = &mut unplaced.degraded.restarts.incarnations[at];
    assert!(of.pages <= 7);
    of.pages = 9999;
    of.sent.push((past, more));
    let placed = format!("round {}: {:?}, 9999 pages", u64::MAX, of.volume);
    assert_eq!(
        oracles::degraded(&unplaced),
        Some(Verdict::Fail(oracles::TAKEOVER_BOUND, placed))
    );
    assert_eq!(judged(&moved), None);
}

/// Every caller of the whole-run bound holds the last round a report can hold: in every restart and takeover cell,
/// with a store window and without one, one more incarnation of another shard logged at that round with no request
/// in the whole-run counts fails the cell's bound, under the judged process and under another host's. A latency
/// cell judges the count of the judged process's incarnations first.
#[test]
fn one_more_incarnation_at_the_last_round_fails_the_bound_of_every_restart_and_takeover_cell() {
    use super::restarting::Takeover;
    // The rule the copy under the judged process fails: the cell's bound, and in a latency cell the count of that
    // process's incarnations, which is judged first.
    let restarted = Cell::ALL.map(|cell| {
        let own = match cell {
            Cell::Latency => oracles::RESTART_LATENCY,
            _ => oracles::RESTART_BOUND,
        };
        let config = Config::restart(1, cell);
        (config, hosts::FAULTED, oracles::RESTART_BOUND, own)
    });
    let taken = Takeover::ALL.map(|cell| {
        let own = match cell {
            Takeover::Latency => oracles::TAKEOVER_LATENCY,
            _ => oracles::TAKEOVER_BOUND,
        };
        let config = Config::takeover(1, cell);
        (config, hosts::TAKER, oracles::TAKEOVER_BOUND, own)
    });
    for (config, member, bound, own) in restarted.into_iter().chain(taken) {
        let name = format!("{:?}", config.scenario);
        let report = run_shared(&config).expect("a run inside the limits");
        assert_eq!(hosts::expected(&report), Verdict::Pass, "{name}");
        // Cell 5's shard is neither cell's judged shard.
        let judged_process = logged_last(&report, (member, member), 5);
        assert_eq!(judged(&judged_process), Some(own), "{name}");
        let other = logged_last(&report, (member, 1), 5);
        assert_eq!(judged(&other), Some(bound), "{name}");
    }
}

/// `report`, the takeover outage cell's, with one more incarnation of the taker's process for the taken shard logged
/// after the takeover that serves, in that takeover's round, which lies in the first recovery window: a run of the
/// process that ended `ending` under the record the takeover left, with no command and no target, and `sent` as its
/// requests, each a key with its reads and writes, counted in the first recovery window and over the whole run.
fn waiting_after(report: &Report, ending: Ending, sent: &[(Key, (u64, u64))]) -> Report {
    let serving = *takeovers(report).last().expect("a takeover of s2");
    let (rounds, _) = report.degraded.windows[0]
        .first()
        .expect("a first recovery window");
    assert!(serving.takeover && served(serving).is_some());
    assert!(rounds.contains(&serving.round), "{rounds:?}");
    let waiting = Incarnation {
        takeover: false,
        from: serving.to,
        returned: None,
        standby: None,
        replied: None,
        replied_version: None,
        wrote_version: None,
        sent: Vec::new(),
        commands: Vec::new(),
        ending,
        ..serving.clone()
    };
    let mut altered = report.clone();
    altered.degraded.restarts.incarnations.push(waiting);
    let at = incarnations(&altered).len() - 1;
    for (key, more) in sent {
        send_more(&mut altered, at, *key, *more);
    }
    altered
}

/// An incarnation whose role read returned a waiting role sent that role read alone: at most one read of its
/// volume record and one of its shard record, no write and no request of another key. In the takeover outage cell,
/// one more incarnation of the taker's process that ended as a standby's wait, or as an unnamed host's, passes with
/// those two reads, and fails the heal bound with four reads of its volume record, with a second read of either
/// record, with a write of its shard record and with a read of a coverage page. It passes with the one read of its
/// volume record alone, and fails the heal bound once that read is counted as stopped: a stopped read failed, and
/// an incarnation whose role read failed did not wait.
#[test]
fn an_incarnation_that_waits_sends_no_more_than_its_role_read() {
    use super::restarting::Takeover;
    let report = passing(&Config::takeover(1, Takeover::Outage));
    let cell = &report.shards[hosts::TAKEN];
    let volume = Key::Volume(cell.placement.volume);
    let record = Key::Shard(cell.placement.shard);
    let page = Key::Page(cell.placement.shard, 0);
    let role_read = [(volume, (1, 0)), (record, (1, 0))];
    let over: [&[(Key, (u64, u64))]; 5] = [
        &[(volume, (4, 0))],
        &[(volume, (2, 0)), (record, (1, 0))],
        &[(volume, (1, 0)), (record, (2, 0))],
        &[(volume, (1, 0)), (record, (1, 1))],
        &[(volume, (1, 0)), (record, (1, 0)), (page, (1, 0))],
    ];
    for ending in [Ending::Waits, Ending::Unnamed] {
        let waited = waiting_after(&report, ending.clone(), &role_read);
        assert_eq!(judged(&waited), None, "{ending:?}");
        for sent in over {
            let stormed = waiting_after(&report, ending.clone(), sent);
            assert_eq!(
                judged(&stormed),
                Some(oracles::TAKEOVER_HEAL_BOUND),
                "{ending:?} {sent:?}"
            );
        }
        let mut stopped = waiting_after(&report, ending.clone(), &[(volume, (1, 0))]);
        assert_eq!(judged(&stopped), None, "{ending:?}");
        let at = incarnations(&stopped).len() - 1;
        stop_more(&mut stopped, at, volume);
        assert_eq!(
            judged(&stopped),
            Some(oracles::TAKEOVER_HEAL_BOUND),
            "{ending:?} stopped"
        );
    }
}

/// Moves the last tenure `shard` activated in `report` to `host`: its activation, and the owner of every version of
/// the shard's record at that tenure's attempt count, so one host owns the attempt and a version authorizes the
/// activation.
fn activated_by(report: &mut Report, shard: u32, host: Host) {
    let mut activations = report.evidence.activations.iter_mut();
    let last = activations.rfind(|(of, ..)| of.get() == shard);
    let (_, tenure, by, _) = last.expect("an activation of the shard");
    *by = host;
    let attempts = tenure.a / 2;
    let mut histories = report.evidence.histories.iter_mut();
    let (_, records) = histories
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's history");
    let named = records
        .iter_mut()
        .filter(|record| u64::from(record.attempts) == attempts);
    named.for_each(|record| record.owner = host);
}

/// Alters `report` to the evidence of a run in which `shard` activated one more tenure on its owner's host between
/// its boot and its first logged incarnation, read with that tenure in the boot's place: the record history holds
/// one more version of the boot's record, one attempt above it, and every later version one attempt higher; the
/// activations hold that tenure first and every later tenure one attempt higher, with no row for the boot; and each
/// incarnation of the shard read, left and returned one attempt higher.
fn boot_unlogged(report: &mut Report, shard: u32) {
    let mut histories = report.evidence.histories.iter_mut();
    let (_, records) = histories
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's history");
    let boot = records[0].attempts + 1;
    let last = records.iter().rposition(|record| record.attempts == boot);
    let last = last.expect("the boot's record");
    let mut unlogged = records[last];
    unlogged.attempts += 1;
    for record in &mut records[last + 1..] {
        record.attempts += 1;
    }
    records.insert(last + 1, unlogged);
    let activations = report.evidence.activations.iter_mut();
    for (_, tenure, _, _) in activations.filter(|(of, ..)| of.get() == shard) {
        tenure.a += 2;
    }
    let incarnations = report.degraded.restarts.incarnations.iter_mut();
    for of in incarnations.filter(|of| of.shard == shard) {
        (of.from, of.to) = (of.from + 1, of.to + 1);
        for target in [of.returned.as_mut(), of.standby.as_mut()]
            .into_iter()
            .flatten()
        {
            target.attempts += 1;
        }
        if let Some(replied) = of.replied.as_mut() {
            replied.attempts += 1;
        }
        match &mut of.ending {
            Ending::Tenure { tenure, .. } => tenure.a += 2,
            Ending::Refused {
                held: Some(held), ..
            } => held.a += 2,
            _ => {}
        }
    }
}

/// Asserts, for the report of `config` and the shard of its cell `cell`, that the shard's last activation with its
/// record's versions at that attempt moved to another host fails the rule `minted` at that tenure, on a host that
/// neither owns the shard nor stands by for it and on the one of the shard's seeded owner and standby that did not
/// return the tenure; that the evidence of one more tenure the shard activated before its first logged
/// incarnation, read as the boot, fails `minted` at the boot; and that the shard's first record under another
/// shard's name, with its attempt count kept, seeds no boot, so the report fails `minted` at the boot.
fn minted_by_host_and_by_boot(config: &Config, cell: usize, minted: &'static str) {
    let report = run_shared(config).expect("a run inside the limits");
    assert_eq!(hosts::expected(&report), Verdict::Pass);
    assert_eq!(judged(&report), None);
    let shard = report.shards[cell].placement.shard.get();
    let last = *activated_on(&report, shard).last().expect("a tenure");
    let mut activations = report.evidence.activations.iter();
    let by = activations.find(|(of, tenure, _, _)| (of.get(), *tenure) == (shard, last));
    let by = by.expect("the tenure's activation").2;
    let other = report.config.shape.host_of(1).expect("H1");
    let placed = [report.shards[cell].owner, report.shards[cell].standby];
    let hosts: Vec<Host> = [other].into_iter().chain(placed).collect();
    let hosts: Vec<Host> = hosts.into_iter().filter(|host| *host != by).collect();
    assert_eq!(hosts.len(), 2);
    for host in hosts {
        let mut moved = report.clone();
        activated_by(&mut moved, shard, host);
        let place = format!("shard {shard} {last:?}");
        assert_eq!(failed_at(&moved), (minted, place), "on {host:?}");
    }
    let mut unlogged = report.clone();
    boot_unlogged(&mut unlogged, shard);
    let (rule, place) = failed_at(&unlogged);
    assert_eq!(rule, minted);
    assert!(place.starts_with(&format!("shard {shard} boot")), "{place}");
    let mut placed = report.shards.iter().map(|other| other.placement.shard);
    let other = placed.find(|other| other.get() != shard);
    let mut misfiled = report.clone();
    let mut histories = misfiled.evidence.histories.iter_mut();
    let (_, records) = histories
        .find(|(of, _)| of.get() == shard)
        .expect("the shard's history");
    records[0].shard = other.expect("another shard of the shape");
    let (rule, place) = failed_at(&misfiled);
    assert_eq!(rule, minted);
    assert!(place.starts_with(&format!("shard {shard} boot")), "{place}");
}

/// A tenure a restart cell's shard activated after its boot is one a restart returned on the activation's host, and
/// the boot is the tenure one attempt above the shard's first record, in the stale-current-read cell, whose
/// judgment reads the served tenure's activation nowhere else.
#[test]
fn a_restart_cell_s_activations_name_the_boot_above_the_first_record_and_the_host_that_returned_each()
 {
    let config = Config::restart(1, Cell::StaleCurrentRead);
    minted_by_host_and_by_boot(&config, hosts::FAULTED, oracles::RESTART_MINTED);
}

/// A tenure a takeover cell's shard activated after its boot is one its taker returned on the activation's host,
/// and the boot is the tenure one attempt above the shard's first record, in the latency cell, whose judgment reads
/// the served tenure's activation nowhere else.
#[test]
fn a_takeover_cell_s_activations_name_the_boot_above_the_first_record_and_the_host_that_returned_each()
 {
    let config = Config::takeover(1, super::restarting::Takeover::Latency);
    minted_by_host_and_by_boot(&config, hosts::TAKEN, oracles::TAKEOVER_MINTED);
}

/// A restart cell's other shards are every shard of its shape but the restarting one. The report of the cell whose
/// step-1 record read fails, which holds no store window, with its last shard missing a GET fails the others rule;
/// the same report with that shard's row cut, and with the row before it in that row's place, judges that shard
/// nowhere and fails the shard-rows rule.
#[test]
fn a_restart_report_with_a_shard_row_cut_or_repeated_fails_the_shard_rows_rule() {
    let report = passing(&Config::restart(1, Cell::RecordReadFails));
    assert!(report.degraded.windows.is_empty());
    let last = report.shards.len() - 1;
    assert_eq!(report.shards.len(), report.config.shape.shards as usize);
    assert_ne!(report.shards[last].placement.shard.get(), SHARD);
    assert_ne!(report.shards[last - 1].placement.shard.get(), SHARD);
    let mut missed = report.clone();
    missed.shards[last].neighbour.offered += 1;
    assert_eq!(judged(&missed), Some(oracles::RESTART_OTHERS));
    let mut cut = missed.clone();
    cut.shards.pop();
    assert_eq!(judged(&cut), Some(oracles::SHARD_ROWS));
    let mut repeated = missed.clone();
    repeated.shards[last] = repeated.shards[last - 1].clone();
    assert_eq!(judged(&repeated), Some(oracles::SHARD_ROWS));
}

/// The outage cell's script crashes its host in the round the store window fires and returns it
/// [`DOWN_ROUNDS`](super::restarting::DOWN_ROUNDS) rounds later, where the first refused restart runs, and the
/// fleet reruns a refused restart a round later until the heal. A report that keeps the last refused restart
/// alone, and one that keeps every refused restart but the first, each with the others out of the log, of the
/// window's counts, of the whole-run counts and of the hosts' count of reruns, pass the cell's judgment and leave
/// the refused-restart witness unreached.
#[test]
fn the_refused_restarts_of_an_outage_start_where_the_cell_s_host_returns() {
    let outage = passing(&Config::restart(1, Cell::Outage));
    let refused: Vec<usize> = (own_at(&outage).into_iter())
        .filter(|&at| served(&incarnations(&outage)[at]).is_none())
        .collect();
    assert!(refused.len() >= 3, "{refused:?}");
    let returned = window(&outage).fired + super::restarting::DOWN_ROUNDS;
    assert_eq!(incarnations(&outage)[refused[0]].round, returned);
    assert_eq!(unrun(&outage), None);
    // The report with the refused restarts before the `from`th out of every record that holds them.
    let kept_from = |from: usize| {
        let mut report = outage.clone();
        let mut cut = vec![refused[from]];
        cut.extend(&refused[..from]);
        keep_first(&mut report, &cut);
        report.hosts.refused_reruns -= from as u32;
        report
    };
    for from in [refused.len() - 1, 1] {
        let late = kept_from(from);
        let first = restarts(&late)[0].round;
        assert_eq!(first, returned + from as u64);
        assert_eq!(judged(&late), None, "from round {first}");
        assert_eq!(unrun(&late), Some(hosts::RESTART_REFUSED), "{first}");
    }
}

/// In the cell whose old host returns, an incarnation of H0 for a shard H3 took over, with the shard's two tenures
/// at or below the record it read: the boot tenure on H0 and then H3's tenure.
fn inheriting(returning: &Report) -> (&Incarnation, Tenure, Tenure) {
    let below = |of: &Incarnation| {
        let read = 2 * u64::from(of.from);
        let rows = returning.evidence.activations.iter();
        let rows = rows.filter(|(shard, at, _, _)| shard.get() == of.shard && at.a <= read);
        let rows = rows.map(|(_, at, host, _)| (*at, host.get()));
        rows.collect::<Vec<_>>()
    };
    let mut waits = incarnations(returning).iter();
    let of = waits.find(|of| match below(of)[..] {
        [(boot, own), (taken, other)] => own == of.host && other != own && boot.a < taken.a,
        _ => false,
    });
    let of = of.expect("an incarnation of the old host for a shard another host took over");
    let (boot, taken) = (below(of)[0].0, below(of)[1].0);
    assert_eq!(boot.g, taken.g, "premise: one generation");
    (of, boot, taken)
}

/// A restart inherits its shard from another host's session when the latest tenure the shard activated at or below
/// the record it read ran on another host, by the tenures and whatever the order of the report's activation rows.
/// In the cell whose old host returns, H0's incarnation for a shard H3 took over read the record of H3's tenure,
/// and the shard's activations at or below it are its boot tenure on H0 and then H3's tenure: the incarnation
/// inherits the shard, and it does so too in the report with the boot tenure's row moved behind H3's, which the
/// cell's judgment passes.
#[test]
fn a_restart_inherits_from_the_latest_tenure_below_its_record_whatever_the_order_of_the_rows() {
    let returning = passing(&Config::successive(1, successive::Cell::Returning));
    let (of, boot, _) = inheriting(&returning);
    assert!(oracles::inherits(&returning, of));
    let mut reordered = returning.clone();
    let rows = &mut reordered.evidence.activations;
    let at = rows
        .iter()
        .position(|(shard, at, _, _)| shard.get() == of.shard && *at == boot);
    let row = rows.remove(at.expect("the boot tenure's row"));
    rows.push(row);
    assert_eq!(judged(&reordered), None);
    assert!(oracles::inherits(&reordered, of));
}

/// A tenure lies at or below the record a restart read by generation and then by attempt: the next generation
/// starts its attempt count at zero, so a tenure of a later generation holds a low attempt and stands above the
/// record. In the cell whose old host returns, with H3's tenure moved to the next generation at the boot tenure's
/// attempt, the one tenure at or below the record H0's incarnation read is the boot tenure on H0, and the
/// incarnation inherits nothing. With every record at the attempt count it read moved to that generation too,
/// H3's tenure lies below the record again and the incarnation inherits the shard.
#[test]
fn a_restart_inherits_from_no_tenure_of_a_generation_above_the_record_it_read() {
    let returning = passing(&Config::successive(1, successive::Cell::Returning));
    let (of, boot, taken) = inheriting(&returning);
    let next = Tenure {
        g: taken.g + 1,
        a: boot.a,
    };
    let mut later = returning.clone();
    let mut rows = later.evidence.activations.iter_mut();
    let row = rows.find(|(shard, at, _, _)| shard.get() == of.shard && *at == taken);
    row.expect("the taking host's tenure").1 = next;
    assert!(!oracles::inherits(&later, of));
    let mut read = later.clone();
    let mut histories = read.evidence.histories.iter_mut();
    let (_, records) = histories
        .find(|(shard, _)| shard.get() == of.shard)
        .expect("the shard's history");
    let records = records.iter_mut();
    let records = records.filter(|record| record.attempts == of.from);
    let generation = crate::net::ownership::ShardGeneration::new(next.g);
    let generation = generation.expect("a generation");
    let mut moved = 0;
    for record in records {
        record.generation = generation;
        moved += 1;
    }
    assert!(moved >= 1, "the record the incarnation read");
    assert!(oracles::inherits(&read, of));
}

/// A restart read a record of its shard's history that holds the attempt count it read with its own volume and
/// page count, and it inherits by that record's generation. In the cell whose old host returns, with H3's tenure
/// in the next generation at the boot tenure's attempt and the history holding the attempt count H0's incarnation
/// read in both generations, the later one under another volume, the incarnation inherits nothing, and the same
/// incarnation under that other volume inherits the shard from H3's tenure. Where the history holds the count in
/// both generations under the incarnation's own volume, it names no one generation the incarnation read, and the
/// incarnation inherits nothing in the report as the cell left its activations.
#[test]
fn a_restart_inherits_by_the_generation_of_the_record_that_holds_its_volume() {
    let returning = passing(&Config::successive(1, successive::Cell::Returning));
    let (of, boot, taken) = inheriting(&returning);
    let next = crate::net::ownership::ShardGeneration::new(taken.g + 1).expect("a generation");
    let mut placed = returning.shards.iter().map(|cell| cell.placement.volume);
    let other = placed.find(|volume| *volume != of.volume);
    let other = other.expect("another shard's volume");
    // `report` with one more record at the attempt count the incarnation read, behind the first such record: that
    // record in the next generation under `volume`.
    let twice = |report: &Report, volume| {
        let mut report = report.clone();
        let mut histories = report.evidence.histories.iter_mut();
        let (_, records) = histories
            .find(|(shard, _)| shard.get() == of.shard)
            .expect("the shard's history");
        let at = records.iter().position(|record| record.attempts == of.from);
        let at = at.expect("the record the incarnation read");
        let read = (records[at].active, records[at].pages.get());
        assert_eq!(read, (of.volume, of.pages));
        let later = crate::failover::records::ShardRecord {
            generation: next,
            active: volume,
            ..records[at]
        };
        records.insert(at + 1, later);
        report
    };
    let mut later = returning.clone();
    let mut rows = later.evidence.activations.iter_mut();
    let row = rows.find(|(shard, at, _, _)| shard.get() == of.shard && *at == taken);
    row.expect("the taking host's tenure").1 = Tenure {
        g: next.get(),
        a: boot.a,
    };
    let flipped = twice(&later, other);
    assert!(!oracles::inherits(&flipped, of));
    let moved = Incarnation {
        volume: other,
        ..of.clone()
    };
    assert!(oracles::inherits(&flipped, &moved));
    assert!(oracles::inherits(&returning, of));
    assert!(!oracles::inherits(&twice(&returning, of.volume), of));
}

/// A shard's boot tenure is of its first record's generation: the boot bumps that record's attempt count and keeps
/// its generation, and the next generation starts its attempt count at zero. The report of the cell whose step-1
/// record read fails, with every record of its last shard after the first and that shard's one activation moved to
/// the next generation, holds no boot of the first record's generation and fails the others rule at that shard.
#[test]
fn a_boot_tenure_of_another_generation_than_the_shard_s_first_record_is_no_boot() {
    let report = passing(&Config::restart(1, Cell::RecordReadFails));
    let last = report.shards.len() - 1;
    let shard = report.shards[last].placement.shard;
    assert_ne!(shard.get(), SHARD);
    let mut later = report.clone();
    let mut histories = later.evidence.histories.iter_mut();
    let (_, records) = histories
        .find(|(of, _)| *of == shard)
        .expect("the shard's history");
    assert!(records.len() >= 2, "a record of the boot");
    let next = records[0].generation.get() + 1;
    let generation = crate::net::ownership::ShardGeneration::new(next).expect("a generation");
    for record in &mut records[1..] {
        record.generation = generation;
    }
    let activations = later.evidence.activations.iter_mut();
    let mut activations = activations.filter(|(of, ..)| *of == shard);
    let (_, tenure, _, _) = activations.next().expect("the boot tenure's activation");
    tenure.g = next;
    assert!(activations.next().is_none(), "one activation");
    let place = format!("shard {}", shard.get());
    assert_eq!(failed_at(&later), (oracles::RESTART_OTHERS, place));
}

/// The outage cell's host is down until [`DOWN_ROUNDS`](super::restarting::DOWN_ROUNDS) rounds after the window
/// fires, so no restart of its shard runs ahead of that round. The report with one more refused restart a round
/// ahead of the host's return, counted in the window's counts, in the whole-run counts and in the hosts' count of
/// reruns, fails the rerun rule by its return, which lies behind that restart; with the return logged a round
/// early too it passes the cell's judgment, and leaves the refused-restart witness unreached.
#[test]
fn a_refused_restart_ahead_of_the_host_s_return_leaves_the_refused_restart_witness_unreached() {
    let outage = passing(&Config::restart(1, Cell::Outage));
    let mut refused = own_at(&outage).into_iter();
    let first = refused.find(|&at| served(&incarnations(&outage)[at]).is_none());
    let first = first.expect("a refused restart");
    let returned = window(&outage).fired + super::restarting::DOWN_ROUNDS;
    assert_eq!(incarnations(&outage)[first].round, returned);
    assert_eq!(outage.degraded.restarts.boots, [returned]);
    let mut ahead = outage.clone();
    let mut early = incarnations(&ahead)[first].clone();
    let [(key, sent)] = early.sent[..] else {
        panic!("one request: {:?}", early.sent);
    };
    assert_eq!((sent.reads, sent.writes, sent.stopped), (1, 0, 1));
    early.round = returned - 1;
    early.sent.clear();
    ahead.degraded.restarts.incarnations.insert(first, early);
    send_more(&mut ahead, first, key, (1, 0));
    stop_more(&mut ahead, first, key);
    ahead.hosts.refused_reruns += 1;
    assert!(rerun_place(&ahead).starts_with("returns at rounds"));
    ahead.degraded.restarts.boots[0] = returned - 1;
    assert_eq!(judged(&ahead), None);
    assert_eq!(unrun(&ahead), Some(hosts::RESTART_REFUSED));
}
