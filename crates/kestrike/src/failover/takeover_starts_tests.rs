//! The turn-down of a takeover's last shard read across the starts of its host. Each case runs C's takeover and
//! the next start of C, a same-host restart, on one store and over one watermark log: the log is what a host keeps
//! between its processes, so the second client opens over what the first one left. The reservation table is one
//! as well, so the restart finds the pair that the takeover's preempt left holding.

use super::tests::{
    BehindVolumeRead, Card, Reservation, a_holds_c_registered, c_host, c_pair, card_after_cas,
    fence_owner, holder_of, rewrite, shard_record, stored_c, taken, takeover_of, with_c,
};
use super::*;
use crate::failover::records::{Ancestry, SuccessorRule};
use crate::failover::report::{
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass,
};
use crate::failover::restart::tests::{self as restart_tests, FULL, shard_now};
use crate::failover::restart::{Refused as Held, Restarted};
use crate::storage::store::Client;
use crate::storage::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use crate::storage::store_tests::shard;
use std::cell::RefCell;
use std::rc::Rc;

/// What one host holds between its starts, and the store and the controller it shares with the fleet.
struct Starts {
    store: Shared,
    log: MemLog,
    reservation: Rc<RefCell<Reservation>>,
}

/// The record that C's compare-and-swap commits over the fixture's record.
fn committed() -> ShardRecord {
    taken(&shard_record(), c_host())
}

/// `record` with no suffix and every other member kept, the named checkpoint and its cut among them.
fn without_suffix(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        ancestry: Ancestry::default(),
        ..record
    }
}

/// C's takeover over the fixture's record, through a client over the host's log. Where `replace` is given, a
/// writer outside the product puts `replace` of the committed record in place at Report #2, behind the
/// takeover's own write. With `invalidated`, the last page the record counts stands above its first version, with
/// a fence of the predecessor's session and one entry.
fn taken_over(
    replace: Option<fn(ShardRecord) -> ShardRecord>,
    invalidated: bool,
) -> (Result<Restarted, Refused>, Starts) {
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    if invalidated {
        let earlier = restart_tests::session_at_attempt(&shard_record(), shard_record().attempts);
        restart_tests::invalidated_on_the_last_page(&store, earlier);
    }
    let reservation = a_holds_c_registered();
    let mut card = card_after_cas(&store, c_pair(), c_host(), &reservation);
    if let Some(replace) = replace {
        let stored = store.clone();
        card.on_second = Some(Box::new(move || rewrite(&stored, replace)));
    }
    let log = MemLog::default();
    let mut taking = Client::open(store.clone(), log.clone()).unwrap();
    let result = takeover_of(&store, c_host()).run(&mut taking, &stored_c(), &mut card);
    assert_eq!(card.log, FULL, "the takeover ran to its last read");
    let host = Starts {
        store,
        log,
        reservation,
    };
    (result, host)
}

/// C's takeover turned down at its last read over `replace` of the record its own write committed: it refuses
/// `Records` of the successor rule `rule` with its own tenure as the recovery tenure, so its next step is the
/// same-host restart. `invalidated` is [`taken_over`]'s.
fn turned_down(
    replace: fn(ShardRecord) -> ShardRecord,
    rule: SuccessorRule,
    invalidated: bool,
) -> Starts {
    let (result, host) = taken_over(Some(replace), invalidated);
    let refused = result.expect_err("the last read's record is no successor of the committed one");
    let own = Target::of(&committed());
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (Check::Records(StoreError::Successor(rule)), Some(own))
    );
    assert!(
        refused.restarts(),
        "the turn-down names the same-host restart"
    );
    assert_eq!(
        shard_now(&host.store),
        replace(committed()),
        "the replaced record stands at C's tenure"
    );
    host
}

/// The next start of C: its same-host restart through a new client over the host's log, with the requests that
/// client sent the store and the commands of its device.
fn next_start(host: &Starts) -> (Result<Restarted, Held>, Vec<Request>, Vec<&'static str>) {
    let recorder = Recorder::new(&host.store);
    let mut client = Client::open(recorder.clone(), host.log.clone()).unwrap();
    let mut card = Card::new(c_pair(), &host.reservation);
    let result = restart_tests::restart_of(shard(), holder_of(c_host())).run(
        &mut client,
        &stored_c(),
        &mut card,
    );
    (result, recorder.take(), card.log)
}

/// The start holds at the tenure of `turned`, the record the takeover turned down: it refuses with no flip and
/// that tenure as its hint, reads `records` of the store class `successor` with the next step `hold`, and leaves
/// the record, the pages and the device as they stood.
#[track_caller]
fn holds_with_no_bump(host: &Starts, turned: ShardRecord) {
    let fenced = restart_tests::fences(&host.store);
    let (next, sent, commands) = next_start(host);
    assert!(
        next.is_err(),
        "the next start completed over the record the takeover turned down, and the record now holds E = {}",
        shard_now(&host.store).attempts
    );
    let refused = next.unwrap_err();
    assert_eq!(
        (refused.flip, refused.recovery),
        (None, Some(Target::of(&turned))),
        "the start holds at the turned-down tenure: {:?}",
        refused.check
    );
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 0);
    status.refuse(RecoveryRefusal::from(&refused));
    let part = status.recovery(0);
    assert_eq!(
        (part.check, part.next, part.store),
        (
            Some(RecoveryCheck::Records),
            Some(RecoveryNext::Hold),
            Some(StoreClass::Successor)
        ),
        "the class a report states: {:?}",
        refused.check
    );
    assert_eq!(shard_now(&host.store), turned, "no bump");
    assert!(
        sent.iter()
            .all(|request| matches!(request, Request::Read(_))),
        "the start sent the store no write: {sent:?}"
    );
    assert!(commands.is_empty(), "no device command: {commands:?}");
    assert_eq!(
        restart_tests::fences(&host.store),
        fenced,
        "no coverage page is fenced"
    );
}

