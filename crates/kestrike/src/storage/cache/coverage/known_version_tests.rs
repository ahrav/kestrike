//! A re-read under the tenure's own fence is held to the version the fencing knows for its page, by the step that
//! applies it and by [`Fencing::shown`], which judges it as evidence: a page below that version is a store
//! regression, a page at that version is one where its value differs from the known page, and the known page at its
//! version is taken.
//!
//! Each case writes its planted and its expected pages out from the intervals it requests, and holds the page the
//! fencing knows to them ahead of any compare with it. The cases, with the helpers that `crash_tests` holds private and
//! this file writes a second time, stand apart because the ledgers under `verification/` freeze that file's bytes.

use super::super::super::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use super::super::super::store::{
    Client, ITEM_LIMIT, Key, Outcome, Read, Refusal, Regression, Store, StoreError, Version, Write,
};
use super::super::super::store_tests::{self, page, plant_page, record, seeded, shard};
use super::tests::interval;
use super::{
    Answer, Cover, Entry, Fencing, PageReply, PageRequest, Progress, Withdraw, encode_entries,
    key_on, page_len,
};
use crate::failover::records::{CoveragePage, PageFormat, Record};
use crate::storage::{Session, session_at};

const INTERVALS: usize = 4;

/// The tenure whose re-reads the cases judge.
fn earlier() -> Session {
    session_at(3, 0)
}

/// The tenure behind [`earlier`], whose fence is newer.
fn later() -> Session {
    session_at(3, 1)
}

/// Versions `low` through `high` of one key of page `at`. Every entry of a page is of that one key.
fn entry(at: u16, low: u64, high: u64) -> Entry {
    (key_on(at, record().pages, 0), interval(low, high))
}

/// A page under `fence` that holds `entries` in their order, in the format this build writes.
fn holding(fence: u64, saturated: bool, entries: &[Entry]) -> CoveragePage {
    CoveragePage {
        fence,
        saturated,
        entries: encode_entries(entries),
        format: PageFormat::Hashed,
    }
}

/// An unsaturated page under the tenure's own fence that holds `entries`.
fn own(entries: &[Entry]) -> CoveragePage {
    holding(earlier().get(), false, entries)
}

/// The store regression that a fencing answers for page `at`.
fn regressed(at: u16) -> Withdraw {
    Withdraw::Store(StoreError::Regression(Regression::Value(Key::Page(
        shard(),
        at,
    ))))
}

fn commits(store: &Shared, at: u16) -> usize {
    store.0.borrow().commit_count(&Key::Page(shard(), at))
}

/// The version of page `at` that the store double holds.
fn stored_version(store: &Shared, at: u16) -> Version {
    let store = store.0.borrow();
    store.current(&Key::Page(shard(), at)).unwrap().version
}

/// Writes `planted` as page `at` on the version the store double holds, which then holds it, and returns the version
/// it committed at.
fn plant(store: &Shared, at: u16, planted: &CoveragePage) -> Version {
    plant_page(store, Key::Page(shard(), at), planted);
    assert_eq!(&page(store, at), planted);
    stored_version(store, at)
}

/// The tenure's fencing with both pages fenced through `client`. It knows each page empty under the own fence.
fn fenced(client: &mut Client<Shared, MemLog>) -> Fencing {
    let mut fencing = Fencing::new(&record(), &earlier(), INTERVALS).unwrap();
    for at in [0, 1] {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done));
        known_page(&fencing, at, &own(&[]));
    }
    fencing
}

/// The read that `fencing` knows for page `at`, held to `expected`, which the case wrote out.
fn known_page(fencing: &Fencing, at: u16, expected: &CoveragePage) -> Read<CoveragePage> {
    let known = fencing.known(at).cloned().unwrap();
    assert_eq!(known.value(), expected, "the known page {at}");
    known
}

