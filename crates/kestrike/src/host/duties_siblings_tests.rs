//! The exits of a split volume whose two owners give each other the words of [`Siblings`]. Both owners run on one
//! thread, one turn each at a time, each over a device, a client and a clock of its own.

use super::*;
use crate::failover::planned::{Deadline, Kind, State as Drain};
use crate::failover::records::{ERA, EventKind, Host, RecordedPair};
use crate::failover::report::Resume;
use crate::failover::takeover::tests::{c_host, c_pair};
use crate::host::duties::roll_tests::hosted;
use crate::host::duties::siblings::LEAVES_US;
use crate::host::duties::status::Linked;
use crate::host::duties::tests::{TEST_VIEW_US, brisk_periods, rewrite};
use crate::host::duties::transfer_tests::{key, sealed};
use crate::host::link::{Link, Status, encode_status};
use crate::host::serve::loop_tests::ROUND_US;
use crate::host::serve::{teardown, turn};
use crate::host::siblings::Siblings;
use crate::net::DrainStage;
use crate::storage::CommandToken;
use crate::storage::DeviceStatus;
use crate::storage::device::sim::{Fault, Stage as Step};
use crate::storage::warm_sim::prefix;

/// A store that leaves each write of the record `deaf` names without an answer and commits none of them.
#[derive(Clone)]
struct Wire {
    inner: Shared,
    deaf: Rc<Cell<Option<Key>>>,
}

impl Store for Wire {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        match self.deaf.get() == Some(*key) {
            true => Outcome::Unknown,
            false => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// Turns the named ranges in order, one turn each, until the condition holds, at most 4,000 times.
macro_rules! until {
    ($what:expr, [$($range:ident),*], $done:expr) => {{
        let mut left = 4_000;
        while !$done {
            left -= 1;
            assert!(left > 0, "{}: {:?}", $what, [$($range.stands()),*]);
            $($range.turn();)*
        }
    }};
}

const LOADED: [u8; 3] = [1, 2, 3];
const LONG_US: u64 = 1 << 50;

/// One owner of the volume, from its open to the end of its teardown.
struct Range<'w, 'd> {
    owner: Option<TestOwner<'w>>,
    rounds: Rounds<'w>,
    storage: &'w Storage<TestPlatform>,
    duties: Duties<'d, Wire, MemLog, TestPlatform>,
    stop: std::sync::atomic::AtomicBool,
    now: u64,
    turns: u64,
    asks: bool,
    get: Option<(u8, RequestId, Vec<u8>)>,
    hits: u64,
    filling: Filling<'w>,
    held: Vec<CommandToken>,
    /// The exit of the tenure, whose teardown is [`Range::end`]'s.
    exit: Option<Exit>,
}

impl<'w> Range<'w, '_> {
    fn turn(&mut self) {
        let Some(owner) = self.owner.as_mut().filter(|_| self.exit.is_none()) else {
            return;
        };
        self.now = self.rounds.round();
        self.turns += 1;
        let (duties, storage) = (&mut self.duties, self.storage);
        self.exit = turn(
            &HostGate::qualified(),
            owner,
            &self.stop,
            self.now,
            &mut |owner: &mut TestOwner<'w>, now| {
                tick_fills(storage, now);
                duties.turn(owner, now)
            },
            (&mut true, &mut std::io::sink()),
        );
        self.fetch();
    }

    /// Keeps one GET of a loaded object live and counts each that returns the object's bytes.
    fn fetch(&mut self) {
        let active = self.rounds.client.borrow().state() == SessionState::Active;
        if let Some((n, id, bytes)) = self.get.as_mut() {
            if let Some(outcome) = self.rounds.fetched(*id, bytes) {
                self.hits += u64::from(outcome == Fetched::Complete && !bytes.is_empty());
                let _ = n;
                self.get = None;
            }
        } else if active && self.asks {
            let n = LOADED[(self.hits % 3) as usize];
            self.get = self.rounds.try_get(n).ok().map(|id| (n, id, Vec::new()));
        }
    }

    fn end(&mut self) {
        let owner = self.owner.take().expect("the tenure ended once");
        let torn = teardown(
            &HostGate::qualified(),
            owner,
            || self.rounds.round(),
            u64::MAX,
        );
        let proof = torn.map(|shutdown| shutdown.proof).map_err(|_| "kept");
        assert_eq!(proof, Ok(crate::storage::Quiesced::AllReturned));
    }

