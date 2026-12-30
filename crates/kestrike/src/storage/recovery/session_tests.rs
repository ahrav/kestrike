//! Session derivation over the simulated store: the old medium rule reissues a generation under a stale lowered
//! slot while the store-derived session never repeats; every unknown outcome of the `E` bump refuses without a
//! re-read licensing the attempt, and each acknowledged bump from `E = n` activates the one session of the even
//! epoch `2n + 2`.

use std::cell::Cell;

use super::layout::{Slot, first_slot};
use super::root::{Decision, Probed, Root, decide};
use super::session::{Session, SessionRefusal, candidate};
use crate::failover::records::ShardRecord;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Bumped, Key, StoreError};
use crate::storage::store_tests::{
    OWNER, UNKNOWN, attempt, client, committed, record, reread_and_proceed, seeded, shard, stored,
};

/// A store holding the shard record at generation `generation` with `E = attempts`.
fn store_at(generation: u64, attempts: u32) -> Shared {
    store_on(shard(), generation, attempts)
}

fn store_on(shard: crate::net::ownership::Shard, generation: u64, attempts: u32) -> Shared {
    let store = Shared::new();
    let record = ShardRecord {
        shard,
        generation: ShardGeneration::new(generation).unwrap(),
        attempts,
        ..crate::storage::store_tests::record()
    };
    client(&store).create_shard(record).unwrap();
    store
}

fn bump(store: &Shared) -> Result<Bumped, StoreError> {
    attempt(&mut client(store), OWNER)
}

/// `shard`'s acknowledged bump `E: attempts -> attempts + 1` at `generation` activates the returned session.
pub(crate) fn session_on(
    shard: crate::net::ownership::Shard,
    generation: u64,
    attempts: u32,
) -> Session {
    let store = store_on(shard, generation, attempts);
    let mut client = client(&store);
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    Session::activate(client.bump(&read).unwrap()).unwrap()
}

/// The session of the acknowledged bump `E: attempts -> attempts + 1` at `generation`.
pub(crate) fn session_at(generation: u64, attempts: u32) -> Session {
    Session::activate(bump(&store_at(generation, attempts)).unwrap()).unwrap()
}

pub(crate) fn session_over(record: ShardRecord) -> Session {
    let store = Shared::new();
    client(&store).create_shard(record).unwrap();
    Session::activate(bump(&store).unwrap()).unwrap()
}

/// A fresh session at generation 1 for each call on the calling thread, each above every earlier one since the
/// sequence last restarted: the first is `2^32 + 2`, so an attach that follows another on the same medium writes a
/// higher session.
pub(crate) fn next_session() -> Session {
    next_session_on(shard())
}

/// [`next_session`] on `shard`: the next session of the calling thread's sequence, at generation 1 of `shard`'s own record, so a fixture's volume attached under it announces that shard.
pub(crate) fn next_session_on(shard: crate::net::ownership::Shard) -> Session {
    DRAWN.set(DRAWN.get() + 1);
    session_on(shard, 1, NEXT.replace(NEXT.get() + 1))
}

/// The encoded session the calling thread's next [`next_session`] returns.
pub(crate) fn upcoming_session() -> u64 {
    session_at(1, NEXT.get()).get()
}

thread_local! {
    static NEXT: Cell<u32> = const { Cell::new(0) };
    static DRAWN: Cell<u64> = const { Cell::new(0) };
}

impl Session {
    /// The number of sessions the calling thread has drawn through [`next_session`].
    pub(crate) fn fixture_draws() -> u64 {
        DRAWN.get()
    }

    /// For generation 1, this session's committed attempt count sets a lower bound on the calling thread's
    /// [`next_session`] position; other generations leave the position unchanged.
    pub(crate) fn continue_fixture_sequence(&self) {
        if self.generation().get() == 1 {
            NEXT.set(NEXT.get().max(self.target().attempts));
        }
    }
}

/// Restarts the calling thread's [`next_session`] sequence at `2^32 + 2`. When the returned guard drops, on return
/// or unwind, the sequence continues above both its position before the restart and every session drawn since.
#[must_use = "the sequence continues above its earlier position once the guard drops"]
pub(crate) fn restart_sessions() -> Restarted {
    Restarted(NEXT.replace(0), std::marker::PhantomData)
}