/// The two roads to a re-read, each with the store's size limit that takes it where the store holds another version
/// than the fencing knows: one that admits the coverage write, which then fails its condition, and one below every
/// page that holds an entry, under which the store rejects the write for its size.
fn roads() -> [(&'static str, usize); 2] {
    [
        ("failed condition", ITEM_LIMIT),
        ("size rejection", page_len(0)),
    ]
}

/// A client with no mark of any page, and the record of the requests it sends.
fn unmarked(store: &Shared) -> (Client<Recorder, MemLog>, Recorder) {
    let trace = Recorder::new(store);
    let lane = Client::open(trace.clone(), MemLog::default()).unwrap();
    (lane, trace)
}

/// Whether `requests` are one exact write of `key` on `basis` and then one read of `key`.
fn write_then_reread(requests: &[Request], key: Key, basis: Version) -> bool {
    matches!(
        requests,
        [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
            if [*written, *read] == [key; 2] && *expect == basis
    )
}

/// Runs `fencing`'s coverage write of `covered` through `lane` and, behind the write's refusal, the re-read of its
/// page, with `between` run once the write is refused and ahead of the re-read. Returns the re-read's reply as the
/// fencing awaits it, with nothing of it applied, so a case judges it by [`Fencing::shown`] and then applies it. The
/// refused write shows no evidence.
fn refused_then_reread<S: Store>(
    row: &str,
    fencing: &mut Fencing,
    lane: &mut Client<S, MemLog>,
    covered: Entry,
    between: impl FnOnce(),
) -> PageReply {
    let write = fencing.cover_begin(&[covered]).unwrap().unwrap();
    let written = write.run(lane);
    assert_eq!(fencing.shown(&written), None, "{row}: the refused write");
    let Ok(Cover::Next(reread)) = fencing.cover_end(written) else {
        panic!("{row}: the refused write re-reads its page");
    };
    between();
    reread.run(lane)
}

/// Two awaited re-reads come back in one job, and the job's owner ends it at the first refused reply. Page 0 reads
/// saturated and holds an entry under the tenure's own fence, and its step refuses it as malformed. Page 1 comes back
/// behind it under the own fence and valid in form, at the version the tenure knows, with the known page's entry and
/// one more: the store lost the tenure's acknowledged write of that version and took another page at it. That reply
/// is never applied, so [`Fencing::shown`] alone judges it, and it names page 1's regression as the step would, since
/// one version holds one value. The page keeps the successor rule over the known one, so a `shown` that asked the
/// successor rule alone answers none. The fencing keeps page 0's refusal as its answer and both pages' known values,
/// page 1 still awaits its re-read, and no request follows the two re-reads. The client that fenced the pages carries
/// every request, and its mark, which holds a page's version and fence, admits both pages.
#[test]
fn a_reread_at_the_known_version_behind_a_malformed_one_shows_its_regression() {
    let store = seeded();
    let mut client = store_tests::client(&store);
    let mut fencing = fenced(&mut client);
    let lost = entry(1, 1, 2);
    store.schedule(Arm::LostWrite);
    assert_eq!(fencing.cover_page(&mut client, &[lost]), Ok(Progress::Done));
    let known = [
        known_page(&fencing, 0, &own(&[])),
        known_page(&fencing, 1, &own(&[lost])),
    ];
    let key = Key::Page(shard(), 1);
    let stored = stored_version(&store, 1);
    assert_eq!(
        stored.next(),
        Some(known[1].version()),
        "premise: the store acknowledged page 1's write and holds the version below it"
    );
    let other = own(&[lost, entry(1, 12, 13)]);
    assert_eq!(
        (other.fence, other.succeeds(known[1].value())),
        (earlier().get(), Ok(())),
        "premise: the other page holds the own fence and keeps the successor rule over the known page"
    );
    let write = Write::Exact {
        expect: stored,
        value: other.encode(),
    };
    assert_eq!(
        store.clone().write(&key, &write),
        Outcome::Committed(known[1].version()),
        "the other page commits at the known version"
    );
    let malformed_page = holding(earlier().get(), true, &[entry(0, 12, 13)]);
    plant(&store, 0, &malformed_page);
    store.0.borrow_mut().limit = page_len(0);
    let writes = [0, 1].map(|at| fencing.cover_begin(&[entry(at, 5, 9)]).unwrap().unwrap());
    let mut rereads = Vec::new();
    for reply in PageRequest::run_all(writes.into(), &mut client) {
        let Ok(Cover::Next(reread)) = fencing.cover_end(reply) else {
            panic!("each write is rejected for its size and re-reads its page");
        };
        rereads.push(reread);
    }
    let before = (commits(&store, 0), commits(&store, 1));
    let asked = store.0.borrow().asked();
    let mut replies = PageRequest::run_all(rereads, &mut client).into_iter();
    let (first, second) = (replies.next().unwrap(), replies.next().unwrap());
    assert!(
        matches!(&second.answer, Answer::Reread { saturate: true, read: Ok(read) }
            if (read.version(), read.value()) == (known[1].version(), &other)),
        "page 1's re-read returns the other page at the known version: {:?}",
        second.answer
    );
    let malformed = Withdraw::Malformed { page: 0 };
    assert_eq!(
        fencing.shown(&first),
        None,
        "a malformed page shows no regression"
    );
    assert_eq!(fencing.cover_end(first).err(), Some(malformed));
    assert_eq!(
        fencing.shown(&second),
        Some(regressed(1)),
        "the reply behind the refused one shows page 1's regression"
    );
    assert_eq!([0, 1].map(|at| fencing.known(at).cloned().unwrap()), known);
    assert!(fencing.coverage().is_none(), "the first refusal latches");
    assert_eq!(
        fencing.cover_reread(1).err(),
        Some(malformed),
        "the first refusal stays the fencing's answer"
    );
    assert_eq!(
        fencing.shown(&second),
        Some(regressed(1)),
        "page 1 still awaits the reply"
    );
    assert_eq!(
        (
            commits(&store, 0),
            commits(&store, 1),
            store.0.borrow().asked()
        ),
        (before.0, before.1, asked + 2),
        "the two re-reads alone reach the store behind the writes"
    );
    assert!(!client.withdrawn(), "the answers are the fencing's");
}

/// A re-read at exactly the version the tenure knows that returns the known page, byte for byte, is no regression on
/// either road: the reply shows none to [`Fencing::shown`] and its step takes it. A tenure that refused every page at
/// its known version would withdraw over a store that kept its contract.
///
/// Behind a failed condition the page is one that a held write of the tenure committed. A first coverage write is
/// held with its reply unknown, its repeat is acknowledged and lost, and a third write fails its condition. The held
/// write then commits, at the version of the lost one and with its bytes, and the third write's re-read returns that
/// page: the step answers a rebase with the known read as it was, no request follows, and the next write commits on
/// that basis. The client that fenced the pages carries every request.
///
/// Behind a size rejection the store rejects the write ahead of its condition, so the re-read returns the page the
/// tenure's acknowledged write committed: the step answers the saturated write, exact on the known version, which
/// alone follows and commits.
///
/// The equal read is adopted and not passed over: the known page now comes from a re-read and no longer from the
/// acknowledged write, so [`Fencing::acknowledged_blocks`] holds for the held entry up to the step and for no entry
/// of the page behind it, until the next write commits. The two reads compare equal, so that answer alone tells an
/// adoption from a step that kept the basis it had.
#[test]
fn a_reread_at_the_known_version_that_equals_the_known_page_is_taken() {
    let store = seeded();
    let mut client = store_tests::client(&store);
    let mut fencing = fenced(&mut client);
    let held = entry(0, 12, 13);
    store.schedule(Arm::Hold);
    assert_eq!(
        fencing.cover_page(&mut client, &[held]),
        Ok(Progress::Unresolved)
    );
    store.schedule(Arm::LostWrite);
    assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
    let known = known_page(&fencing, 0, &own(&[held]));
    assert_eq!(Some(known.version()), stored_version(&store, 0).next());
    let covered = entry(0, 5, 9);
    let row = "behind a failed condition";
    let reply = refused_then_reread(row, &mut fencing, &mut client, covered, || {
        assert_eq!(store.release(), [Outcome::Committed(known.version())]);
    });
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: false, read: Ok(read) } if *read == known),
        "{row}: the re-read returns the held write's page, which is the known read: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), None, "{row}: as evidence");
    let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
    let acknowledged = fencing.acknowledged_blocks(held);
    let applied = fencing.cover_end(reply);
    assert!(matches!(applied, Ok(Cover::Rebased)), "{row}: {applied:?}");
    assert_eq!(
        (acknowledged, fencing.acknowledged_blocks(held)),
        (true, false),
        "{row}: the step adopts the equal read, which no write of the tenure acknowledged"
    );
    assert_eq!(fencing.known(0), Some(&known), "{row}");
    assert!(fencing.coverage().is_some(), "{row}: the tenure serves on");
    assert_eq!(
        (commits(&store, 0), store.0.borrow().asked()),
        (committed, asked),
        "{row}: no request follows the re-read"
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[covered]),
        Ok(Progress::Done),
        "{row}"
    );
    assert_eq!(
        (
            fencing.known(0).map(|read| read.version()),
            commits(&store, 0)
        ),
        (known.version().next(), committed + 1),
        "{row}: the next write commits on the known version"
    );

    let store = seeded();
    let mut client = store_tests::client(&store);
    let mut fencing = fenced(&mut client);
    assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
    let known = known_page(&fencing, 0, &own(&[held]));
    assert_eq!(known.version(), stored_version(&store, 0));
    store.0.borrow_mut().limit = page_len(0);
    let (mut lane, trace) = unmarked(&store);
    let row = "behind a size rejection";
    let reply = refused_then_reread(row, &mut fencing, &mut lane, covered, || {});
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: true, read: Ok(read) } if *read == known),
        "{row}: the re-read returns the known read: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), None, "{row}: as evidence");
    let acknowledged = fencing.acknowledged_blocks(held);
    let Ok(Cover::Next(saturating)) = fencing.cover_end(reply) else {
        panic!("{row}: the step answers the saturated write");
    };
    assert_eq!(
        (acknowledged, fencing.acknowledged_blocks(held)),
        (true, false),
        "{row}: the step adopts the equal read ahead of the saturated write"
    );
    assert_eq!(fencing.known(0), Some(&known), "{row}");
    let key = Key::Page(shard(), 0);
    assert!(
        write_then_reread(&trace.take(), key, known.version()),
        "{row}: the store received the rejected write and then its re-read"
    );
    let applied = fencing.cover_end(saturating.run(&mut lane));
    assert!(matches!(applied, Ok(Cover::Done)), "{row}: {applied:?}");
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. })]
                if written == key && expect == known.version()
        ),
        "{row}: the saturated write alone follows, exact on the known version"
    );
    assert!(page(&store, 0).saturated, "{row}");
}

