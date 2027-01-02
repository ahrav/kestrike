//! The turn-down of a takeover's last shard read through the incarnation's driver: what the standby's exit hands
//! its host, what the host's agent seals of it, what the alarm catalog reads of the seal, and what the next
//! incarnation of the host does over the same store and the same watermark log.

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

/// The held takeover reaches the report that the alarm reads. C's takeover is turned down at its last read over
/// a record with no suffix, and its incarnation ends held at the tenure of its own write. The end hands the
/// host a final status of that hold, and the status carries the diagnostic entry of this one turn-down: role
/// `owner`, phase `held`, the tenure of C's own write, and a recovery part of kind `takeover` that reads
/// `records` of the store class `successor` with the next step `hold`. The host's agent seals that entry, the
/// report's reader takes the seal, and the catalog's row `hold-store` fires on it.
///
/// The entry is the one the exit handed over: a standby's end that hands its host no final status fails where
/// the cell is read, and a report that admits no held diagnostic of kind `takeover` fails at the seal.
#[test]
fn a_takeover_turned_down_at_its_last_read_hands_its_held_entry_to_the_report_that_hold_store_reads()
 {
    let (world, link, log) = (World::fenced(), Link::default(), MemLog::default());
    let own = own_tenure(&shard_now(&world.store));
    let ran = turned_down(&world, &link, &log);
    let ending = ran.ending.expect("the held takeover ends the incarnation");
    assert_eq!(ending.exit, Exit::Held { recovery: own });
    let check =
        crate::failover::takeover::Check::Records(StoreError::Successor(SuccessorRule::Ancestry));
    assert_eq!(ending.open, Opening::Refused(Cause::Takeover(check)));
    assert!(
        ending.unpublished.is_none(),
        "the cell takes what the end hands over"
    );
    let last = last_status(&link);
    let handed = last.filter(|status| status.phase == Phase::Held);
    assert!(
        handed.is_some(),
        "the standby's exit handed its host no held status: the cell holds the phase {:?}",
        last.map(|status| status.phase)
    );
    let last = handed.unwrap();
    assert_eq!((last.ended, last.target), (Some(Label::Held), Some(own)));
    let entry = last.entry.expect("the held status carries its entry");
    let (mut agent, placement) = agent_on(c_host(), b_host());
    let Sealed { entries, .. } = turned((&mut agent, &placement), &world.store, STATUS_US, &[last]);
    assert_eq!(
        entries,
        [entry],
        "the agent seals the entry the exit handed over"
    );
    let sealed = entries[0];
    assert_eq!(
        (sealed.role, sealed.phase, sealed.ended, sealed.tenure),
        (
            Some(RecordedRole::Owner),
            Some(Phase::Held),
            Some(Label::Held),
            held_tenure(own)
        )
    );
    let part = sealed.recovery;
    assert_eq!(
        (part.kind, part.outcome, part.check, part.next, part.store),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Records),
            Some(RecoveryNext::Hold),
            Some(StoreClass::Successor)
        )
    );
    assert_eq!(
        fired_on_entries("hold-store", &[sealed]),
        1,
        "the catalog's row fires on the sealed entry"
    );
}

/// The hold reaches the host's next incarnations. Behind C's takeover that was turned down over a record with
/// no suffix, each of the next three incarnations of C reads the restart role, over the same store and the same
/// watermark log, and is started with the exit label `held` as the supervisor starts it. Each ends held at the
/// tenure the takeover wrote, with no bump, no write to the store and no device command, and hands its host a
/// final status whose entry `hold-store` fires on: kind `restart`, `records` of the store class `successor`,
/// next `hold`.
///
/// An incarnation that judges the record by itself alone bumps, opens warm over the shortened ancestry and
/// serves to its stop: it fails the assertion of the exit. A hold that its first judgment spends fails at the
/// second incarnation.
#[test]
fn the_incarnation_behind_a_takeover_turned_down_over_a_lost_suffix_holds_with_no_bump() {
    let (world, link, log) = (World::fenced(), Link::default(), MemLog::default());
    let own = own_tenure(&shard_now(&world.store));
    let ran = turned_down(&world, &link, &log);
    let ending = ran.ending.expect("the held takeover ends the incarnation");
    assert_eq!(ending.exit, Exit::Held { recovery: own });
    let stood = shard_now(&world.store);
    let issued = commands(&world.registry).len();

    for child in 3..6 {
        let next = Link::default();
        let restart = Drive {
            holder: c_holder(),
            run: run(child),
            ended: Some(Label::Held),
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
        let part = entry.recovery;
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
        let (mut agent, placement) = agent_on(c_host(), b_host());
        let Sealed { entries, .. } =
            turned((&mut agent, &placement), &world.store, STATUS_US, &[last]);
        assert_eq!(entries, [entry], "run {child}");
        assert_eq!(fired_on_entries("hold-store", &entries), 1, "run {child}");
    }
}