/// The [`next_session`] position before a [`restart_sessions`], on the thread that restarted it: the raw-pointer
/// marker keeps the guard on that thread, so its drop sets that thread's sequence.
pub(crate) struct Restarted(u32, std::marker::PhantomData<*const ()>);

impl Drop for Restarted {
    fn drop(&mut self) {
        NEXT.set(NEXT.get().max(self.0));
    }
}

/// The medium rule the session replaces, kept as the control: one above the higher valid root generation.
fn medium_rule(a: Option<u64>, b: Option<u64>) -> u64 {
    a.max(b).map_or(1, |highest| highest + 1)
}

/// Whether successive attaches wrote strictly increasing values, which NO-REISSUE requires.
fn strictly_increase(issued: &[u64]) -> bool {
    issued.windows(2).all(|pair| pair[0] < pair[1])
}

fn probe(generation: u64) -> Probed {
    let root = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    Some(Ok((super::FormatId([7; 16]), root)))
}

/// Identical probe readings make the medium rule issue one generation twice; two acknowledged bumps of one shard
/// record give two sessions.
#[test]
fn identical_probes_issue_one_generation() {
    for (a, b, issued) in [
        (None, None, 1),
        (Some(5), None, 6),
        (None, Some(5), 6),
        (Some(5), Some(4), 6),
    ] {
        let old = [medium_rule(a, b), medium_rule(a, b)];
        assert_eq!(old, [issued; 2], "{a:?} {b:?}");
        assert!(
            !strictly_increase(&old),
            "{a:?} {b:?}: the medium rule reissues"
        );
    }
    let store = store_at(3, 0);
    let first = Session::activate(bump(&store).unwrap()).unwrap();
    let second = Session::activate(bump(&store).unwrap()).unwrap();
    let new = [first.get(), second.get()];
    assert_eq!(new, [(3 << 32) | 2, (3 << 32) | 4]);
    assert!(strictly_increase(&new));
}

/// Three attaches over slots holding 5 in A and 4 in B. Each attach reads both slots, and `issue` gives the value it
/// writes and the slot its first RESET copy goes to; the attach crashes before its second copy, and a stale
/// generation-4 write then lands on the slot the first copy reached, so the next attach reads 5 and 4 again.
/// Returns the value each attach wrote.
fn crash_and_lower(mut issue: impl FnMut(u64, u64) -> (u64, Slot)) -> Vec<u64> {
    let mut slots = (5, 4);
    let mut written = Vec::new();
    for _ in 0..3 {
        let (value, first) = issue(slots.0, slots.1);
        written.push(value);
        match first {
            Slot::A => slots.0 = 4,
            Slot::B => slots.1 = 4,
        }
    }
    written
}

/// A stale attempt overwrites the higher root slot with a lower generation. The control applying the medium rule
/// reissues the generation the crashed attach wrote; the store-derived sessions of the same attaches never repeat,
/// and each RESET decision over the lowered slot writes the new session.
#[test]
fn stale_slot_lowering_never_reissues() {
    let old = crash_and_lower(|a, b| {
        (
            medium_rule(Some(a), Some(b)),
            first_slot(Some((a, 0)), Some((b, 0))),
        )
    });
    assert_eq!(old, [6, 6, 6]);
    assert!(!strictly_increase(&old), "the medium rule reissues 6");

    let store = store_at(1, 0);
    let new = crash_and_lower(|a, b| {
        let session = Session::activate(bump(&store).unwrap()).unwrap();
        let expected = session.get();
        let Decision::Reset { session, first, .. } = decide(&probe(a), &probe(b), &session) else {
            panic!("the lowered slot holds no root at or above the session");
        };
        assert_eq!(session, expected, "the RESET writes the attach's session");
        (session, first)
    });
    assert_eq!(new, [(1 << 32) | 2, (1 << 32) | 4, (1 << 32) | 6]);
    assert!(strictly_increase(&new));
}