/// A re-read under the tenure's own fence that returns the known page's bytes below the version of an acknowledged
/// write is a store regression for the version alone, on each road. The tenure commits one entry of page 0 and
/// repeats the write, and the store acknowledges the repeat one version above the stored page and loses it: the page
/// the tenure knows and the page the store holds are one value at two versions, so the stored page keeps the
/// successor rule over the known one. A client with no mark of the page carries the next write and its re-read. The
/// reply shows the regression to [`Fencing::shown`] and answers it when applied; the fencing keeps its known read
/// and withdraws, and no write follows the re-read.
///
/// A reply of an obsolete step shows nothing, whatever page it holds. Ahead of the repeat the tenure re-reads the
/// committed page and keeps the reply unapplied. Behind the repeat that saved reply and the awaited one hold one
/// read, below the known version, while a re-read of the page is in flight: the awaited reply shows the regression
/// and the saved one none, since its page was the known one when its step was asked.
#[test]
fn a_reread_of_the_known_page_below_the_version_of_an_acknowledged_write_withdraws_as_a_regression()
{
    for (road, limit) in roads() {
        let store = seeded();
        let mut client = store_tests::client(&store);
        let mut fencing = fenced(&mut client);
        let covered = entry(0, 1, 2);
        assert_eq!(
            fencing.cover_page(&mut client, &[covered]),
            Ok(Progress::Done),
            "{road}"
        );
        let committed = known_page(&fencing, 0, &own(&[covered]));
        let obsolete = fencing.cover_reread(0).unwrap().unwrap().run(&mut client);
        assert!(
            matches!(&obsolete.answer, Answer::Reread { read: Ok(read), .. } if *read == committed),
            "{road}: premise, the saved reply holds the committed read: {:?}",
            obsolete.answer
        );
        store.schedule(Arm::LostWrite);
        assert_eq!(
            fencing.cover_page(&mut client, &[covered]),
            Ok(Progress::Done),
            "{road}: the repeat"
        );
        let known = known_page(&fencing, 0, &own(&[covered]));
        assert_eq!(
            (Some(known.version()), stored_version(&store, 0)),
            (committed.version().next(), committed.version()),
            "{road}: premise, the repeat is acknowledged one version above the stored page with the same value"
        );
        assert_eq!(page(&store, 0), own(&[covered]), "{road}");
        store.0.borrow_mut().limit = limit;
        let before = [commits(&store, 0), commits(&store, 1)];
        let (mut lane, trace) = unmarked(&store);
        let reply = refused_then_reread(road, &mut fencing, &mut lane, entry(0, 5, 9), || {});
        assert!(
            matches!(&reply.answer, Answer::Reread { read: Ok(read), .. } if *read == committed),
            "{road}: the re-read returns the committed read, one version below the known one: {:?}",
            reply.answer
        );
        assert_eq!(
            (fencing.shown(&reply), fencing.shown(&obsolete)),
            (Some(regressed(0)), None),
            "{road}: as evidence, the awaited reply and the saved one of an obsolete step"
        );
        assert_eq!(
            fencing.cover_end(reply).err(),
            Some(regressed(0)),
            "{road}: applied"
        );
        assert!(
            write_then_reread(&trace.take(), Key::Page(shard(), 0), known.version()),
            "{road}: the store received the coverage write and then its re-read alone"
        );
        assert_eq!(fencing.known(0), Some(&known), "{road}");
        assert!(fencing.coverage().is_none(), "{road}: the answer latches");
        assert_eq!(
            [commits(&store, 0), commits(&store, 1)],
            before,
            "{road}: no page is written"
        );
        assert!(!lane.withdrawn(), "{road}: the answer is the fencing's");
    }
}