/// The hold of a lost suffix reaches the next start. C's takeover is turned down over a record that a writer
/// outside the product put in place behind its compare-and-swap, at C's own tenure, with no suffix where the
/// committed record holds one that ends above its cut. The process ends, and the next start of C reads the
/// record as this host's, with C's pair holding. It holds: no bump, no write, no device command and no page
/// fenced, so no warm source is built over the shortened ancestry.
///
/// A start that judges the record by itself alone finds its own pair holding, bumps and completes, with a warm
/// source that replays no suffix: it fails the first assertion. One that keeps the turn-down in the process that
/// made it fails the same way, since the second client opens anew over the host's log.
///
/// The second and the third start hold as the first: each opens anew over the log, reads the same record and
/// makes no write and no device command. A hold that its first judgment spends fails the second start.
#[test]
fn the_start_behind_a_takeover_turned_down_over_a_lost_suffix_holds_with_no_bump() {
    let host = turned_down(without_suffix, SuccessorRule::Ancestry, false);
    for _ in 0..3 {
        holds_with_no_bump(&host, without_suffix(committed()));
    }
}

/// The hold of a lowered page count reaches the next start. C's takeover is turned down over a record that
/// counts one page where the committed record counts two. The next start of C holds ahead of its bump, in both
/// rows: with the second page above its first version, under a fence of the predecessor's session and one
/// entry, and with that page as the shard's creation left it.
///
/// A start that judges the record by itself alone bumps and preempts itself in both rows, fences the one page
/// and completes over the lowered count, one `E` on: no fence refuses a count, so in either row the hold ahead
/// of the bump is all that turns the start down, and a start without it fails the `expect_err` of the first
/// assertion.
#[test]
fn the_start_behind_a_takeover_turned_down_over_a_lowered_page_count_holds_with_no_bump() {
    for invalidated in [true, false] {
        let host = turned_down(
            restart_tests::a_page_fewer,
            SuccessorRule::Pages,
            invalidated,
        );
        holds_with_no_bump(&host, restart_tests::a_page_fewer(committed()));
    }
}

/// The keep is by the comparison and not by the check that names the refusal. C's takeover reads, as its last,
/// a record with no suffix whose page cap lies below the encoded empty page. The check of the page cap stands
/// first and names the refusal, `Coverage`, whose next step is C's restart, and the record is no successor of
/// the committed one, so the takeover keeps the committed record all the same. The next start refuses the
/// record as it stands at its own step 2, `Coverage` at the tenure it read, as it did. A writer then puts the
/// committed page cap back and leaves the suffix out: that record passes each check a restart makes of a record
/// by itself, and the start holds on the kept record with no bump.
///
/// A keep that runs only where the successor rule names the refusal leaves nothing behind `Coverage`, and the
/// last start bumps and completes over the record without its suffix.
#[test]
fn the_kept_record_holds_the_start_behind_a_turn_down_that_another_check_named() {
    use crate::failover::restart::Check as Restarting;
    let capped: fn(ShardRecord) -> ShardRecord = |record| ShardRecord {
        page_cap: restart_tests::below_the_empty_page(),
        ..without_suffix(record)
    };
    let (result, host) = taken_over(Some(capped), false);
    let refused = result.expect_err("the last read's page cap holds no empty page");
    let own = Target::of(&committed());
    assert!(
        matches!(refused.check, Check::Coverage(_)) && refused.recovery == Some(own),
        "{refused:?}"
    );
    assert!(refused.restarts(), "the next step is C's restart");
    let stood = shard_now(&host.store);
    let (next, sent, commands) = next_start(&host);
    let again = next.expect_err("the restart refuses the page cap at its step 2");
    assert!(
        matches!(again.check, Restarting::Coverage(_)) && again.recovery == Some(own),
        "{again:?}"
    );
    assert!(commands.is_empty(), "no device command: {commands:?}");
    let wrote = sent
        .iter()
        .any(|request| !matches!(request, Request::Read(_)));
    assert!(!wrote, "the start sent the store no write: {sent:?}");
    assert_eq!(shard_now(&host.store), stood);

    rewrite(&host.store, |_| without_suffix(committed()));
    holds_with_no_bump(&host, without_suffix(committed()));
}

/// Control: a repair releases the hold. Behind the turn-down over the lost suffix, the record is put back to the
/// one the takeover's write committed. The next start of C completes: it bumps from the committed tenure and
/// returns the repaired record's ancestry for its warm source.
///
/// A hold that a turn-down sets for good, or that only another tenure releases, refuses this start.
#[test]
fn control_the_start_behind_a_repaired_record_completes() {
    let host = turned_down(without_suffix, SuccessorRule::Ancestry, false);
    rewrite(&host.store, |_| committed());
    let (next, _, commands) = next_start(&host);
    let restarted = next.expect("the start completes over the repaired record");
    let bumped = Target {
        attempts: committed().attempts + 1,
        ..Target::of(&committed())
    };
    assert_eq!(restarted.session().target(), bumped);
    assert_eq!(restarted.read().value().ancestry, committed().ancestry);
    assert_eq!(commands, FULL, "the start preempted itself");
}