/// A timeout or failure of the `E` bump, in the arm that commits and the one that does not, leaves the attempt
/// without a witness, so it has no session. A second attempt's own acknowledged bump yields its session; the
/// control that re-reads the shard record and takes the attempt it shows consumed shares that session.
#[test]
fn unknown_outcome_refuses_without_reread() {
    for arm in UNKNOWN {
        let store = store_at(2, 0);
        let mut first = client(&store);
        let read = first.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        store.schedule(arm);
        assert_eq!(
            first.bump(&read).map(|_| ()),
            Err(StoreError::Unknown),
            "{arm:?}"
        );
        let second = Session::activate(bump(&store).unwrap()).unwrap();
        let (generation, consumed) = reread_and_proceed(&mut first).unwrap();
        let control = (u64::from(generation.get() as u32) << 32) | u64::from(2 * consumed + 2);
        assert_eq!(
            control,
            second.get(),
            "{arm:?}: the re-read control shares the second attempt's session"
        );
    }
}

/// The values of `E` the first bump of [`bump_then_two_more`] starts from.
const STARTS: [u32; 2] = [0, 5];

/// What one run over the shard record at generation 3 showed: what the first bump gave its attempt, `E` as the
/// re-read after it showed it, and what each of the two bumps after the re-read gave its attempt. A bump gives its
/// attempt the store's refusal or the encoded session its witness activated.
type Bumps = (Result<u64, StoreError>, u32, [Result<u64, StoreError>; 2]);

/// One run from `E = start` at generation 3: a client reads the record and bumps `E`, with `arm` scheduled before
/// the bump's write when one is given; a second client then re-reads the record and makes two attempts.
fn bump_then_two_more(arm: Option<Arm>, start: u32) -> Bumps {
    let activated = |bumped: Result<Bumped, StoreError>| {
        bumped.map(|witness| Session::activate(witness).unwrap().get())
    };
    let store = store_at(3, start);
    let mut first = client(&store);
    let read = first.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    if let Some(arm) = arm {
        store.schedule(arm);
    }
    let first = activated(first.bump(&read));
    let mut second = client(&store);
    let reread = second
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap()
        .value()
        .attempts;
    let later = [
        activated(attempt(&mut second, OWNER)),
        activated(attempt(&mut second, OWNER)),
    ];
    (first, reread, later)
}

/// The encoded session of the acknowledged bump from `E = n` at generation 3: the even epoch `2n + 2`, one above
/// the attempt's candidate epoch.
fn session_from(n: u32) -> Result<u64, StoreError> {
    let epoch = candidate(n).unwrap() + 1;
    assert_eq!((epoch % 2, epoch), (0, 2 * n + 2));
    Ok((3 << 32) | u64::from(epoch))
}

/// A timeout or a failure of the bump's write, committed or not, returns `Unknown` from `E = 0` and from `E = 5`:
/// the attempt holds no witness and no session. The re-read shows `E = m`, one above the start exactly when the
/// write committed, and two acknowledged bumps from there activate the distinct sessions of the even epochs
/// `2m + 2` and `2m + 4`.
#[test]
fn an_unknown_bump_outcome_yields_no_witness_and_no_session() {
    for arm in UNKNOWN {
        for start in STARTS {
            let (first, reread, later) = bump_then_two_more(Some(arm), start);
            let shown = start + u32::from(committed(arm));
            assert_eq!(
                reread, shown,
                "premise: the re-read shows the write's arm: {arm:?} from {start}"
            );
            assert_eq!(
                first,
                Err(StoreError::Unknown),
                "an E bump whose outcome is unknown gave its attempt a witness or another answer: \
                 {arm:?} from {start}"
            );
            assert_eq!(
                later,
                [session_from(shown), session_from(shown + 1)],
                "each acknowledged bump after the re-read yields its one session: {arm:?} from {start}"
            );
            assert_ne!(later[0], later[1], "{arm:?} from {start}");
        }
    }
}