/// A re-read at exactly the version the tenure knows answers the newer fence and the form check ahead of the compare
/// with the known page. The store lost the tenure's acknowledged write and then took, at that write's version, a page
/// under the tenure's own fence that reads saturated and holds an entry (row one), or a page under a later tenure's
/// fence that is valid in every other respect (row two). Each differs from the known page at its version, and the
/// tenure refuses the first as malformed and answers the second with the newer fence: a compare with the known page
/// that stood ahead of the fence and the form would answer a store regression for both. Row three holds the fence
/// ahead of the form: the page of row one under the later tenure's fence answers the newer fence, and a form check
/// that stood first would name it malformed, or show nothing of the later tenure. The road is the one behind a
/// size rejection, since a write on the version the store holds passes its condition, and a client with no mark of
/// the page carries it. As evidence the first page shows nothing, its refusal being the step's, and the other two
/// show the newer fence.
///
/// A copy of the fencing looks at a re-read of its own, and the fencing itself runs the write and the re-read to the
/// answer. That answer leaves the known page, the stored page and both pages' commit counts as they were, and the
/// held coverage with the write's own entry beside the lost one. A further cover, for page 1, returns the answer from
/// the latch with no request.
#[test]
fn a_reread_at_the_known_version_answers_the_newer_fence_and_the_form_check_first() {
    let (own_fence, fence) = (earlier().get(), later().get());
    let (lost, covered, other) = (entry(0, 1, 2), entry(0, 5, 9), entry(0, 12, 13));
    let malformed = Withdraw::Malformed { page: 0 };
    let newer = Withdraw::NewerFence { page: 0, fence };
    for (row, planted, answer, shown) in [
        (
            "malformed",
            holding(own_fence, true, &[other]),
            malformed,
            None,
        ),
        (
            "newer fence",
            holding(fence, false, &[other]),
            newer,
            Some(newer),
        ),
        (
            "malformed under a newer fence",
            holding(fence, true, &[other]),
            newer,
            Some(newer),
        ),
    ] {
        let store = seeded();
        let mut client = store_tests::client(&store);
        let mut fencing = fenced(&mut client);
        store.schedule(Arm::LostWrite);
        assert_eq!(fencing.cover_page(&mut client, &[lost]), Ok(Progress::Done));
        let known = known_page(&fencing, 0, &own(&[lost]));
        assert!(
            page(&store, 0).entries.is_empty(),
            "{row}: the write is lost"
        );
        assert_eq!(
            plant(&store, 0, &planted),
            known.version(),
            "{row}: premise, the planted page stands at the known version"
        );
        assert_ne!(known.value(), &planted, "{row}: premise");
        store.0.borrow_mut().limit = page_len(0);
        let mut evidence = fencing.clone();
        let (mut lane, _) = unmarked(&store);
        let reply = refused_then_reread(row, &mut evidence, &mut lane, covered, || {});
        assert_eq!(evidence.shown(&reply), shown, "{row}: as evidence");

        let stored = stored_version(&store, 0);
        let before = [commits(&store, 0), commits(&store, 1)];
        let mut held = Fencing::new(&record(), &earlier(), INTERVALS).unwrap();
        held.hold(lost);
        held.hold(covered);
        let unchanged = |fencing: &Fencing, call: &str| {
            assert!(
                fencing.coverage().is_none(),
                "{row}: withdrawn behind {call}"
            );
            assert_eq!(
                fencing.partial(),
                held.partial(),
                "{row}: the held coverage behind {call}"
            );
            assert_eq!(fencing.known(0), Some(&known), "{row}: behind {call}");
        };
        let (mut lane, trace) = unmarked(&store);
        assert_eq!(
            fencing.cover_page(&mut lane, &[covered]),
            Err(answer),
            "{row}: the re-read of the stored page"
        );
        assert!(
            write_then_reread(&trace.take(), Key::Page(shard(), 0), known.version()),
            "{row}: the store received the coverage write and then its re-read alone"
        );
        unchanged(&fencing, "the refusal");
        assert_eq!(
            fencing.cover_page(&mut lane, &[entry(1, 5, 9)]),
            Err(answer),
            "{row}: latched for the other page"
        );
        assert!(trace.take().is_empty(), "{row}: the latch asks no request");
        unchanged(&fencing, "the latched call");
        assert!(!lane.withdrawn(), "{row}: the answer is the fencing's");
        assert_eq!(
            (stored_version(&store, 0), page(&store, 0)),
            (stored, planted),
            "{row}"
        );
        assert_eq!(
            [commits(&store, 0), commits(&store, 1)],
            before,
            "{row}: no page is written"
        );
    }
}