/// Control: a later tenure in the record releases the hold. Behind the turn-down over the lost suffix, the
/// record stands one attempt above the tenure that was turned down, as a later tenure's write leaves it, still
/// with no suffix: another sequence completed over the shard, which the kept record does not reach. The next
/// start of C is held by nothing and completes from the record it reads, and the client that opens next over
/// the host's log holds no kept record.
///
/// A hold that only a repair releases refuses this start.
#[test]
fn control_the_start_behind_a_record_of_a_later_tenure_completes() {
    let host = turned_down(without_suffix, SuccessorRule::Ancestry, false);
    let later = |record: ShardRecord| ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    rewrite(&host.store, later);
    let read = later(without_suffix(committed()));
    let (next, _, commands) = next_start(&host);
    let restarted = next.expect("the start completes over a record of a later tenure");
    let bumped = Target {
        attempts: read.attempts + 1,
        ..Target::of(&read)
    };
    assert_eq!(restarted.session().target(), bumped);
    assert_eq!(commands, FULL, "the start preempted itself");
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(reopened.turned_down(shard()), None, "the release is kept");
}

/// The release rule of the kept record, row by row, on `restart::turned_down` with the record C's takeover
/// committed as the kept one. Two reads release it: the repair at the kept `(g, E)`, and a read of a tenure
/// above, a later attempt or a later generation, whatever else that read holds, a page fewer among it. A read at
/// the kept `(g, E)` that is no successor is refused by the rule it breaks and leaves the kept record where it
/// is: the shortened record, another owner and another active volume. A read of a tenure below, an earlier
/// attempt or an earlier generation, shows that the kept write never landed: the judgment passes it, and the
/// kept record stays for a read at its tenure or above.
///
/// A release by any record of another `(g, owner, E)` or another active volume passes the two rows of the other
/// owner and the other volume. A judgment that holds every read at or below the kept tenure refuses the three
/// rows below it, and one that releases at a read below fails their second assertion.
#[test]
fn the_kept_record_releases_to_its_successor_or_to_a_later_tenure_alone() {
    use crate::failover::restart::{FENCE_ROUNDS, turned_down as judged};
    use crate::net::ownership::ShardGeneration;
    let kept = committed();
    let generation = |by: i64| {
        ShardGeneration::new(kept.generation.get().checked_add_signed(by).unwrap()).unwrap()
    };
    let tenure = SuccessorRule::Tenure;
    let rows: [(&str, ShardRecord, Result<(), SuccessorRule>); 6] = [
        ("the repair", kept, Ok(())),
        (
            "a later attempt with a page fewer",
            restart_tests::a_page_fewer(ShardRecord {
                attempts: kept.attempts + 1,
                ..kept
            }),
            Ok(()),
        ),
        (
            "a later generation",
            ShardRecord {
                generation: generation(1),
                attempts: 0,
                ..without_suffix(kept)
            },
            Ok(()),
        ),
        (
            "no suffix at the kept tenure",
            without_suffix(kept),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "another owner at the kept attempt",
            ShardRecord {
                owner: shard_record().owner,
                ..kept
            },
            Err(tenure),
        ),
        (
            "another active volume at the kept attempt",
            ShardRecord {
                active: crate::failover::records::VolumeId::new("vol-0c").unwrap(),
                ..kept
            },
            Err(tenure),
        ),
    ];
    for (name, read, judgment) in rows {
        let store = restart_tests::store(shard_record(), with_c());
        let mut client = Client::open(store, MemLog::default()).unwrap();
        client.turn_down(&kept, FENCE_ROUNDS).unwrap();
        assert_eq!(judged(&mut client, &read), judgment, "{name}");
        let stands = judgment.is_err().then_some(kept);
        assert_eq!(client.turned_down(shard()).copied(), stands, "{name}");
    }
    let below: [(&str, ShardRecord); 3] = [
        (
            "an earlier attempt",
            ShardRecord {
                attempts: kept.attempts - 1,
                ..kept
            },
        ),
        ("an earlier attempt of another owner", shard_record()),
        (
            "an earlier generation at a later attempt",
            ShardRecord {
                generation: generation(-1),
                attempts: kept.attempts + 1,
                ..kept
            },
        ),
    ];
    for (name, read) in below {
        let store = restart_tests::store(shard_record(), with_c());
        let mut client = Client::open(store, MemLog::default()).unwrap();
        client.turn_down(&kept, FENCE_ROUNDS).unwrap();
        assert_eq!(judged(&mut client, &read), Ok(()), "{name}");
        assert_eq!(client.turned_down(shard()).copied(), Some(kept), "{name}");
    }
}

/// A record put back below the kept tenure is refused at the first read of the next start, by the watermark of
/// the host's log ahead of the kept record. Behind the turn-down over the lost suffix, a writer outside the
/// product puts the committed record back one attempt below C's tenure, with its whole suffix and C as its
/// owner. The log's mark of the shard record stands at the tenure the takeover's own write gave it, so the
/// client refuses the read as a regression, and the start sends the store no write and issues no device
/// command, the second start as the first. The kept record stands behind it.
///
/// A client that takes the record of an earlier attempt as another tenure's and a start that is held by the
/// kept tenure alone bump and complete over it.
#[test]
fn the_start_behind_a_record_put_back_at_an_earlier_attempt_is_refused_at_its_first_read() {
    use crate::failover::restart::Check as Restarting;
    let host = turned_down(without_suffix, SuccessorRule::Ancestry, false);
    let earlier = ShardRecord {
        attempts: committed().attempts - 1,
        ..committed()
    };
    rewrite(&host.store, |_| earlier);
    for _ in 0..2 {
        let (next, sent, commands) = next_start(&host);
        let refused = next.expect_err("the start refuses the record of the earlier attempt");
        assert!(
            matches!(
                refused.check,
                Restarting::Records(StoreError::Regression(_))
            ) && refused.flip.is_none()
                && refused.recovery.is_none(),
            "{refused:?}"
        );
        assert!(
            sent.iter()
                .all(|request| matches!(request, Request::Read(_))),
            "the start sent the store no write: {sent:?}"
        );
        assert!(commands.is_empty(), "no device command: {commands:?}");
        assert_eq!(shard_now(&host.store), earlier, "no bump");
    }
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(
        reopened.turned_down(shard()).copied(),
        Some(committed()),
        "the kept record stands"
    );
}

