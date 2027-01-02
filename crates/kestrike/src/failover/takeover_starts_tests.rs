//! The turn-down of a takeover's last shard read across the starts of its host. Each case runs C's takeover and
//! the next start of C, a same-host restart, on one store and over one watermark log: the log is what a host keeps
//! between its processes, so the second client opens over what the first one left. The reservation table is one
//! as well, so the restart finds the pair that the takeover's preempt left holding.

use super::tests::{
    Card, Reservation, a_holds_c_registered, c_host, c_pair, card_after_cas, fence_owner,
    holder_of, rewrite, shard_record, stored_c, taken, takeover_of, with_c,
};
use super::*;
use crate::failover::records::{Ancestry, SuccessorRule};
use crate::failover::report::{
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass,
};
use crate::failover::restart::tests::{self as restart_tests, FULL, shard_now};
use crate::failover::restart::{Refused as Held, Restarted};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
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
/// `Records` of the successor rule `rule`, holds at its own tenure and names no restart. `invalidated` is
/// [`taken_over`]'s.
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
    assert_eq!(refused.held(), Some(own), "the turn-down holds");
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
/// A start that judges the record by itself alone bumps and preempts itself in both rows. In the first its
/// fence then refuses the key one past the count, one `E` on, and the start fails the assertion of the tenure
/// it holds at. In the second no page above the count was written, the fence passes it, and the start
/// completes over the lowered count: a hold that rests on the fence fails the first assertion there.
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
/// above, a later attempt or a later generation, whatever else that read holds, a page fewer among it. Every
/// other read is refused by the rule it breaks and leaves the kept record where it is: the shortened record at
/// the kept tenure, another owner or another active volume at the kept `(g, E)`, and a tenure below, an earlier
/// attempt or an earlier generation.
///
/// A release by any record of another `(g, owner, E)` or another active volume passes the four rows of the
/// other owner, the other volume and the tenures below.
#[test]
fn the_kept_record_releases_to_its_successor_or_to_a_later_tenure_alone() {
    use crate::failover::restart::{FENCE_ROUNDS, turned_down as judged};
    use crate::net::ownership::ShardGeneration;
    let kept = committed();
    let generation = |by: i64| {
        ShardGeneration::new(kept.generation.get().checked_add_signed(by).unwrap()).unwrap()
    };
    let tenure = SuccessorRule::Tenure;
    let rows: [(&str, ShardRecord, Result<(), SuccessorRule>); 9] = [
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
        (
            "an earlier attempt",
            ShardRecord {
                attempts: kept.attempts - 1,
                ..kept
            },
            Err(tenure),
        ),
        (
            "an earlier attempt of another owner",
            shard_record(),
            Err(tenure),
        ),
        (
            "an earlier generation at a later attempt",
            ShardRecord {
                generation: generation(-1),
                attempts: kept.attempts + 1,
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