/// A re-read under the tenure's own fence that reads saturated and holds no entry is a store regression below the
/// version the tenure knows where the known page reads saturated too. The tenure commits page 0 saturated behind a
/// size rejection and repeats the write, and the store acknowledges the repeat one version above the stored page and
/// loses it: one saturated page at two versions. The next write fails its condition and re-reads the older page
/// through a client with no mark of it. The version alone refuses the page: the reply shows the regression to
/// [`Fencing::shown`] and its step answers it, with no rebase, the fencing keeps its known read, and a further cover
/// is answered from the latch with no request.
#[test]
fn a_reread_of_a_saturated_page_below_the_known_version_of_a_saturated_page_withdraws_as_a_regression()
 {
    let store = seeded();
    let mut client = store_tests::client(&store);
    let mut fencing = fenced(&mut client);
    store.0.borrow_mut().limit = page_len(0);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(0, 1, 2)]),
        Ok(Progress::Done)
    );
    store.0.borrow_mut().limit = ITEM_LIMIT;
    let saturated = holding(earlier().get(), true, &[]);
    let committed = known_page(&fencing, 0, &saturated);
    store.schedule(Arm::LostWrite);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(0, 5, 9)]),
        Ok(Progress::Done),
        "the repeat of the saturated page"
    );
    let known = known_page(&fencing, 0, &saturated);
    assert_eq!(
        (Some(known.version()), stored_version(&store, 0)),
        (committed.version().next(), committed.version()),
        "premise: the repeat is acknowledged one version above the stored page with the same saturated value"
    );
    assert_eq!(page(&store, 0), saturated);
    let before = [commits(&store, 0), commits(&store, 1)];
    let (mut lane, trace) = unmarked(&store);
    let reply = refused_then_reread("", &mut fencing, &mut lane, entry(0, 7, 8), || {});
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: false, read: Ok(read) } if *read == committed),
        "the failed condition re-reads the committed read, one version below the known one: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), Some(regressed(0)), "as evidence");
    let applied = fencing.cover_end(reply);
    assert!(
        matches!(applied, Err(answer) if answer == regressed(0)),
        "applied: a regression of the page and no rebase: {applied:?}"
    );
    assert_eq!(fencing.known(0), Some(&known));
    assert!(fencing.coverage().is_none(), "the regression latches");
    assert_eq!(
        fencing.cover_page(&mut lane, &[entry(1, 5, 9)]),
        Err(regressed(0)),
        "a further cover, for page 1, is answered from the latch"
    );
    assert!(
        write_then_reread(&trace.take(), Key::Page(shard(), 0), known.version()),
        "the store received the coverage write and then its re-read alone"
    );
    assert_eq!(
        [commits(&store, 0), commits(&store, 1)],
        before,
        "no page is written"
    );
    assert!(!lane.withdrawn(), "the answer is the fencing's");
}