/// A further takeover of C over the record the store holds, through a new client over the host's log, with the
/// requests that client sent the store and the commands of its device.
fn next_takeover(host: &Starts) -> (Result<Restarted, Refused>, Vec<Request>, Vec<&'static str>) {
    let recorder = Recorder::new(&host.store);
    let mut client = Client::open(recorder.clone(), host.log.clone()).unwrap();
    let mut card = Card::new(c_pair(), &host.reservation);
    let result = takeover_of(&host.store, c_host()).run(&mut client, &stored_c(), &mut card);
    (result, recorder.take(), card.log)
}

/// A takeover of the kept record's host takes no compare-and-swap over a record put back below or beside the
/// kept tenure. Behind the turn-down over the lost suffix, a writer outside the product puts back a record that
/// names C the standby again, in two rows. The record the takeover started from lies one attempt below the kept
/// tenure, and the client refuses its read as a regression below the log's mark. The committed record with the
/// earlier owner in C's place stands at the kept `(g, E)`, passes the log's mark, and breaks the tenure's rule
/// against the kept record: the takeover refuses `Records` of that rule ahead of its compare-and-swap. Neither
/// refusal names a recovery tenure, so the attempt ends: no write is sent and no device command issued, the
/// second attempt as the first.
///
/// A takeover that judges its first read by itself alone commits its compare-and-swap over the second row's
/// record, and a release by any other `(g, owner, E)` does as well.
#[test]
fn a_takeover_over_a_record_put_back_below_or_beside_the_kept_tenure_takes_no_compare_and_swap() {
    let beside = ShardRecord {
        owner: shard_record().owner,
        standby: Some(c_host()),
        ..committed()
    };
    let regression: fn(&Check) -> bool =
        |check| matches!(check, Check::Records(StoreError::Regression(_)));
    let tenure: fn(&Check) -> bool =
        |check| *check == Check::Records(StoreError::Successor(SuccessorRule::Tenure));
    let rows = [
        (
            "the record of the earlier attempt",
            shard_record(),
            regression,
        ),
        ("another owner at the kept attempt", beside, tenure),
    ];
    for (name, put_back, refuses) in rows {
        let host = turned_down(without_suffix, SuccessorRule::Ancestry, false);
        rewrite(&host.store, |_| put_back);
        let fenced = restart_tests::fences(&host.store);
        for _ in 0..2 {
            let (next, sent, commands) = next_takeover(&host);
            let refused = next.expect_err("the takeover is refused ahead of its compare-and-swap");
            assert!(
                refuses(&refused.check) && refused.recovery.is_none(),
                "{name}: {refused:?}"
            );
            assert!(
                matches!(
                    takeover_of(&host.store, c_host()).next(&refused),
                    Next::Stop
                ),
                "{name}: the attempt ends"
            );
            assert!(
                sent.iter()
                    .all(|request| matches!(request, Request::Read(_))),
                "{name}: no compare-and-swap and no other write: {sent:?}"
            );
            assert!(
                commands.is_empty(),
                "{name}: no device command: {commands:?}"
            );
            assert_eq!(shard_now(&host.store), put_back, "{name}");
            assert_eq!(restart_tests::fences(&host.store), fenced, "{name}");
        }
    }
}

/// Control: a host that turned nothing down starts as it did. C's takeover completes on the record its write
/// committed, and the next start of C, over the same store and the same log, completes as well.
///
/// A hold that every start behind a takeover takes, or that any mark of the shard sets, refuses this start.
#[test]
fn control_the_start_of_a_host_that_turned_nothing_down_completes() {
    let (taken_over, host) = taken_over(None, false);
    drop(taken_over.expect("the takeover completes on the record its write committed"));
    let (next, _, commands) = next_start(&host);
    let restarted = next.expect("the start completes: nothing was turned down");
    let bumped = Target {
        attempts: committed().attempts + 1,
        ..Target::of(&committed())
    };
    assert_eq!(restarted.session().target(), bumped);
    assert_eq!(commands, FULL, "the start preempted itself");
}

/// C's takeover over the fixture's record through a client over `log`, with the store's answers to its requests
/// armed by `arms` in the order it sends them: its read of the shard record, its read of the volume record and
/// its compare-and-swap. With `failing`, the client first reads both records, so the log holds their marks and
/// the takeover's reads write nothing, and the log then refuses every record: the first write of the log that
/// the takeover asks for fails.
fn taken_over_under(
    arms: &[Arm],
    failing: bool,
) -> (
    Result<Restarted, Refused>,
    Starts,
    Vec<Request>,
    Vec<&'static str>,
) {
    use crate::failover::records::VolumeRecord;
    use crate::storage::store::Key;
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    let reservation = a_holds_c_registered();
    let log = MemLog::default();
    let recorder = Recorder::new(&store);
    let mut taking = Client::open(recorder.clone(), log.clone()).unwrap();
    let path = takeover_of(&store, c_host());
    if failing {
        taking.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        taking
            .read::<VolumeRecord>(Key::Volume(restart_tests::volume_id()))
            .unwrap();
        drop(recorder.take());
        log.fail.set(true);
    }
    for arm in arms {
        store.schedule(*arm);
    }
    let mut card = Card::new(c_pair(), &reservation);
    let result = path.run(&mut taking, &stored_c(), &mut card);
    let host = Starts {
        store,
        log,
        reservation,
    };
    (result, host, recorder.take(), card.log)
}