/// With no fault scheduled the first bump is acknowledged and activates the session of epoch `2n + 2`; the two
/// bumps after the re-read, which shows `E = n + 1`, activate `2n + 4` and `2n + 6`.
#[test]
fn an_acknowledged_bump_yields_its_one_session() {
    for start in STARTS {
        let (first, reread, later) = bump_then_two_more(None, start);
        assert_eq!(
            reread,
            start + 1,
            "premise: the re-read shows the acknowledged write: from {start}"
        );
        assert_eq!(first, session_from(start), "from {start}");
        assert_eq!(
            later,
            [session_from(start + 1), session_from(start + 2)],
            "from {start}"
        );
    }
}

/// An attempt whose activated epoch would pass `ActivatedEpoch::MAX` refuses, as does `g = 2^32 - 1`; the last
/// admitted attempt activates `a = 2^32 - 4`, and every candidate epoch is odd.
#[test]
fn exhaustion_refuses_and_epochs_keep_their_parity() {
    let last = crate::failover::records::ATTEMPTS_MAX - 1;
    let session = session_at(5, last);
    assert_eq!(
        session.epoch().get(),
        crate::net::ownership::ActivatedEpoch::MAX
    );
    assert_eq!(
        session.get(),
        (5 << 32) | u64::from(crate::net::ownership::ActivatedEpoch::MAX)
    );
    let highest = session_at(u64::from(u32::MAX) - 1, 0);
    assert_eq!(highest.generation().get(), u64::from(u32::MAX) - 1);
    assert_eq!(highest.get(), (u64::from(u32::MAX - 1) << 32) | 2);
    let exhausted = bump(&store_at(u64::from(u32::MAX), 0)).unwrap();
    assert_eq!(
        Session::activate(exhausted),
        Err(SessionRefusal::GenerationExhausted)
    );
    assert_eq!(
        bump(&store_at(5, last + 1)).map(|_| ()),
        Err(StoreError::AttemptsExhausted)
    );
    for n in [0, 1, 7, last] {
        assert_eq!(candidate(n).unwrap() % 2, 1);
        assert_eq!(candidate(n).unwrap() + 1, session_at(1, n).epoch().get());
    }
}

/// The restart guard keeps sessions increasing across normal return and unwind: the draw after a guard exceeds
/// every session drawn before it and inside its scope.
#[test]
fn a_restart_guard_continues_the_sequence_above_every_earlier_draw() {
    let before = next_session().get();
    drop(restart_sessions());
    assert_eq!(next_session().get(), before + 2, "a body with no draw");

    let before = next_session().get();
    let inner = {
        let _restarted = restart_sessions();
        (0..4).map(|_| next_session().get()).max().unwrap()
    };
    let after = next_session().get();
    assert!(after > inner && after > before, "{before} {inner} {after}");

    let before = next_session().get();
    let unwound = std::panic::catch_unwind(|| {
        let _restarted = restart_sessions();
        panic!("the body unwinds");
    });
    assert!(unwound.is_err());
    assert_eq!(
        next_session().get(),
        before + 2,
        "an unwound body with no draw"
    );
}

/// What one attempt on the seeded store, `E = 0`, left when its bump met an arm.
struct Attempted {
    /// What the attempt's bump returned.
    first: Result<Bumped, StoreError>,
    /// `E` in the stored shard record after that bump.
    consumed: u32,
    /// The attempt the re-read control shows consumed before the next attempt, `E - 1`.
    reread: Option<u32>,
    /// The session the next attempt activates by its own read and acknowledged bump.
    next: Session,
}

/// One owner's attempt on the seeded store whose bump meets `arm`, then a second attempt.
fn attempted(arm: Arm) -> Attempted {
    let store = seeded();
    assert_eq!(
        stored(&store).1.attempts,
        0,
        "premise: the store starts at E = 0"
    );
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(
        read.value().owner.get(),
        OWNER,
        "premise: the reader owns the shard"
    );
    store.schedule(arm);
    let first = owner.bump(&read);
    let consumed = stored(&store).1.attempts;
    let reread = reread_and_proceed(&mut owner).map(|(_, n)| n);
    let next = Session::activate(bump(&store).unwrap()).unwrap();
    Attempted {
        first,
        consumed,
        reread,
        next,
    }
}

/// A session's generation and activated epoch.
fn fields(session: &Session) -> (u64, u32) {
    (session.generation().get(), session.epoch().get())
}

