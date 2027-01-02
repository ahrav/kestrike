//! The turn-down of a takeover's last shard read through the incarnation's driver, along its whole road: how the
//! standby's incarnation ends, what the next incarnations of the host do over the same store and the same
//! watermark log, what their ends hand the host, what the host's agent seals of it and what the alarm catalog
//! reads of the seal.

use super::early_end::{Sealed, turned};
use super::standby::{c_holder, nominated, witness_of};
use super::*;
use crate::failover::records::{Ancestry, SuccessorRule};
use crate::failover::report::RecordedRole;
use crate::failover::report::alarm_tests::fired_on_entries;
use crate::failover::report::held_tenure;
use crate::failover::takeover::tests::taken;
use crate::host::Inbound;

/// C's takeover through the driver over the fenced warm volume, with the host's watermark log `log`. A writer
/// outside the product replaces the shard record in the connect, the takeover's first device step, which stands
/// behind its acknowledged write: the record keeps C's tenure and every member but its suffix.
fn turned_down(world: &World, link: &Link, log: &MemLog) -> Ran {
    let committed = taken(&shard_now(&world.store), c_host());
    assert!(
        (committed.ancestry.as_slice().iter()).any(|suffix| suffix.end > committed.cut),
        "premise: the committed record holds a suffix that ends above its cut"
    );
    let witness = witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let store = world.store.clone();
    let drive = Drive {
        connecting: Box::new(move || {
            rewrite(&store, |record| {
                assert_eq!(record, committed, "the connect stands behind the write");
                ShardRecord {
                    ancestry: Ancestry::default(),
                    ..record
                }
            });
        }),
        log: log.clone(),
        ..nominated(&mut deliver)
    };
    incarnation(world, link, drive)
}

/// The tenure of C's own write over the fixture's record.
fn own_tenure(seeded: &ShardRecord) -> Target {
    Target::of(&taken(seeded, c_host()))
}

/// The last status the link's cell holds, behind every status ahead of it: the cell gives a final status
/// behind the one its first slot holds.
fn last_status(link: &Link) -> Option<Status> {
    std::iter::from_fn(|| link.status.take()).last()
}

/// The whole road of a takeover that is turned down at its last read. C's takeover is turned down over a record
/// with no suffix, behind its own acknowledged write. A takeover ends in the restart or in the stop and never in
/// a hold: its incarnation ends as a rerun, refused at `records` of the successor rule of the ancestry, and
/// hands its host no final held status. Each of the next three incarnations of C is started with the label of
/// the end ahead of it, reads the restart role over the same store and the same watermark log, and is held by
/// the record that the takeover kept: it ends held at the tenure the takeover wrote, with no bump, no write to
/// the store and no device command, and hands its host a final status with the restart's own entry: role
/// `owner`, phase `held`, and a recovery part of kind `restart` that reads `records` of the store class
/// `successor` with the next step `hold`. The host's agent seals that entry, and the catalog's row `hold-store`
/// fires on it.
///
/// A takeover that ends held fails the assertion of its exit. A next incarnation that judges the record by
/// itself alone bumps, opens warm over the shortened ancestry and serves to its stop: it fails the assertion of
/// its exit. A hold that the first judgment spends fails at the second incarnation. A restart's end that hands
/// its host no final status fails where the cell is read.
#[test]
fn a_takeover_turned_down_at_its_last_read_ends_as_a_rerun_and_the_restarts_behind_it_hold_with_the_entry_that_hold_store_reads()
 {
    let (world, link, log) = (World::fenced(), Link::default(), MemLog::default());
    let own = own_tenure(&shard_now(&world.store));
    let ran = turned_down(&world, &link, &log);
    let taken_over = ran
        .ending
        .expect("the refused takeover ends the incarnation");
    assert_eq!(taken_over.exit, Exit::Rerun(Rerun::Takeover));
    let check =
        crate::failover::takeover::Check::Records(StoreError::Successor(SuccessorRule::Ancestry));
    assert_eq!(taken_over.open, Opening::Refused(Cause::Takeover(check)));
    let handed = last_status(&link).filter(|status| status.phase == Phase::Held);
    assert_eq!(
        handed.map(|status| status.ended),
        None,
        "the takeover's end hands its host no held status"
    );
    let stood = shard_now(&world.store);
    assert_eq!(Target::of(&stood), own, "the record stands at C's tenure");
    let issued = commands(&world.registry).len();

    let mut ahead = taken_over.exit;
    for child in 3..6 {
        let next = Link::default();
        let restart = Drive {
            holder: c_holder(),
            run: run(child),
            ended: Some(Label::from(&ahead)),
            log: log.clone(),
            ..Drive::plain()
        };
        let again = incarnation(&world, &next, restart);
        let ending = again.ending.expect("C's next incarnation ends");
        assert_eq!(
            ending.exit,
            Exit::Held { recovery: own },
            "run {child}: C's incarnation opened {:?} over the record its takeover turned down, which now holds \
             E = {}",
            ending.open,
            shard_now(&world.store).attempts
        );
        assert_eq!(ending.role, Some(Role::Restart), "run {child}");
        assert_eq!(shard_now(&world.store), stood, "run {child}: no bump");
        let sent: Vec<Request> = (again.before_stop.into_iter())
            .chain(again.recorder.take())
            .collect();
        assert!(
            sent.iter()
                .all(|request| matches!(request, Request::Read(_))),
            "run {child}: no write to the store: {sent:?}"
        );
        assert_eq!(
            commands(&world.registry).len(),
            issued,
            "run {child}: no device command"
        );
        assert!(ending.unpublished.is_none(), "run {child}");
        let last = last_status(&next).expect("the cell took the held status");
        assert_eq!(
            (last.phase, last.ended, last.target),
            (Phase::Held, Some(Label::Held), Some(own)),
            "run {child}"
        );
        let entry = last.entry.expect("the held status carries its entry");
        let (mut agent, placement) = agent_on(c_host(), b_host());
        let Sealed { entries, .. } =
            turned((&mut agent, &placement), &world.store, STATUS_US, &[last]);
        assert_eq!(
            entries,
            [entry],
            "run {child}: the agent seals the entry the end handed over"
        );
        let sealed = entries[0];
        assert_eq!(
            (sealed.role, sealed.phase, sealed.ended, sealed.tenure),
            (
                Some(RecordedRole::Owner),
                Some(Phase::Held),
                Some(Label::Held),
                held_tenure(own)
            ),
            "run {child}"
        );
        let part = sealed.recovery;
        assert_eq!(
            (part.kind, part.outcome, part.check, part.next, part.store),
            (
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::Records),
                Some(RecoveryNext::Hold),
                Some(StoreClass::Successor)
            ),
            "run {child}"
        );
        assert_eq!(
            fired_on_entries("hold-store", &entries),
            1,
            "run {child}: the catalog's row fires on the sealed entry"
        );
        ahead = ending.exit;
    }
}