/// The keep stands ahead of the write: a takeover whose keep fails sends no compare-and-swap. The host's log
/// holds the marks of both records and then refuses every record, so no try keeps the record that the write
/// would commit. The takeover refuses at its
/// write step with no recovery tenure, its next step is the stop, the store holds the record as it stood, with no
/// write sent, and no device command is issued.
///
/// A takeover that keeps the record behind its last read sends its compare-and-swap here and fails the assertion
/// of the stored record. One whose failed keep reads as a write that may have committed names a recovery tenure
/// and fails the assertion of the refusal.
#[test]
fn a_takeover_whose_keep_fails_sends_no_compare_and_swap() {
    let (result, host, sent, commands) = taken_over_under(&[], true);
    let refused = result.expect_err("a takeover that kept nothing writes nothing");
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (Check::TakeOver(StoreError::Withdrawn), None)
    );
    let path = takeover_of(&host.store, c_host());
    assert!(matches!(path.next(&refused), Next::Stop), "{refused:?}");
    assert_eq!(shard_now(&host.store), shard_record(), "no write landed");
    assert!(
        sent.iter()
            .all(|request| matches!(request, Request::Read(_))),
        "the takeover sent the store no write: {sent:?}"
    );
    assert!(commands.is_empty(), "no device command: {commands:?}");
}

/// A write that landed with no answer is judged by the next start. The store commits C's compare-and-swap and
/// its reply is lost, so the takeover ends at its write step with its own tenure as the recovery tenure and makes
/// no last read. A writer outside the product then replaces the record, at C's tenure, with one that holds no
/// suffix. The next start of C, a restart over the same log, is held by the record that the takeover kept ahead
/// of its write: `records` of the successor rule of the ancestry, with no bump, no write and no device command.
///
/// A takeover that keeps its record only behind a last read that was turned down leaves nothing here: the start
/// judges the record by itself alone, bumps and completes over the shortened ancestry, and fails the `expect_err`
/// of the hold.
#[test]
fn the_start_behind_a_takeover_whose_write_landed_unanswered_is_held_over_a_record_that_is_no_successor_of_it()
 {
    let landed = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: true }];
    let (result, host, _, commands) = taken_over_under(&landed, false);
    let refused = result.expect_err("the write's reply is unknown");
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (
            Check::TakeOver(StoreError::Unknown),
            Some(Target::of(&committed()))
        )
    );
    assert!(commands.is_empty(), "no device command: {commands:?}");
    assert_eq!(shard_now(&host.store), committed(), "the write landed");
    rewrite(&host.store, without_suffix);
    holds_with_no_bump(&host, without_suffix(committed()));
}

/// A kept record whose write never landed holds nothing: a healthy shard is not turned down. Row 0: a process
/// of C kept the record that its compare-and-swap would commit and ended ahead of the write, so the log holds the
/// kept record and the store the record as it stood, one attempt below. Row 1: C's compare-and-swap got no
/// answer and did not land. In both the next takeover of C reads the earlier tenure, goes on as if nothing were
/// kept, and completes at the tenure its own write gives.
///
/// A judgment that holds every read at or below the kept tenure refuses both rows at the takeover's first read
/// and fails the `expect`.
#[test]
fn a_takeover_behind_a_kept_record_whose_write_never_landed_goes_on_and_completes() {
    use crate::failover::restart::FENCE_ROUNDS;
    for row in 0..2 {
        let host = match row {
            0 => {
                let store = restart_tests::store(shard_record(), with_c());
                fence_owner(&store);
                let host = Starts {
                    store,
                    log: MemLog::default(),
                    reservation: a_holds_c_registered(),
                };
                let mut died = Client::open(host.store.clone(), host.log.clone()).unwrap();
                died.turn_down(&committed(), FENCE_ROUNDS).unwrap();
                host
            }
            _ => {
                let lost = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: false }];
                let (unanswered, host, _, _) = taken_over_under(&lost, false);
                drop(unanswered.expect_err("premise: the write's reply is unknown"));
                host
            }
        };
        assert_eq!(
            shard_now(&host.store),
            shard_record(),
            "row {row}: no write landed"
        );
        let (next, _, commands) = next_takeover(&host);
        let taken = next.unwrap_or_else(|refused| {
            panic!("row {row}: the takeover goes on over the record as it stood: {refused:?}")
        });
        assert_eq!(
            taken.session().target(),
            Target::of(&committed()),
            "row {row}"
        );
        assert_eq!(commands, FULL, "row {row}");
        assert_eq!(shard_now(&host.store), committed(), "row {row}");
    }
}

/// The release of a passed keep: a takeover that completes leaves its client with no kept record, and the next
/// start of its host completes. The record of the last read is the one the write committed, which passes the
/// comparison, so the client drops the kept record there, with no write of its own.
///
/// A takeover that keeps its record ahead of its write and never drops it leaves it with its client and fails the
/// first assertion.
#[test]
fn a_takeover_that_completes_leaves_its_client_no_kept_record() {
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    let reservation = a_holds_c_registered();
    let mut card = card_after_cas(&store, c_pair(), c_host(), &reservation);
    let log = MemLog::default();
    let mut taking = Client::open(store.clone(), log.clone()).unwrap();
    let taken = takeover_of(&store, c_host()).run(&mut taking, &stored_c(), &mut card);
    drop(taken.expect("the takeover completes on the record its write committed"));
    assert_eq!(taking.turned_down(shard()), None, "the client dropped it");
    let host = Starts {
        store,
        log,
        reservation,
    };
    let (next, _, commands) = next_start(&host);
    drop(next.expect("the start completes: the kept record was released"));
    assert_eq!(commands, FULL, "the start preempted itself");
}