/// A compare-and-swap of `E` whose outcome is unknown, from a timeout that committed and one that did not,
/// yields no witness, so the attempt activates no epoch; the next attempt's own acknowledged bump activates
/// the epoch of the `n` it read, which is the void attempt's `n` exactly when that timeout did not commit.
/// The stored `E` and the re-read control show which arm ran, and the sessions of the two arms share the
/// record's generation and lie one attempt apart.
#[test]
fn cas_timeout_refuses_both_arms() {
    let generation = record().generation.get();
    let sessions = [true, false].map(|commit| {
        let seen = attempted(Arm::Timeout { commit });
        let void = u32::from(commit);
        assert_eq!(
            (seen.consumed, seen.reread),
            (void, commit.then_some(0)),
            "premise: the stored E and a re-read show attempt 0 consumed exactly when the write committed: \
             commit {commit}"
        );
        assert_eq!(seen.first, Err(StoreError::Unknown), "commit {commit}");
        assert_eq!(
            fields(&seen.next),
            (generation, 2 * void + 2),
            "commit {commit}"
        );
        assert!(
            candidate(void).unwrap() < seen.next.epoch().get(),
            "commit {commit}"
        );
        seen.next
    });
    let [after_commit, after_loss] = &sessions;
    assert_eq!(
        after_commit.generation(),
        after_loss.generation(),
        "one generation in both arms"
    );
    assert_eq!(
        after_commit.epoch().get() - after_loss.epoch().get(),
        2,
        "one attempt apart: 2(n + 1) + 2 against 2n + 2"
    );
    assert_ne!(after_commit.get(), after_loss.get());
}

/// The control of [`cas_timeout_refuses_both_arms`]: the same attempt with its bump acknowledged yields the
/// witness, which names the shard and attempt 0 and, activated after the next attempt's session, gives the
/// session `(g, 2)`; the next attempt activates `(g, 4)`.
#[test]
fn an_acknowledged_bump_yields_the_witness_and_one_session() {
    let generation = record().generation.get();
    let seen = attempted(Arm::Pass);
    assert_eq!(seen.consumed, 1);
    let bumped = seen.first.expect("an acknowledged bump yields its witness");
    assert_eq!((bumped.shard(), bumped.attempt()), (shard(), 0));
    let session = Session::activate(bumped).unwrap();
    assert_eq!(fields(&session), (generation, 2));
    assert_eq!(fields(&seen.next), (generation, 4));
}

/// A takeover's acknowledged compare-and-swap activates the successor's session `(g, 2E + 2)` naming the successor as
/// owner, and a restart bump over the same read activates nothing: the store-derived sessions of one shard record
/// stay distinct across the two writes that consume an attempt.
#[test]
fn a_takeover_witness_activates_the_successors_session_once() {
    use crate::storage::store_tests::SPARE;
    let store = Shared::new();
    let standby = crate::failover::records::Host::new(SPARE).unwrap();
    let record = ShardRecord {
        generation: ShardGeneration::new(3).unwrap(),
        attempts: 4,
        standby: Some(standby),
        ..crate::storage::store_tests::record()
    };
    client(&store).create_shard(record).unwrap();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let mut successor = client(&store);
    let taken = successor
        .take_over(
            &read,
            crate::failover::retire::Target::of(read.value()),
            standby,
        )
        .unwrap();
    let session = Session::activate(taken).unwrap();
    assert_eq!(session.get(), (3 << 32) | 10);
    assert_eq!(
        session.target().owner,
        crate::failover::records::Host::new(SPARE).unwrap()
    );
    assert_eq!(
        owner.bump(&read).map(drop),
        Err(StoreError::Refused(
            crate::storage::store::Refusal::Condition
        ))
    );
    let next = bump(&store).unwrap_err();
    assert_eq!(
        next,
        StoreError::Refused(crate::storage::store::Refusal::Condition)
    );
    let mut rereader = client(&store);
    let current = rereader.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let successor_session = Session::activate(rereader.bump(&current).unwrap()).unwrap();
    assert!(successor_session.get() > session.get());
    assert_eq!(successor_session.get(), (3 << 32) | 12);
}