    fn owner(&self) -> &TestOwner<'w> {
        self.owner.as_ref().expect("the tenure stands")
    }

    fn drain(&self) -> (Option<Drain>, Option<DrainStage>) {
        (self.duties.planned_state(), self.owner().draining())
    }

    fn stands(&self) -> String {
        match &self.exit {
            Some(exit) => format!("ended {exit:?}"),
            None => format!(
                "{:?} over {:?}",
                self.drain(),
                self.owner().authority_state()
            ),
        }
    }

    fn closed(&self) -> bool {
        self.owner().blockers().is_none_or(|held| !held.open)
    }

    fn serves(&self) -> bool {
        let state = self.owner.as_ref().map(|owner| owner.authority_state());
        state == Some(State::Serving) && self.exit.is_none() && self.drain() == (None, None)
    }

    fn settled(&self) -> bool {
        self.duties.open == Open::Opened && self.duties.viewing.is_none() && self.serves()
    }

    fn deliver(&mut self, record: &ShardRecord, kind: Kind, n: u8) {
        self.duties.deliver(&sealed(record, kind, n));
    }

    /// Starts a FILL of object 9 and holds its payload write at the device.
    fn hold_a_write(&mut self) {
        let bytes = [&object_key(9)[..4], &[0x5a; 40][..]].concat();
        let device = self.rounds.control.clone();
        let owner = self.owner.as_mut().expect("the tenure stands");
        for _ in 0..8 {
            let filled = fill(owner, self.storage, &mut self.filling, (9, &bytes));
            assert!(filled.is_none(), "premise: the fill waits for its write");
            for (token, candidate) in
                (device.ready(Step::Execute).into_iter()).zip(device.candidates(Step::Execute))
            {
                let [.., operation, _, _, high, mid, low] = candidate.0;
                let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
                if operation == 1 && unit >= prefix() && !self.held.contains(&token) {
                    device.hold(token);
                    self.held.push(token);
                }
            }
            if !self.held.is_empty() {
                return;
            }
            owner.poll(self.now);
        }
        panic!("premise: the fill has a write at the device");
    }

    fn release(&mut self, fault: Option<Fault>) {
        for token in std::mem::take(&mut self.held) {
            if let Some(fault) = fault {
                self.rounds.control.fault(token, fault);
            }
            self.rounds.control.release(token);
        }
    }
}

impl World {
    /// A split volume whose two ranges each published a checkpoint that names the loaded objects, and whose leading
    /// shard names C, enrolled on the volume, as its standby once `stood` runs.
    fn filled() -> Self {
        let world = Self::new();
        assert_eq!(life(&world, None, &LOADED), Ok(true), "premise: the fills");
        world
    }

    fn stood(&self) {
        rewrite(&self.store, Key::Shard(shard()), |record: ShardRecord| {
            ShardRecord {
                standby: Some(c_host()),
                ..record
            }
        });
        let volume = fresh_tests::volume_record().volume;
        rewrite(
            &self.store,
            Key::Volume(volume),
            |mut record: VolumeRecord| {
                let attach = record.push(EventKind::Attach, c_host(), ERA).unwrap();
                record.pairs.push(RecordedPair {
                    host: c_host(),
                    pair: c_pair(),
                    attach,
                    limits: None,
                });
                record
            },
        );
    }

    /// The owner and the attempt of each range's record.
    fn tenures(&self) -> [(Host, u32); 2] {
        [0, 1].map(|range| {
            let record = self.record(range).expect("the range has its record");
            (record.owner, record.attempts)
        })
    }
}

/// How the ranges of a case are built: the cap of an exit, and the time of one unit of a capture pass.
#[derive(Clone, Copy)]
struct Built {
    deadline_us: u64,
    unit_ns: u64,
    /// Whether range 0's duties hold the words.
    words: bool,
}

const LONG: Built = Built {
    deadline_us: LONG_US,
    unit_ns: 100_000,
    words: true,
};

fn within(deadline_us: u64) -> Built {
    Built {
        deadline_us,
        ..LONG
    }
}