/// The whole records that a journal of the log's writes holds, and its raises: the client writes a whole record
/// for a keep and for the durable drop of a kept record, and makes its marks durable by raises.
fn whole_records(journal: &crate::storage::store::sim::Journal) -> (usize, usize) {
    let wrote = journal.take();
    let whole = wrote.iter().filter(|(keys, _)| keys.is_none()).count();
    (whole, wrote.len() - whole)
}

/// A client over `store` and the journal's log, with the journal emptied behind the open: a client records its
/// watermark whole as it opens, which is no write of the sequence that runs on it.
fn opened_over(
    store: &Shared,
    journal: &crate::storage::store::sim::Journal,
) -> Client<Shared, crate::storage::store::sim::Journal> {
    let client = Client::open(store.clone(), journal.clone()).unwrap();
    drop(journal.take());
    client
}

/// The keep costs one write of the host's log and the release none. A takeover that completes writes the log one
/// whole record, the keep ahead of its compare-and-swap, beside the raises of its marks: the release behind its
/// last read writes nothing. The next start of the host, a restart that preempts its own pair, judges no last
/// read against its bump and keeps nothing: it writes the log no whole record.
///
/// A release that writes the log, and a keep ahead of every bump, each add a whole record and fail a count.
#[test]
fn a_takeover_that_completes_writes_its_log_the_keep_s_one_whole_record_and_a_restart_by_its_own_preempt_none()
 {
    use crate::storage::store::sim::Journal;
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    let reservation = a_holds_c_registered();
    let mut card = card_after_cas(&store, c_pair(), c_host(), &reservation);
    let journal = Journal::default();
    let mut taking = opened_over(&store, &journal);
    let taken = takeover_of(&store, c_host()).run(&mut taking, &stored_c(), &mut card);
    drop(taken.expect("the takeover completes on the record its write committed"));
    let (whole, raises) = whole_records(&journal);
    assert!(raises >= 1, "premise: the takeover's marks were raised");
    assert_eq!(whole, 1, "the keep's one whole record and no other");

    let mut restarting = opened_over(&store, &journal);
    let mut card = Card::new(c_pair(), &reservation);
    let restarted = restart_tests::restart_of(shard(), holder_of(c_host())).run(
        &mut restarting,
        &stored_c(),
        &mut card,
    );
    drop(restarted.expect("the start completes"));
    assert_eq!(card.log, FULL, "the start preempted itself");
    let (whole, raises) = whole_records(&journal);
    assert!(raises >= 1, "premise: the restart's marks were raised");
    assert_eq!(whole, 0, "a restart by its own preempt keeps nothing");
}

/// A store over [`BehindVolumeRead`] whose host's log starts to fail at the store's first write.
struct FailsLogAtWrite(BehindVolumeRead, Rc<std::cell::Cell<bool>>);

impl crate::storage::store::Store for FailsLogAtWrite {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.0.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        self.1.set(true);
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// What an earlier process of C left ahead of the takeover that [`refused_at_its_write`] runs, and which writer
/// moves the record behind that takeover's reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// No process of C kept a record. A writer of the product drops the record's spare.
    Nothing,
    /// An earlier process kept the record of this write, and the write never landed. A writer of the product
    /// drops the record's spare.
    Lost,
    /// An earlier process kept the record of this write, and that write lands behind this takeover's reads.
    Lands,
}

/// C's takeover whose compare-and-swap loses its condition: behind the takeover's read of the volume record, and
/// so behind its read of the shard record, a writer of the product writes the record anew with its spare
/// dropped, which moves its version. The takeover sends one attempt and the store answers that it did not
/// commit. With `failing`, the host's log starts to fail at that write. `ahead` says what an earlier process of
/// C left and which writer moves the record. The journal holds the log's writes,
/// and the alarm is the takeover's client's as it returned.
fn refused_at_its_write(
    failing: bool,
    ahead: Ahead,
) -> (
    Starts,
    crate::storage::store::sim::Journal,
    crate::storage::store::Alarm,
) {
    use crate::storage::store::sim::Journal;
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    assert!(shard_record().spare.is_some(), "premise: a spare to drop");
    let reservation = a_holds_c_registered();
    let journal = Journal::default();
    let stored = store.clone();
    let racing = BehindVolumeRead {
        inner: store.clone(),
        ahead: 0,
        then: Some(Box::new(move || match ahead {
            Ahead::Lands => rewrite(&stored, |_| committed()),
            Ahead::Nothing | Ahead::Lost => rewrite(&stored, |record| ShardRecord {
                spare: None,
                ..record
            }),
        })),
    };
    let unset = Rc::new(std::cell::Cell::new(false));
    let flag = match failing {
        true => journal.log.fail.clone(),
        false => unset,
    };
    let path = takeover_of(&store, c_host());
    if ahead != Ahead::Nothing {
        let mut ended = Client::open(store.clone(), journal.clone()).unwrap();
        (ended.turn_down(&committed(), crate::failover::restart::FENCE_ROUNDS)).unwrap();
    }
    let mut taking = Client::open(FailsLogAtWrite(racing, flag), journal.clone()).unwrap();
    // The open's own whole record is no write of the takeover.
    drop(journal.take());
    let mut card = Card::new(c_pair(), &reservation);
    let refused = path
        .run(&mut taking, &stored_c(), &mut card)
        .expect_err("the compare-and-swap lost its condition");
    assert!(
        matches!(refused.check, Check::TakeOver(StoreError::Refused(_)))
            && refused.recovery.is_none(),
        "{refused:?}"
    );
    assert!(matches!(path.next(&refused), Next::Stop), "{refused:?}");
    assert!(card.log.is_empty(), "no device command: {:?}", card.log);
    let alarm = taking.alarm();
    let host = Starts {
        store,
        log: journal.log.clone(),
        reservation,
    };
    (host, journal, alarm)
}

