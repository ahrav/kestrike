//! Readers of a full pool behind warm loads, at the storage's own calls: the load installs the members of one storage
//! into another by the load's own lane, ranks and fold.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use super::allocation::AllocationId;
use super::budget::WorkBudget;
use super::completed::Completed;
use super::evict_tests::generous;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::maintain::MaintainReport;
use super::maintain_tests::{maintain, storage_arena, watermarks};
use super::owner::Storage;
use super::policy::check_domain;
use super::portable::PortableExpiry;
use super::publish::{Pair, publish_restored};
use super::publish_tests::RETRIES;
use super::readiness::Event;
use super::reserve::Restored;
use super::seeded::SplitMix64;
use super::tables::{ByReading, SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::word::{self, VISITED};

/// A round of 19 reads a fill holds 380,000 hits, more than the 262,144 that the horizon needs to follow a list.
const RESIDENTS: u32 = 20_000;
const SLOTS: usize = RESIDENTS as usize + 4;

const LIFETIME_MS: u32 = 3_600_000;

fn named(n: u32) -> [u8; 32] {
    let mut key = [0x6b; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

fn empty() -> Storage<TestPlatform> {
    let storage = storage_arena(2 * SLOTS + 2, Some(watermarks(2, 4)), 200, 1, 0, SLOTS);
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// A storage under fills and reads.
struct Pool {
    storage: Storage<TestPlatform>,
    /// The keys in the order of their publications, a key put back once more, and the place there of each key's last.
    written: Vec<u32>,
    ages: BTreeMap<u32, u64>,
    keys: u32,
    /// Holds the horizon unknown, so the hand alone selects.
    hand_alone: bool,
    rng: SplitMix64,
}

impl Pool {
    fn full(hand_alone: bool) -> Self {
        let mut pool = Self {
            storage: empty(),
            written: Vec::new(),
            ages: BTreeMap::new(),
            keys: 0,
            hand_alone,
            rng: SplitMix64::new(14),
        };
        for _ in 0..RESIDENTS {
            pool.fill();
        }
        pool
    }

    /// Puts a key that stands nowhere.
    fn put(&mut self, n: u32) {
        self.place(n, |completed| {
            completed.publish(RETRIES, &mut generous()).unwrap();
        });
    }

    /// Puts a key again over the one that stands.
    fn refresh(&mut self, n: u32) {
        self.place(n, |completed| {
            let put = completed.replace(RETRIES, &mut generous()).unwrap();
            assert!(put.replaced.is_some(), "premise: key {n} stands");
        });
    }

    fn place(&mut self, n: u32, publish: impl FnOnce(Completed<'_, TestPlatform>)) {
        let claim = self.storage.reserve(Some(4), Some(100), &mut generous());
        let mut claim = claim.expect("premise: a free slot for each fill");
        claim.mark_written();
        let completed = claim.complete(named(n), u64::MAX, &mut generous());
        publish(completed.ok().unwrap());
        self.ages.insert(n, self.written.len() as u64);
        self.written.push(n);
        for call in 0.. {
            if self.hand_alone {
                self.storage.forget_hits();
            }
            let report: MaintainReport = maintain(&self.storage);
            if !report.more_work {
                break;
            }
            assert!(call < 64, "premise: the calls behind a fill come to rest");
        }
    }

    /// Puts a new key.
    fn fill(&mut self) {
        self.keys += 1;
        self.put(self.keys - 1);
    }

    /// Reads a key and puts it back where it is gone, which it returns.
    fn misses(&mut self, n: u32) -> bool {
        let mut reader = self.storage.register().unwrap();
        let found = lookup(&mut reader, &named(n), RETRIES).map(drop);
        drop(reader);
        match found {
            Ok(()) => false,
            Err(LookupError::Missing) => {
                self.put(n);
                true
            }
            Err(error) => panic!("key {n}: {error:?}"),
        }
    }

    /// Reads one of the last `newest` keys written.
    fn misses_of_newest(&mut self, newest: u64) -> bool {
        let back = 1 + self.rng.below(newest) as usize;
        self.misses(self.written[self.written.len() - back])
    }

    /// A warm load of the pool's members.
    fn restart(&mut self) {
        let session = 1 << 32 | 4;
        let into = empty();
        let (mut restored, mut held) = (Vec::new(), Vec::new());
        let mut payload = 0;
        {
            let source = self.storage.live_pool().unwrap();
            let mut access = source.lock().unwrap();
            let mut tables = access.tables();
            for slot in tables.queue().members() {
                let current = source.records()[slot].ident.load(Ordering::Relaxed);
                let key = *tables.key(slot);
                let n = u32::from_le_bytes(key[..4].try_into().unwrap());
                let locator = tables.held_locator(slot);
                let (start, units) = (locator.start_unit(), u64::from(locator.len_units()));
                held.push((start, start + units));
                let len = super::layout::record_len(locator.len_units(), tables.tail(slot));
                payload += source.image.record.payload_of(len).unwrap() as usize;
                restored.push(Restored {
                    id: AllocationId::new(SlotIndex(slot), word::incarnation(current)),
                    session: (1 << 32) | 2,
                    version: 1,
                    key,
                    fingerprint: into.route(&key).unwrap().fingerprint(),
                    expiry: PortableExpiry {
                        deadline_ns: self.ages[&n] + u64::from(LIFETIME_MS) * 1_000_000,
                        lifetime_ms: LIFETIME_MS,
                    },
                    expires_at_s: u32::MAX,
                    locator,
                    tail: tables.tail(slot),
                    visited: current & VISITED != 0,
                });
            }
            access.release();
        }
        held.sort_unstable();
        restored.sort_unstable_by_key(|member| member.id.slot_index());
        let mut ranks = ByReading::none();
        {
            let live = into.live_pool().unwrap();
            let mut access = live.lock().unwrap();
            let mut tables = access.tables();
            let units = held.iter().map(|(start, end)| (end - start) as usize).sum();
            assert!(tables.restore_runs(held.iter().copied(), (units, payload)));
            let readings = restored.iter().map(|member| member.expiry.reading());
            ranks.sample(readings, restored.len(), 0);
            let capture = live.capture_lock().unwrap();
            let reserve = [restored.len() as u64];
            let lane = tables
                .lanes(live, &capture, SLOTS, &reserve, Some(&ranks))
                .next();
            let mut lane = lane.unwrap();
            for member in &restored {
                lane.install(member, session).unwrap();
            }
            let folds = [lane.done()];
            tables.fold_lanes(live, &capture, folds, Some(&mut ranks));
            drop(capture);
            access.release();
            let members = restored.len() as u64;
            into.sweep_behind_load(members, members);
        }
        let pairs: Vec<_> = restored
            .iter()
            .map(|member| Pair {
                fingerprint: member.fingerprint,
                tag: member.id.record_tag(),
            })
            .collect();
        publish_restored(&into, &pairs, &mut WorkBudget::new(1 << 26)).unwrap();
        let replayed = Event::BeginReplay {
            matches: true,
            rows: 0,
        };
        for event in [Event::Attach, Event::LoadComplete, replayed] {
            into.readiness.apply(event).unwrap();
        }
        self.storage = into;
    }

    fn audit(&self) {
        let live = self.storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        let nodes = tables.queue().nodes();
        check_domain(&nodes, tables.domain, |slot| {
            let state = live.gate_state(slot).0;
            matches!(state, SlotState::Resident | SlotState::Retired)
        });
        access.release();
    }
}

/// The horizon begins at the oldest member and rises by one 262,144th of its age a hit, so it passes its margin, a 64th,
/// with 4,096 hits, which are 216 fills. The hand takes the victims of that time, at the most one asked key a put, and a
/// key put back is a put.
#[test]
fn a_reader_of_the_newest_97_in_100_keeps_its_keys_behind_two_restarts() {
    let mut pool = Pool::full(false);
    let mut missed = Vec::new();
    for halves in [2, 1, 4] {
        for _ in 0..halves {
            let mut half = 0;
            for _ in 0..RESIDENTS / 2 {
                pool.fill();
                for _ in 0..19 {
                    half += u32::from(pool.misses_of_newest(19_400));
                }
            }
            missed.push(half);
        }
        pool.restart();
    }
    pool.audit();
    let behind_a_restart = |half: usize| half == 2 || half == 3;
    let most = |half| if behind_a_restart(half) { 2 * 216 } else { 0 };
    assert!(
        missed
            .iter()
            .enumerate()
            .all(|(half, &missed)| missed <= most(half)),
        "restarts stand ahead of the third and the fourth half round, of 190,000 reads each: {missed:?} missed. A load \
         that links its members by slot puts keys of the list at the tail. A rule that is silent for a sixteenth of a \
         round leaves the hand alone for 1,250 fills, and it takes over 700 keys of the list"
    );
}

/// An example of what `docs/sizing.md` says of frequent hits on a much older resident. In both pools the oldest key takes
/// one read in every 256 gets. The first never puts it again, and some reads of the newest keys miss. The second replaces
/// it every 19,000 fills, from the first on, and none of them misses. Another workload need not read the same.
#[test]
fn in_this_pool_one_old_key_read_every_256_gets_costs_newest_hits_and_refreshing_it_from_the_start_avoids_them()
 {
    let missed = [None, Some(19_000)].map(|again| {
        let mut pool = Pool::full(false);
        assert!(!pool.misses(0), "premise: the oldest key stands");
        let (mut missed, mut reads) = (0, 0);
        for fill in 0..2 * RESIDENTS {
            if again.is_some_and(|fills| fill % fills == 0) {
                pool.refresh(0);
            }
            pool.fill();
            for _ in 0..19 {
                reads += 1;
                if reads % 256 == 0 {
                    assert!(
                        !pool.misses(0),
                        "premise: the old key is read for ever and stays"
                    );
                } else {
                    missed += u32::from(pool.misses_of_newest(19_400));
                }
            }
        }
        pool.audit();
        missed
    });
    assert!(
        missed[0] > 0 && missed[1] == 0,
        "of 760,000 reads beside 40,000 fills, missed of the newest 97 in 100: {missed:?}, under a read of the old key \
         every 256 gets without its replacement and with one every 19,000 fills"
    );
}

/// One read a fill is no rate that a horizon can follow. A burst of 2,000 reads of the newest keys ahead of the first
/// fill puts the horizon at their step, and a start that counted them would give up the oldest of a set that is read.
#[test]
fn behind_a_restart_a_set_with_one_read_a_fill_loses_what_the_hand_alone_loses_also_behind_a_burst()
{
    for burst in [0, 2_000] {
        let missed = [false, true].map(|hand_alone| {
            let mut pool = Pool::full(hand_alone);
            for n in 0..17_800 {
                assert!(!pool.misses(n));
            }
            pool.restart();
            for _ in 0..burst {
                assert!(!pool.misses_of_newest(256));
            }
            let mut missed = 0;
            for _ in 0..4_000 {
                pool.fill();
                let n = pool.rng.below(17_800) as u32;
                missed += u32::from(pool.misses(n));
            }
            pool.audit();
            missed
        });
        assert_eq!(
            missed[0], missed[1],
            "reads missed of 4,000 behind a burst of {burst}, by the storage and by the hand alone"
        );
    }
}