struct Words<'d> {
    siblings: &'d Siblings,
    deaf: &'d Rc<Cell<Option<Key>>>,
    links: &'d [Link; 2],
}

/// Runs `body` over the owner of `range`, opened by its own Report and, for range 1, its own follow.
fn seated<R>(
    (world, lead): (&World, &Lead<Reserving>),
    (words, range, built): (&Words<'_>, usize, Built),
    body: impl FnOnce(&mut Range<'_, '_>) -> R,
) -> R {
    ranged(world, (lead, &Fuse::default()), range, |stage| {
        let stage = stage.map_err(|short| short.unbrought.exit.clone());
        let mut stage = stage.unwrap_or_else(|exit| panic!("range {range} ended {exit:?}"));
        let store = Wire {
            inner: stage.store.clone(),
            deaf: Rc::clone(words.deaf),
        };
        let policy = crate::host::duties::capture_tests::policy_paced(
            crate::host::duties::step_tests::NEVER,
            (1 << 12, 1 << 12),
            1 << 12,
            built.unit_ns,
        );
        let cap = Deadline::new(built.deadline_us).unwrap();
        let mut duties = step_duties_on(&stage, store, Some(policy), STEP_US)
            .rolling(cap, 0)
            .requesting(key(), cap)
            .composing(hosted())
            .linked(Linked {
                link: &words.links[range],
                run: crate::host::link::tests::run(1),
                status_us: 1,
                recovery: None,
                ended: None,
            });
        if built.words || range > 0 {
            duties = duties.beside(words.siblings, range);
        }
        duties.periods = brisk_periods().with_step(NonZeroU64::new(STEP_US).unwrap());
        body(&mut Range {
            owner: stage.owner.take(),
            storage: stage.storage,
            rounds: stage.rounds,
            duties,
            stop: Default::default(),
            now: 0,
            turns: 0,
            asks: true,
            get: None,
            hits: 0,
            filling: None,
            held: Vec::new(),
            exit: None,
        })
    })
}

/// Opens both ranges of `world` and runs `body` once each settled its open, with C the leading shard's standby.
fn both<R>(
    world: &World,
    built: Built,
    body: impl FnOnce(&Lead<Reserving>, &Words<'_>, &mut Range<'_, '_>, &mut Range<'_, '_>) -> R,
) -> R {
    let _reserve = plan_reserve_in_small();
    let lead = world.lead(&Fuse::default()).expect("the holder's start");
    let siblings = Siblings::default();
    let (deaf, links) = (Rc::default(), <[Link; 2]>::default());
    let words = Words {
        siblings: &siblings,
        deaf: &deaf,
        links: &links,
    };
    let own = (world, &lead);
    seated(own, (&words, 0, built), |zero| {
        seated(own, (&words, 1, built), |one| {
            world.stood();
            until!(
                "both opens settle",
                [zero, one],
                zero.settled() && one.settled() && zero.hits > 0 && one.hits > 0
            );
            body(&lead, &words, zero, one)
        })
    })
}

fn transfer() -> Kind {
    Kind::Transfer { target: c_host() }
}

fn moved(world: &World, range: usize) -> bool {
    world.tenures()[range].0 == c_host()
}

/// Range 0's transfer waits for the word of range 1, which waits for its open write. Range 0 serves hits meanwhile, and
/// it transfers behind range 1's withdrawal alone.
#[test]
fn a_transfer_goes_out_behind_the_last_open_write_of_the_other_range() {
    let world = World::filled();
    let before = both(&world, LONG, |_, words, zero, one| {
        let before = world.tenures();
        one.hold_a_write();
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!(
            "range 1 seals",
            [zero, one],
            one.drain() == (Some(Drain::Sealed), Some(DrainStage::Mutations))
        );
        let (hits, views) = (zero.hits, one.duties.views);
        for _ in 0..400 {
            zero.turn();
            one.turn();
        }
        assert_eq!((&zero.exit, &one.exit), (&None, &None));
        let due = 400 * ROUND_US / one.duties.periods.view_us + 1;
        assert!(
            one.duties.views - views <= due,
            "range 1 views at its period"
        );
        assert_eq!(
            zero.drain(),
            (Some(Drain::FillsStopped), Some(DrainStage::Fills)),
            "range 0 takes INVALIDATEs while it waits"
        );
        assert!(zero.hits > hits, "range 0 serves hits while it waits");
        assert_eq!(world.tenures(), before);
        one.release(None);
        until!("range 1 is out", [zero, one], one.exit.is_some());
        assert_eq!(one.exit, Some(Exit::Rerun(Rerun::Planned)));
        assert!(one.closed(), "range 1 is closed on the turn of its word");
        assert!(!moved(&world, 0), "range 1 is out ahead of the transfer");
        assert!(words.siblings.holds(1));
        let record = world.record(1).unwrap();
        let suffix = *record.ancestry.as_slice().last().unwrap();
        assert_eq!(Some(suffix.certified), settled_end(one.storage));
        until!("range 0 transfers", [zero], zero.exit.is_some());
        assert_eq!(zero.exit, Some(Exit::Stopped));
        assert!(words.siblings.holds(1), "range 1 stays out behind it");
        zero.end();
        one.end();
        before
    });
    let [(_, leading), following] = before;
    assert_eq!(world.tenures(), [(c_host(), leading + 1), following]);
}

/// A drain of range 1 that fails resumes range 0 `cut`, with each range serving on in its own tenure.
#[test]
fn a_failed_drain_of_the_other_range_resumes_the_transfer_and_both_serve_on() {
    type Break = fn(&Words<'_>, &mut Range<'_, '_>);
    let certify: Break = |words, _| words.deaf.set(Some(Key::Shard(shards()[1])));
    let write: Break = |_, one| {
        one.release(Some(Fault::Status(DeviceStatus::Kernel(-libc::EIO))));
    };
    for (name, breaks) in [("the certify", certify), ("a write", write)] {
        let world = World::filled();
        both(&world, LONG, |_, words, zero, one| {
            let before = world.tenures();
            one.hold_a_write();
            zero.deliver(&world.record(0).unwrap(), transfer(), 1);
            until!(
                name,
                [zero, one],
                one.drain().0 == Some(Drain::FillsStopped)
            );
            breaks(words, one);
            if name == "the certify" {
                one.release(None);
            }
            until!(name, [zero, one], zero.drain() == (None, None));
            words.deaf.set(None);
            let hits = (zero.hits, one.hits);
            until!(
                name,
                [zero, one],
                zero.hits > hits.0 + 3 && one.hits > hits.1 + 3
            );
            assert!(zero.serves(), "{name}");
            // The storage of a failed write asks for a roll of its own tenure, as it does behind any transfer.
            let rolls = one.duties.roll_due();
            assert_eq!((rolls, one.serves()), (name == "a write", !rolls), "{name}");
            assert!(!words.siblings.holds(1), "{name}");
            assert_eq!(world.tenures(), before, "{name}");
            let exit = zero.duties.ending_status();
            assert!(exit.is_none(), "{name}: {exit:?}");
        });
    }
}

/// A follower that never answers costs range 0 a resume and no more: hits all the while, no attempt, and a FILL behind
/// the resume.
#[test]
fn a_range_that_never_answers_costs_the_leading_one_a_resume_at_its_deadline() {
    let world = World::filled();
    both(&world, within(20_000), |_, words, zero, _| {
        let before = world.tenures();
        let (hits, asked) = (zero.hits, zero.now);
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!("range 0 drains", [zero], zero.drain().0.is_some());
        until!("range 0 resumes", [zero], zero.drain() == (None, None));
        let waited = zero.now - asked;
        assert!((20_000..22_000).contains(&waited), "{waited} us");
        assert_eq!(
            crate::host::duties::roll_tests::resumed_reason(),
            Some(Resume::Deadline)
        );
        assert!(
            zero.hits >= hits + 10,
            "{} hits in the wait",
            zero.hits - hits
        );
        assert!(zero.serves() && !words.siblings.holds(1));
        assert_eq!(world.tenures(), before);
        let bytes = [&object_key(8)[..4], &[0x5a; 40][..]].concat();
        let mut filled = None;
        until!("a fill behind it", [zero], {
            let owner = zero.owner.as_mut().unwrap();
            filled = fill(owner, zero.storage, &mut zero.filling, (8, &bytes)).or(filled);
            filled.is_some()
        });
        assert_eq!(filled, Some(Ok(())));
    });
}

/// Range 0's own cut fails behind the word of range 1. Range 0 resumes in place, and range 1 opens again under the
/// same leading attempt with one attempt more. A second exit asked while range 1 is still down waits for its open.
#[test]
fn a_range_that_stood_down_follows_again_behind_the_resume_and_answers_the_next_exit_itself() {
    let world = World::filled();
    both(&world, LONG, |lead, words, zero, one| {
        let before @ [leading, (own, following)] = world.tenures();
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!("range 1 is out", [zero, one], one.exit.is_some());
        words.deaf.set(Some(Key::Shard(shard())));
        until!("range 0 resumes", [zero], zero.drain() == (None, None));
        words.deaf.set(None);
        assert_eq!(
            crate::host::duties::roll_tests::resumed_reason(),
            Some(Resume::Store)
        );
        assert!(!words.siblings.holds(1), "nothing keeps range 1 out");
        until!("range 0 serves on", [zero], zero.settled());

        // Range 1 stands between its close and its end, and range 0's next exit asks for it.
        zero.deliver(&world.record(0).unwrap(), transfer(), 2);
        until!("range 0 drains again", [zero], zero.drain().0.is_some());
        for _ in 0..100 {
            zero.turn();
        }
        assert_eq!(zero.drain().0, Some(Drain::FillsStopped));
        assert_eq!(world.tenures(), before, "its old answer moved nothing");
        assert!(!words.siblings.holds(1));
        one.end();
        seated((&world, lead), (words, 1, LONG), |again| {
            let under = world.record(1).unwrap().follow.map(|follow| follow.under);
            assert_eq!(world.tenures(), [leading, (own, following + 1)]);
            assert_eq!(under, Some(leading.1));
            again.asks = true;
            until!("range 1 serves again", [zero, again], again.hits > 0);
            until!("range 1 is out again", [zero, again], again.exit.is_some());
            assert!(!moved(&world, 0));
            until!("range 0 transfers", [zero], zero.exit.is_some());
            assert_eq!(zero.exit, Some(Exit::Stopped));
            again.end();
        });
        zero.end();
        assert_eq!(
            world.tenures(),
            [(c_host(), leading.1 + 1), (own, following + 1)]
        );
    });
}

/// Another cause ends range 1's service while it drains: one that keeps the tenure polling, a later tenure that its view
/// shows, and the loss of its device. Its cut is not certified, so its word is that the drain failed, and range 0
/// resumes at once.
#[test]
fn a_range_that_another_cause_withdraws_in_its_drain_says_that_the_drain_failed() {
    type Break = fn(&World, &mut Range<'_, '_>);
    let unheld: Break = |_, one| {
        let now = one.now;
        let owner = one.owner.as_mut().unwrap();
        owner.authority_event(Event::Withdraw(Cause::Unheld), now);
    };
    let deposed: Break = |world, _| {
        rewrite(
            &world.store,
            Key::Shard(shards()[1]),
            |record: ShardRecord| ShardRecord {
                attempts: record.attempts + 1,
                ..record
            },
        );
    };
    let lost: Break = |_, one| one.rounds.control.set_gone();
    for (breaks, exit) in [
        (unheld, None),
        (deposed, Some(Exit::Deposed)),
        (lost, Some(Exit::Rerun(Rerun::ControllerEvent))),
    ] {
        let world = World::filled();
        both(&world, LONG, |_, words, zero, one| {
            let before = world.tenures()[0];
            one.hold_a_write();
            zero.deliver(&world.record(0).unwrap(), transfer(), 1);
            until!(
                "range 1 seals",
                [zero, one],
                one.drain().0 == Some(Drain::Sealed)
            );
            breaks(&world, one);
            until!(
                "range 1 withdraws",
                [zero, one],
                one.exit.is_some() || one.owner().authority_state() != State::Serving
            );
            let turns = zero.turns;
            until!("range 0 resumes", [one, zero], zero.drain() == (None, None));
            assert!(zero.turns - turns <= 2, "{} turns", zero.turns - turns);
            assert_eq!(
                crate::host::duties::roll_tests::resumed_reason(),
                Some(Resume::Cut)
            );
            assert_eq!(one.exit, exit);
            assert!(!words.siblings.holds(1));
            assert_eq!(world.tenures()[0], before);
            one.release(None);
        });
    }
}

/// A composition whose configuration file the next start refuses.
struct Unfit;

impl crate::host::duties::Composes for Unfit {
    fn next_start(&mut self) -> crate::storage::NextStart<'_> {
        unreachable!("the file is judged ahead of the composition")
    }

    fn filed(&mut self, _again: bool) -> crate::host::duties::Filed {
        crate::host::duties::Filed::Refused("the file is refused".to_owned())
    }
}

/// Range 1 could not start again on this host. A restart of the volume needs that start and resumes; a transfer takes
/// the volume to a host of its own.
#[test]
fn a_range_with_no_next_start_here_stands_down_for_a_move_alone() {
    let world = World::filled();
    both(&world, LONG, |_, _, zero, one| {
        one.duties.set_composing(Box::new(Unfit));
        zero.deliver(&world.record(0).unwrap(), Kind::Restart, 1);
        until!("range 0 drains", [zero, one], zero.drain().0.is_some());
        until!("range 0 resumes", [one, zero], zero.drain() == (None, None));
        assert_eq!(
            crate::host::duties::roll_tests::resumed_reason(),
            Some(Resume::Cut)
        );
        until!("both settle", [zero, one], zero.settled() && one.settled());
        zero.deliver(&world.record(0).unwrap(), transfer(), 2);
        until!("range 0 transfers", [zero, one], zero.exit.is_some());
        let planned = Some(Exit::Rerun(Rerun::Planned));
        assert_eq!((&zero.exit, &one.exit), (&Some(Exit::Stopped), &planned));
        zero.end();
        one.end();
    });
}

/// A restart of range 1 for a reason of its own asks nobody: range 0 serves on in its tenure, and nothing holds range 1
/// out behind it.
#[test]
fn a_restart_of_one_range_leaves_the_leading_one_serving() {
    let world = World::filled();
    both(&world, LONG, |lead, words, zero, one| {
        let [leading, (own, following)] = world.tenures();
        one.deliver(&world.record(1).unwrap(), Kind::Restart, 1);
        until!("range 1 restarts", [zero, one], one.exit.is_some());
        assert_eq!(one.exit, Some(Exit::Rerun(Rerun::Planned)));
        assert!(zero.serves() && !words.siblings.holds(1));
        one.end();
        seated((&world, lead), (words, 1, LONG), |again| {
            let hits = zero.hits;
            until!(
                "both serve",
                [zero, again],
                again.hits > 0 && zero.hits > hits
            );
            assert_eq!(world.tenures(), [leading, (own, following + 1)]);
        });
    });
}

/// A transfer of range 1 by itself resumes: its record names no standby, and the volume moves whole.
#[test]
fn a_follower_takes_no_transfer_of_its_own() {
    let world = World::filled();
    both(&world, LONG, |_, _, zero, one| {
        let before = world.tenures();
        one.deliver(&world.record(1).unwrap(), transfer(), 1);
        let turns = one.turns;
        until!("range 1 answers", [zero, one], one.turns > turns + 50);
        assert_eq!(
            crate::host::duties::roll_tests::resumed_reason(),
            Some(Resume::Standby)
        );
        assert!(zero.serves() && one.serves());
        assert_eq!(world.tenures(), before);
    });
}

fn status(words: &Words<'_>, range: usize) -> Option<Status> {
    let status = words.links[range].status.take()?;
    let mut bytes = [0; 4096];
    encode_status(&status, &mut bytes).expect("the status has a form on the link");
    Some(status)
}

/// FLIP-LAST. A foreign attachment withdraws range 0 for good. Its status and its exit give the flip request once
/// range 1 stopped serving, and each status ahead of that says nothing of a flip.
#[test]
fn a_flip_request_of_range_0_leaves_behind_the_withdrawal_of_range_1() {
    let world = World::filled();
    both(&world, LONG, |_, words, zero, one| {
        let target = crate::failover::retire::Target::of(&world.record(0).unwrap());
        let now = zero.now;
        let owner = zero.owner.as_mut().unwrap();
        owner.authority_event(Event::Withdraw(Cause::Attachment), now);
        let _ = status(words, 0);
        for _ in 0..200 {
            zero.turn();
            assert_eq!(zero.exit, None);
            assert_eq!(zero.owner().authority_flip(), None);
            if let Some(Status { entry, phase, .. }) = status(words, 0) {
                let entry = entry.expect("range 0 has viewed its records");
                assert_eq!((entry.flip, entry.withdrawal), (false, None));
                assert_eq!(phase, crate::failover::report::Phase::Withdrawn);
            }
        }
        assert!(one.serves(), "range 1 has taken no turn");
        one.turn();
        assert_eq!(one.exit, Some(Exit::Rerun(Rerun::Planned)));
        let state = one.owner().authority_state();
        assert!(
            matches!(state, State::Withdrawn | State::Closed),
            "{state:?}"
        );
        assert!(one.closed());
        zero.turn();
        assert_eq!(zero.exit, Some(Exit::Retire(target)));
        let ending = zero.duties.ending_status().and_then(|status| status.entry);
        assert_eq!(ending.map(|entry| entry.flip), Some(true));
        zero.end();
        one.end();
    });
}

#[test]
fn a_range_that_never_leaves_ends_range_0_with_its_number_and_no_flip_request() {
    let world = World::filled();
    both(&world, LONG, |_, _, zero, one| {
        let now = zero.now;
        let owner = zero.owner.as_mut().unwrap();
        owner.authority_event(Event::Withdraw(Cause::Attachment), now);
        zero.turn();
        zero.rounds
            .skip
            .set(zero.rounds.skip.get() + LEAVES_US - 2 * ROUND_US);
        zero.turn();
        assert_eq!(zero.exit, None);
        until!("range 0 ends", [zero], zero.exit.is_some());
        let Some(Exit::Fault(words)) = &zero.exit else {
            panic!("{:?}", zero.exit);
        };
        assert!(
            words.contains("range 1 did not stop serving within 10 s"),
            "{words}"
        );
        assert_eq!(zero.owner().authority_flip(), None);
        let ending = zero.duties.ending_status().and_then(|status| status.entry);
        assert_eq!(ending.map(|entry| entry.flip), Some(false));
        assert!(one.serves());
        zero.end();
    });
}

/// The captures of both ranges run side by side: a transfer under a cap of one and a half passes goes out, where one
/// pass behind the other takes two.
#[test]
fn a_transfer_of_two_ranges_takes_one_pass_and_two_certifies() {
    let world = World::filled();
    let slow = Built {
        unit_ns: 20_000_000,
        ..LONG
    };
    let restart = both(&world, slow, |_, _, _, one| {
        let from = one.now;
        one.deliver(&world.record(1).unwrap(), Kind::Restart, 1);
        until!("range 1 alone", [one], one.exit.is_some());
        one.now - from
    });
    assert!(
        restart > slow.unit_ns / 1_000,
        "premise: a pass takes its units' time: {restart}"
    );
    let built = Built {
        deadline_us: restart + restart / 2,
        ..slow
    };
    let world = World::filled();
    both(&world, built, |_, _, zero, one| {
        let from = zero.now;
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!(
            "both leave",
            [zero, one],
            zero.exit.is_some() || zero.drain() == (None, None) && zero.now > from + restart
        );
        assert_eq!(zero.exit, Some(Exit::Stopped));
        let took = zero.now - from;
        assert!(took < built.deadline_us, "{took} us beside {restart} us");
        zero.end();
        one.end();
    });
}

/// A restart of range 0 takes range 1 down first as well. The volume stays on this host, so neither waits for an open
/// write.
#[test]
fn a_restart_of_the_leading_range_withdraws_behind_the_other_and_waits_for_no_open_write() {
    let world = World::filled();
    both(&world, LONG, |_, words, zero, one| {
        let before = world.tenures();
        one.hold_a_write();
        zero.deliver(&world.record(0).unwrap(), Kind::Restart, 1);
        until!("range 1 is out", [zero, one], one.exit.is_some());
        assert!(zero.exit.is_none() && words.siblings.holds(1));
        assert_eq!(one.held.len(), 1, "its write is open");
        until!("range 0 is out", [zero], zero.exit.is_some());
        let planned = Some(Exit::Rerun(Rerun::Planned));
        assert_eq!((&zero.exit, &one.exit), (&planned, &planned));
        assert_eq!(world.tenures(), before);
        one.release(None);
        zero.end();
        one.end();
    });
}

/// Range 0 resumes for a reason of its own while range 1 still drains: range 1 resumes in place, with no attempt used.
#[test]
fn a_range_that_still_drains_resumes_in_place_behind_the_leading_one() {
    let world = World::filled();
    both(&world, LONG, |_, words, zero, one| {
        let before = world.tenures();
        one.hold_a_write();
        words.deaf.set(Some(Key::Shard(shard())));
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!("range 1 drains", [zero, one], one.drain().0.is_some());
        until!("range 0 resumes", [zero, one], zero.drain() == (None, None));
        words.deaf.set(None);
        until!("range 1 resumes", [zero, one], one.drain() == (None, None));
        one.release(None);
        let hits = one.hits;
        until!("range 1 serves on", [zero, one], one.hits > hits + 3);
        assert!(zero.serves() && one.serves());
        assert_eq!(world.tenures(), before);
    });
}

/// The ask meets a restart that range 1 runs for itself. That one exit answers, under the ask's terms: it waits for the
/// open write that a restart alone would leave open.
#[test]
fn an_exit_that_meets_a_restart_of_the_other_range_takes_its_end_for_the_answer() {
    let world = World::filled();
    both(&world, LONG, |_, words, zero, one| {
        one.hold_a_write();
        one.deliver(&world.record(1).unwrap(), Kind::Restart, 1);
        until!("range 1 drains", [zero, one], one.drain().0.is_some());
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!("range 0 drains", [zero], zero.drain().0.is_some());
        for _ in 0..400 {
            zero.turn();
            one.turn();
        }
        assert_eq!((&zero.exit, &one.exit), (&None, &None));
        one.release(None);
        until!("range 1 is out", [zero, one], one.exit.is_some());
        assert!(words.siblings.holds(1) && !moved(&world, 0));
        until!("range 0 transfers", [zero], zero.exit.is_some());
        assert_eq!(zero.exit, Some(Exit::Stopped));
        zero.end();
        one.end();
    });
}

/// A foreign attachment withdraws range 0 while range 1 drains for its transfer. Range 1 leaves at once, open write and
/// all, and the resume of the dead exit gives nobody the volume back.
#[test]
fn a_flip_request_that_meets_a_transfer_makes_the_draining_range_leave_at_once() {
    let world = World::filled();
    both(&world, within(20_000), |_, words, zero, one| {
        let target = crate::failover::retire::Target::of(&world.record(0).unwrap());
        one.hold_a_write();
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!(
            "range 1 seals",
            [zero, one],
            one.drain().0 == Some(Drain::Sealed)
        );
        let now = zero.now;
        let owner = zero.owner.as_mut().unwrap();
        owner.authority_event(Event::Withdraw(Cause::Attachment), now);
        zero.turn();
        assert_eq!(zero.exit, None);
        one.turn();
        assert_eq!(one.exit, Some(Exit::Rerun(Rerun::Planned)));
        zero.turn();
        assert_eq!(zero.exit, Some(Exit::Retire(target)));
        assert!(words.siblings.holds(1), "nothing takes the ask back");
        assert_eq!(world.tenures()[0].1, target.attempts);
        one.release(None);
        zero.end();
        one.end();
    });
}

/// Range 0's duties without the words: its record says that a range follows it, so the exit resumes at its own cut.
#[test]
fn a_leading_tenure_whose_duties_hold_no_words_transfers_nothing() {
    let world = World::filled();
    let built = Built {
        words: false,
        ..LONG
    };
    both(&world, built, |_, _, zero, one| {
        let before = world.tenures();
        zero.deliver(&world.record(0).unwrap(), transfer(), 1);
        until!("range 0 drains", [zero, one], zero.drain().0.is_some());
        until!("range 0 resumes", [zero, one], zero.drain() == (None, None));
        assert_eq!(
            crate::host::duties::roll_tests::resumed_reason(),
            Some(Resume::Cut)
        );
        assert!(zero.serves() && one.serves());
        assert_eq!(world.tenures(), before);
    });
}