/// A definite no of the store drops the kept record before the takeover returns. C's compare-and-swap, its one
/// attempt, loses its condition, so no attempt of that write can have landed. The takeover wrote its log two
/// whole records, the keep ahead of the write and the drop behind the store's answer, and a client that opens
/// next over the log holds no kept record. The record then moves to another owner at the tenure C's write would
/// have given, C is named its standby again, and C's next takeover goes on over it and completes: a healthy
/// shard is not turned down.
///
/// A takeover that leaves the record of a refused write kept is held at that tenure and fails the `expect`. One
/// that drops it in memory alone writes the log one whole record and fails the count.
#[test]
fn a_takeover_whose_compare_and_swap_the_store_refused_drops_its_kept_record_before_it_returns() {
    use crate::storage::store::Alarm;
    let (host, journal, alarm) = refused_at_its_write(false, Ahead::Nothing);
    assert_eq!(alarm, Alarm::Clear, "the client stays admitted");
    assert_eq!(
        whole_records(&journal).0,
        2,
        "the keep and its durable drop"
    );
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(reopened.turned_down(shard()), None, "the drop is durable");
    let beside = ShardRecord {
        owner: shard_record().owner,
        standby: Some(c_host()),
        ..committed()
    };
    rewrite(&host.store, |_| beside);
    let (next, _, _) = next_takeover(&host);
    let completed = next.unwrap_or_else(|refused| {
        panic!("the takeover goes on over the record of the other owner: {refused:?}")
    });
    assert_eq!(
        completed.session().target(),
        Target::of(&taken(&beside, c_host())),
        "one attempt above the record it read"
    );
}

/// NOT KEPT: a drop that no try made durable leaves the kept record, and a healthy standby stays out. C's
/// compare-and-swap loses its condition and the host's log fails from that write on, so the drop of the kept
/// record is not recorded: the client is withdrawn with the alarm `log`, and a client that opens next over the
/// log holds the record that C's write would have committed. The record then moves to another owner at that
/// tenure, and C is named its standby again. C's takeover reads the kept `(g, E)` with another owner, which is no
/// successor of the kept record: it refuses `records` of the tenure's rule ahead of its compare-and-swap, with
/// no recovery tenure, and the attempt ends, the second attempt as the first.
///
/// What is lost: the shard is healthy under its owner, and this standby cannot take it over while the record
/// stands at that `(g, E)`. A record of a later tenure releases it. The store cannot tell this history from a
/// write of C that landed unanswered and was replaced by a record with another owner, which the same refusal is
/// for, so nothing narrower is built.
#[test]
fn not_kept_a_standby_whose_drop_of_a_refused_write_s_record_failed_is_held_at_that_tenure() {
    use crate::storage::store::Alarm;
    let (host, _, alarm) = refused_at_its_write(true, Ahead::Nothing);
    assert_eq!(alarm, Alarm::Log, "the failed drop withdrew the client");
    host.log.fail.set(false);
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(
        reopened.alarm(),
        Alarm::Clear,
        "a new client opens admitted"
    );
    assert_eq!(
        reopened.turned_down(shard()).copied(),
        Some(committed()),
        "the log still holds the record of the refused write"
    );
    let beside = ShardRecord {
        owner: shard_record().owner,
        standby: Some(c_host()),
        ..committed()
    };
    rewrite(&host.store, |_| beside);
    held_out_over(&host, beside);
}

/// The standby's takeover over `beside`, twice: the kept record holds it at its tenure. Each attempt refuses
/// `records` of the tenure's rule ahead of its compare-and-swap, with no recovery tenure, sends the store reads
/// alone, issues no device command and leaves the record as it stands.
#[track_caller]
fn held_out_over(host: &Starts, beside: ShardRecord) {
    for _ in 0..2 {
        let (next, sent, commands) = next_takeover(host);
        let refused = next.expect_err("the kept record holds the standby at its tenure");
        assert_eq!(
            (refused.check.clone(), refused.recovery),
            (
                Check::Records(StoreError::Successor(SuccessorRule::Tenure)),
                None
            )
        );
        assert!(
            matches!(
                takeover_of(&host.store, c_host()).next(&refused),
                Next::Stop
            ),
            "the attempt ends"
        );
        assert!(
            sent.iter()
                .all(|request| matches!(request, Request::Read(_))),
            "no compare-and-swap: {sent:?}"
        );
        assert!(commands.is_empty(), "no device command: {commands:?}");
        assert_eq!(shard_now(&host.store), beside);
    }
}