/// A page at the known version that keeps the successor rule over the known page and differs from it is a store
/// regression on each road, and the reply shows it to [`Fencing::shown`] ahead of the step that answers it. The store
/// acknowledges the tenure's write and loses it, refuses the next one, and then takes the other page at the version of
/// the lost write. In row one that page holds the lost entry and one more. In row two the lost write carries two
/// entries and the page holds those two in the other order: the blocked set, the entry count and the saturation of the
/// known page, in other bytes. A compare of the entry count and the saturation in place of the page's value takes that
/// page. Behind a size rejection no saturated write commits. The client that fenced the pages carries every request,
/// and its mark admits the page.
#[test]
fn a_reread_at_the_known_version_with_an_entry_more_or_two_reversed_shows_its_regression_ahead_of_its_step()
 {
    let (held, lost, covered) = (entry(0, 12, 13), entry(0, 1, 2), entry(0, 5, 9));
    let rows: [(&str, &[Entry], [Entry; 2]); 2] = [
        ("an entry more", &[lost], [lost, held]),
        ("two entries reversed", &[lost, held], [held, lost]),
    ];
    for ((row, acknowledged, other), (road, limit)) in
        (rows.into_iter()).flat_map(|row| roads().map(|road| (row, road)))
    {
        let reversed = acknowledged.len() == other.len();
        let row = format!("{row}, {road}");
        let store = seeded();
        let mut client = store_tests::client(&store);
        let mut fencing = fenced(&mut client);
        store.schedule(Arm::LostWrite);
        assert_eq!(
            fencing.cover_page(&mut client, acknowledged),
            Ok(Progress::Done),
            "{row}"
        );
        let known = known_page(&fencing, 0, &own(acknowledged));
        let lost_at = stored_version(&store, 0).next();
        assert_eq!(Some(known.version()), lost_at, "{row}");
        let planted = own(&other);
        assert_eq!(
            (
                planted.succeeds(known.value()),
                known.value().succeeds(&planted).is_ok()
            ),
            (Ok(()), reversed),
            "{row}: premise, the planted page keeps the successor rule over the known page, and the reversed one \
             blocks no more than it"
        );
        assert_ne!(&planted, known.value(), "{row}");
        store.0.borrow_mut().limit = limit;
        let write = fencing.cover_begin(&[covered]).unwrap().unwrap();
        let write = write.run(&mut client);
        let saturating = limit < ITEM_LIMIT;
        let refused = Err(StoreError::Refused(if saturating {
            Refusal::Rejected
        } else {
            Refusal::Condition
        }));
        assert!(
            matches!(&write.answer, Answer::Written { written, .. } if *written == refused),
            "{row}: the coverage write: {:?}",
            write.answer
        );
        let Ok(Cover::Next(reread)) = fencing.cover_end(write) else {
            panic!("{row}: the refused write re-reads its page");
        };
        store.0.borrow_mut().limit = ITEM_LIMIT;
        assert_eq!(plant(&store, 0, &planted), known.version(), "{row}");
        store.0.borrow_mut().limit = limit;
        let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
        let reread = reread.run(&mut client);
        assert!(
            matches!(&reread.answer, Answer::Reread { saturate, read: Ok(read) } if *saturate == saturating
                && (read.version(), read.value()) == (known.version(), &planted)),
            "{row}: the re-read returns the planted page at the known version: {:?}",
            reread.answer
        );
        assert_eq!(
            fencing.shown(&reread),
            Some(regressed(0)),
            "{row}: the reply shows the regression ahead of its step"
        );
        let answer = fencing.cover_end(reread);
        assert_eq!(
            answer.as_ref().err(),
            Some(&regressed(0)),
            "{row}: the re-read of the planted page answers {answer:?}"
        );
        let mut holds = Fencing::new(&record(), &earlier(), INTERVALS).unwrap();
        for &entry in acknowledged.iter().chain(&[covered]) {
            holds.hold(entry);
        }
        let unchanged = |fencing: &Fencing, call: &str| {
            assert_eq!(fencing.known(0), Some(&known), "{row}: behind {call}");
            assert!(
                fencing.complete() && fencing.coverage().is_none(),
                "{row}: behind {call}"
            );
            assert_eq!(
                fencing.partial(),
                holds.partial(),
                "{row}: the refused page gives the held coverage none of its entries, and no saturation: {call}"
            );
        };
        unchanged(&fencing, "the step");
        assert_eq!(
            fencing.cover_page(&mut client, &[entry(1, 5, 9)]),
            Err(regressed(0)),
            "{row}: a further cover, for page 1, is answered from the latch"
        );
        unchanged(&fencing, "the latched cover");
        assert_eq!(
            (commits(&store, 0), store.0.borrow().asked()),
            (committed, asked + 1),
            "{row}: no write follows the re-read, a saturated one among them, and the latched cover sends no request"
        );
        assert_eq!(page(&store, 0), planted, "{row}");
        assert!(!client.withdrawn(), "{row}: the answer is the fencing's");
    }
}