/// A refusal that the host's own earlier attempt caused leaves the start behind it to go on. An earlier process
/// of C kept the record of this write and sent it, and the write lands behind the reads of C's next takeover.
/// That takeover keeps the same record again, and its one attempt loses its condition to the earlier one: across
/// two processes, a single attempt that the store refused stands beside a write of this host that landed. The
/// takeover drops nothing, and the store names C the owner. The next start of C, its restart through a client
/// over the same log, reads the kept record at its tenure, goes on through its lineage arm and takes its own
/// tenure.
///
/// A takeover that drops the kept record on every refused attempt leaves a landed write of its host with no
/// kept record: it writes the log a second whole record and fails the count.
#[test]
fn the_start_behind_a_refusal_that_an_earlier_attempt_of_its_host_caused_goes_on() {
    use crate::storage::store::Alarm;
    let (host, journal, alarm) = refused_at_its_write(false, Ahead::Lands);
    assert_eq!(alarm, Alarm::Clear, "the client stays admitted");
    assert_eq!(whole_records(&journal).0, 1, "the keep and no drop");
    assert_eq!(
        shard_now(&host.store),
        committed(),
        "the earlier write landed"
    );
    let mut next = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(
        next.turned_down(shard()).copied(),
        Some(committed()),
        "the record of the landed write is kept"
    );
    let mut card = restart_tests::Card::new();
    card.entries = host.reservation.borrow().entries.clone();
    let restarted = restart_tests::restart_of(shard(), holder_of(c_host()))
        .run(&mut next, &stored_c(), &mut card)
        .expect("the start goes on over the record that the earlier write landed");
    assert!(restarted.lineage(), "the start took its lineage arm");
    assert_eq!(
        restarted.session().target().attempts,
        committed().attempts + 1,
        "one attempt above the landed write"
    );
}

/// NOT KEPT: a refusal that a rightful writer caused behind an earlier kept attempt leaves the record kept, and
/// the standby is held out. An earlier process of C kept the record of this write and ended with the write's
/// fate unknown, so the log holds it and the store the record one attempt below. C's takeover passes its first
/// read, keeps the same record again, and its one attempt loses its condition to a writer of the product. The
/// earlier attempt may still land, and the lost condition may be its doing, so the takeover drops nothing: it
/// writes the log one whole record, its keep, and a client that opens next over the log holds the record. The
/// record then moves to another owner at that tenure, and C is named its standby again: C's takeover is turned
/// down ahead of its compare-and-swap and the host serves nothing, the second attempt as the first.
///
/// What is lost: the earlier write never landed, the shard is healthy under its owner, and this standby stays
/// out until the tenure moves. No state of the host tells this history from the one in which the earlier write
/// landed and was replaced, and a read behind the refusal that would tell the first case above from this one is
/// not built.
///
/// A takeover that drops the record of every refused attempt writes the log a second whole record and leaves
/// the next client none.
#[test]
fn not_kept_the_standby_behind_a_refusal_that_a_rightful_writer_caused_behind_an_earlier_kept_attempt_is_held_out()
 {
    use crate::storage::store::Alarm;
    let (host, journal, alarm) = refused_at_its_write(false, Ahead::Lost);
    assert_eq!(alarm, Alarm::Clear, "the client stays admitted");
    assert_eq!(whole_records(&journal).0, 1, "the keep and no drop");
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(
        reopened.turned_down(shard()).copied(),
        Some(committed()),
        "the record of the attempt whose fate is unknown stays"
    );
    let beside = ShardRecord {
        owner: shard_record().owner,
        standby: Some(c_host()),
        ..committed()
    };
    rewrite(&host.store, |_| beside);
    held_out_over(&host, beside);
}

/// NOT KEPT: a store that went back below a write whose mark the log did not record. C's compare-and-swap
/// commits, and the host's log fails from that write on, so the mark of the write is not recorded: the takeover
/// refuses at its write step with its own tenure as the recovery tenure, and the log holds the kept record and
/// no mark of the shard record at that tenure. The process starts anew, and a writer outside the product puts
/// the record back as it stood ahead of the write, one attempt below. The next takeover of C reads the earlier
/// tenure, which no mark of its log refuses, takes it for a kept write that never landed, and completes at the
/// tenure its own write gives.
///
/// What is lost: a write of this host that landed is not held against a store that went back below it, where
/// the host recorded no mark of it. A write whose mark the log recorded turns such a read down first
/// (`the_start_behind_a_record_put_back_at_an_earlier_attempt_is_refused_at_its_first_read`), and a sequence
/// that keeps nothing ahead of its write holds nothing here either.
#[test]
fn not_kept_a_store_that_went_back_below_a_write_whose_mark_the_log_did_not_record_reads_as_a_write_that_never_landed()
 {
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    let reservation = a_holds_c_registered();
    let log = MemLog::default();
    let plain = BehindVolumeRead {
        inner: store.clone(),
        ahead: 0,
        then: None,
    };
    let mut taking = Client::open(FailsLogAtWrite(plain, log.fail.clone()), log.clone()).unwrap();
    let mut card = Card::new(c_pair(), &reservation);
    let refused = takeover_of(&store, c_host())
        .run(&mut taking, &stored_c(), &mut card)
        .expect_err("the log does not record the mark of the write");
    assert_eq!(
        (refused.check.clone(), refused.recovery),
        (
            Check::TakeOver(StoreError::Log),
            Some(Target::of(&committed()))
        )
    );
    assert_eq!(shard_now(&store), committed(), "the write landed");
    drop(taking);
    log.fail.set(false);
    rewrite(&store, |_| shard_record());
    let host = Starts {
        store,
        log,
        reservation,
    };
    let reopened = Client::open(host.store.clone(), host.log.clone()).unwrap();
    assert_eq!(
        reopened.turned_down(shard()).copied(),
        Some(committed()),
        "the record of the landed write is kept"
    );
    drop(reopened);
    let (next, _, commands) = next_takeover(&host);
    let completed = next.unwrap_or_else(|refused| {
        panic!("the takeover goes on over the record that was put back: {refused:?}")
    });
    assert_eq!(completed.session().target(), Target::of(&committed()));
    assert_eq!(commands, FULL);
}