/// The version test reads the known version of the reply's own page, and the answer names that page, on each road.
/// Page 0 stays at its fence write. Commits of page 1's own bytes, one in row one and two in row two, raise page 1, the
/// re-read behind a failed write takes it there, and the store goes back by one commit: page 1 then comes back one
/// version below its known one. In row one that is the version page 0 is known at, and in row two it is one above it,
/// so a test against page 0's known version takes row two's page. The two versions hold one page, so the version alone
/// tells the re-read's page from the known one.
///
/// A client with no mark of the page carries the write and its re-read. The reply shows page 1's regression to
/// [`Fencing::shown`] and answers it when applied, the fencing keeps page 1's known read whole, no commit of page 1
/// follows and that client is not withdrawn.
#[test]
fn a_reread_of_page_1_one_version_below_its_own_known_version_shows_its_regression_ahead_of_its_step()
 {
    let bytes = own(&[]);
    for (above, (road, limit)) in [1, 2]
        .into_iter()
        .flat_map(|row| roads().map(|road| (row, road)))
    {
        let row = format!("page 1 raised by {above}, {road}");
        let store = seeded();
        let mut client = store_tests::client(&store);
        let mut fencing = fenced(&mut client);
        let key = Key::Page(shard(), 1);
        let fence_write = known_page(&fencing, 1, &bytes).version();
        let (mut below, mut raised) = (store.0.borrow().clone(), fence_write);
        for _ in 0..above {
            below = store.0.borrow().clone();
            let next = raised.next().unwrap();
            assert_eq!(plant(&store, 1, &bytes), next, "{row}");
            raised = next;
        }
        assert_eq!(
            fencing.cover_page(&mut client, &[entry(1, 1, 2)]),
            Ok(Progress::Unresolved),
            "{row}"
        );
        *store.0.borrow_mut() = below;
        store.0.borrow_mut().limit = limit;
        let known = known_page(&fencing, 1, &bytes);
        let stored = stored_version(&store, 1);
        assert_eq!(
            (known.version(), stored.next()),
            (raised, Some(raised)),
            "{row}: the store holds page 1 one version below the known one"
        );
        assert_eq!(
            page(&store, 1),
            bytes,
            "{row}: the two versions hold one page"
        );
        let zero = fencing.known(0).unwrap().version();
        assert_eq!(
            (zero, stored > zero),
            (fence_write, above == 2),
            "{row}: page 0 is known at its fence write, and row two's page 1 comes back above that version"
        );
        let before = commits(&store, 1);
        let (mut lane, trace) = unmarked(&store);
        let reply = refused_then_reread(&row, &mut fencing, &mut lane, entry(1, 5, 9), || {});
        assert!(
            matches!(&reply.answer, Answer::Reread { read: Ok(read), .. }
                if (read.version(), read.value()) == (stored, &bytes)),
            "{row}: the re-read returns page 1's bytes one version below the known one: {:?}",
            reply.answer
        );
        assert_eq!(
            fencing.shown(&reply),
            Some(regressed(1)),
            "{row}: as evidence"
        );
        assert_eq!(
            fencing.cover_end(reply).err(),
            Some(regressed(1)),
            "{row}: applied"
        );
        assert!(
            write_then_reread(&trace.take(), key, known.version()),
            "{row}: the store received page 1's write on the known version and then its re-read alone"
        );
        assert_eq!(fencing.known(1), Some(&known), "{row}");
        assert_eq!(
            commits(&store, 1),
            before,
            "{row}: no commit of page 1 follows"
        );
        assert!(!lane.withdrawn(), "{row}: the answer is the fencing's");
    }
}

/// A page that a re-read behind a size rejection returned is the page's known value while the saturated write that
/// follows it is unresolved, also where that page holds an entry more than the one the fencing knew. The store takes,
/// behind the tenure's fence write, a page under the own fence with one entry, and rejects the tenure's coverage write
/// for its size. The re-read, applied by itself, answers the saturated write as the next request and no rebase, and
/// the known read is then the returned one whole: the planted page at its version. The request that follows is one
/// exact write of the saturated page on that version. It times out with no commit, its step is unresolved, and the
/// planted read remains the basis over a store that holds the planted page.
#[test]
fn a_page_with_an_entry_more_behind_a_size_rejection_is_the_known_value_ahead_of_the_saturated_write()
 {
    let store = seeded();
    let mut client = store_tests::client(&store);
    let mut fencing = fenced(&mut client);
    let fence_write = fencing.known(0).unwrap().version();
    let planted = own(&[entry(0, 12, 13)]);
    let planted_at = plant(&store, 0, &planted);
    assert_eq!(Some(planted_at), fence_write.next());
    store.0.borrow_mut().limit = page_len(0);
    let (mut lane, trace) = unmarked(&store);
    let reply = refused_then_reread("", &mut fencing, &mut lane, entry(0, 1, 2), || {});
    let Answer::Reread {
        saturate: true,
        read: Ok(returned),
    } = &reply.answer
    else {
        panic!(
            "the re-read ahead of the saturated write returns a page: {:?}",
            reply.answer
        );
    };
    let returned = returned.clone();
    assert_eq!(
        (returned.version(), returned.value()),
        (planted_at, &planted),
        "the re-read returns the planted page one version above the fence write"
    );
    assert_eq!(fencing.shown(&reply), None);
    let Ok(Cover::Next(saturating)) = fencing.cover_end(reply) else {
        panic!("the re-read's step answers the saturated write as the next request, and no rebase");
    };
    assert_eq!(
        fencing.known(0),
        Some(&returned),
        "the returned read is the known value ahead of the saturated write"
    );
    let key = Key::Page(shard(), 0);
    assert!(
        write_then_reread(&trace.take(), key, fence_write),
        "the store received the rejected write on the fence write's version and then its re-read"
    );
    let committed = commits(&store, 0);
    store.schedule(Arm::Timeout { commit: false });
    let timed_out = saturating.run(&mut lane);
    let saturated = holding(earlier().get(), true, &[]).encode();
    assert!(
        matches!(
            &trace.take()[..],
            [Request::Write(written, Write::Exact { expect, value })]
                if *written == key && *expect == planted_at && *value == saturated
        ),
        "one exact write of the saturated page follows, on the version of the returned read"
    );
    let applied = fencing.cover_end(timed_out);
    assert!(matches!(applied, Ok(Cover::Unresolved)), "{applied:?}");
    assert_eq!(
        fencing.known(0),
        Some(&returned),
        "the returned read remains the basis behind the timed-out write"
    );
    assert_eq!(
        (commits(&store, 0), page(&store, 0)),
        (committed, planted),
        "the saturated write did not commit"
    );
    assert_eq!(stored_version(&store, 0), planted_at);
}
