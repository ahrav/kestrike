//! A pass over a standing writes the units whose rows changed, and the slot then loads as the members of its cut.

use super::SideList;
use super::capture::CaptureEntry;
use super::checkpoint::*;
use super::checkpoint_tests::{Fed, SESSION, canonical, checkpoint, damaged, limits, whole};
use super::standing::Standing;
use crate::storage::EngineBudget;
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

/// The pool slots of a case, and the units of a checkpoint slot that holds one member for each.
const POOL: usize = 1_000;
const SLOT_UNITS: u32 = 27;

/// The members of a pool, the medium of its checkpoint slots and the tenure's standing.
struct Rig {
    write: BlockWrite,
    pool: Vec<Option<CaptureEntry>>,
    binds: Vec<u32>,
    medium: Vec<Vec<Box<[u8; UNIT_LEN]>>>,
    standing: Standing,
    capture: u32,
}

/// One pass as its stage gives it: the capture, its cut and which of the slot's units it writes.
struct Staged {
    capture: u32,
    cut: Vec<CaptureEntry>,
    units: Units,
    due: Vec<bool>,
}

impl Rig {
    fn new(write: BlockWrite) -> Self {
        let blank = || vec![Box::new([0; UNIT_LEN]); SLOT_UNITS as usize];
        Self {
            write,
            pool: vec![None; POOL],
            binds: vec![0; POOL],
            medium: (0..3).map(|_| blank()).collect(),
            standing: Standing::default(),
            capture: 0,
        }
    }

    fn bind(&mut self, slot: usize) {
        self.binds[slot] += 1;
        self.pool[slot] = Some(CaptureEntry {
            session: SESSION,
            version: u64::from(self.binds[slot]),
            ..super::capture_tests::entry(slot, self.binds[slot], 8 * slot as u64)
        });
    }

    /// Stages a pass into checkpoint slot `slot`; the walk finds each member but every `aside`th, which the side list
    /// holds.
    fn stage(&mut self, slot: u32, aside: usize) -> Staged {
        self.capture += 1;
        let (mut cut, mut saved) = (Cut::new(), Vec::new());
        let members: Vec<CaptureEntry> = self.pool.iter().flatten().cloned().collect();
        for (at, entry) in members.iter().enumerate() {
            match at % aside == aside - 1 {
                true => saved.push(entry.clone()),
                false => (cut.push_marked(entry, at % 3 == 0, &EngineBudget::unlimited())).unwrap(),
            }
        }
        cut.save(SideList::from(saved));
        cut.state_marks();
        let named = (checkpoint(self.capture), slot);
        let seal = (Crc32c::detect(), self.write);
        let standing = (&cut, &mut self.standing);
        let stood = encode_standing(seal, named, standing, SLOT_UNITS, &mut Vec::new());
        let (units, due) = stood.unwrap().expect("the slot has room for the form");
        Staged {
            capture: self.capture,
            cut: members,
            units,
            due,
        }
    }

    /// Lands the due units of `staged` that `lands` admits on slot `slot`.
    fn land(&mut self, slot: u32, staged: &Staged, lands: impl Fn(usize) -> bool) {
        for (at, unit) in staged.units.iter().enumerate() {
            if staged.due[at] && lands(at) {
                self.medium[slot as usize][at].clone_from(unit);
            }
        }
    }

    /// The load of slot `slot` as `staged` names it, read in windows of `window` units, the first one last where
    /// `late`.
    fn load(&self, slot: u32, staged: &Staged, (window, late): (usize, bool)) -> SlotLoad {
        let units = staged.units.len();
        let named = (SESSION, staged.capture);
        let mut fed = Fed::in_slot_under(self.write, (units, SLOT_UNITS), named, limits());
        let mut firsts: Vec<usize> = (0..units).step_by(window).collect();
        if late {
            firsts.reverse();
        }
        for first in firsts {
            let end = (first + window).min(units);
            fed.land_window(first, &self.medium[slot as usize][first..end]);
        }
        fed.finish()
    }

    /// The members whose rows stand in unit `unit` of slot `slot` on the medium.
    fn rows_of(&self, slot: u32, unit: usize) -> Vec<u64> {
        let bytes = &self.medium[slot as usize][unit][..];
        let held = |entry: &&CaptureEntry| {
            let word = entry.allocation.to_le_bytes();
            let key = &entry.key[..8];
            bytes
                .windows(40)
                .any(|row| row[..8] == *key && row[32..] == word)
        };
        (self.pool.iter().flatten().filter(held))
            .map(|entry| entry.allocation)
            .collect()
    }
}

/// Over 60 passes of a pool whose members come and go, each into the lower of the two slots that the last landed pass
/// left, some of them ended part-way with a drawn half of their units on the medium: each pass that lands loads as
/// the members of its cut and nothing else, with no unit damaged. A standing that counts a slot whole behind a pass
/// that ended part-way, one that leaves a unit out whose member left, one that leaves the side list's members where
/// they stood and a reader that takes a unit of another capture than its age names each fail a pass.
#[test]
fn each_landed_pass_over_a_standing_loads_as_the_members_of_its_cut() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for seed in 0..8 {
            let mut stream = SplitMix64::new(0x51A7 + seed);
            let mut draw = |below: u64| (stream.next_u64() % below) as usize;
            let mut rig = Rig::new(write);
            (0..POOL - 100 * seed as usize).for_each(|slot| rig.bind(slot));
            let (mut named, mut left_out) = (0, 0);
            for pass in 0..60 {
                for _ in 0..draw(40) {
                    rig.pool[draw(POOL as u64)] = None;
                }
                for _ in 0..draw(40) {
                    let slot = draw(950);
                    if rig.pool[slot].is_none() {
                        rig.bind(slot);
                    }
                }
                let slot = u32::from(named == 0);
                let staged = rig.stage(slot, 2 + draw(9));
                left_out += staged.due.iter().filter(|due| !**due).count();
                if draw(4) == 0 {
                    let half: Vec<bool> = staged.due.iter().map(|_| draw(2) == 0).collect();
                    rig.land(slot, &staged, |at| half[at]);
                    continue;
                }
                rig.land(slot, &staged, |_| true);
                rig.standing.landed(slot, staged.capture);
                named = slot;
                let reads = (1 + draw(SLOT_UNITS.into()), draw(2) == 0);
                assert_eq!(
                    whole(rig.load(slot, &staged, reads)),
                    super::GuardedLoad::Warm(canonical(staged.cut)),
                    "{write:?}, seed {seed}, pass {pass}, reads {reads:?}"
                );
            }
            assert!(left_out > 0, "premise: a pass leaves a unit as it stands");
        }
    }
}

/// A pool of 900 members of which 41 are replaced side by side between two passes: from the third pass on, each
/// writes unit 0, the one index unit and the units of the members that changed over the last two passes, where the
/// whole form writes its 23 units. The 41 fill the row that 41 before them left, so they take two units at the most.
#[test]
fn a_pass_behind_41_members_that_changed_side_by_side_writes_six_units_of_24() {
    let mut rig = Rig::new(BlockWrite::Atomic);
    (0..900).for_each(|slot| rig.bind(slot));
    for pass in 0..20_u32 {
        let slot = pass % 2;
        let staged = rig.stage(slot, POOL);
        let due = staged.due.iter().filter(|due| **due).count();
        assert_eq!(staged.units.len(), 1 + 1 + 900_usize.div_ceil(41));
        assert!(staged.due[0] && staged.due[1], "unit 0 and the index unit");
        let most = if pass < 2 { staged.units.len() } else { 6 };
        assert!(
            due <= most && (pass >= 2 || due == most),
            "pass {pass}: {due}"
        );
        rig.land(slot, &staged, |_| true);
        rig.standing.landed(slot, staged.capture);
        let first = 41 * pass as usize;
        for slot in first..first + 41 {
            rig.bind(slot);
        }
    }
}

/// A write that the device lost behind its read-back leaves an earlier capture's unit in its place. The load names
/// that unit damaged and loses the members of its rows alone: it gives none of the members that the older unit holds.
/// A reader that takes a unit for the capture its own header names loads the older unit.
#[test]
fn a_unit_whose_write_was_lost_behind_its_read_back_is_named_and_costs_its_own_rows() {
    let mut rig = Rig::new(BlockWrite::Atomic);
    (0..900).for_each(|slot| rig.bind(slot));
    for slot in [0, 1] {
        let staged = rig.stage(slot, POOL);
        rig.land(slot, &staged, |_| true);
        rig.standing.landed(slot, staged.capture);
        (0..3).for_each(|at| rig.bind(at * 41));
    }
    let staged = rig.stage(0, POOL);
    let lost = 2 + staged.due[2..].iter().position(|due| *due).unwrap();
    let mut whole_slot = Rig::new(BlockWrite::Atomic);
    whole_slot.pool.clone_from(&rig.pool);
    whole_slot.medium.clone_from(&rig.medium);
    whole_slot.land(0, &staged, |_| true);
    let gone = whole_slot.rows_of(0, lost);
    assert_eq!(gone.len(), 41, "premise: the lost unit is full");
    rig.land(0, &staged, |at| at != lost);
    let (damage, load) = damaged(rig.load(0, &staged, (32, false)));
    assert_eq!(
        (damage.failed, damage.unread),
        (vec![lost as u32], vec![]),
        "the older unit is named"
    );
    let mut kept = canonical(staged.cut);
    kept.retain(|entry| !gone.contains(&entry.allocation));
    assert_eq!(load, super::GuardedLoad::Warm(kept));
}

/// A torn unit 0 costs no member, since unit 1 states the index units as well. A torn index unit costs the members of
/// the units that an earlier pass wrote, whose ages it held, and of no other unit.
#[test]
fn a_torn_unit_0_costs_no_member_and_a_torn_index_unit_those_of_the_older_units() {
    let mut rig = Rig::new(BlockWrite::Atomic);
    (0..900).for_each(|slot| rig.bind(slot));
    for pass in 0..3 {
        let staged = rig.stage(pass % 2, POOL);
        rig.land(pass % 2, &staged, |_| true);
        rig.standing.landed(pass % 2, staged.capture);
        (0..3).for_each(|at| rig.bind(at * 41));
    }
    let staged = rig.stage(1, POOL);
    rig.land(1, &staged, |_| true);
    let members = canonical(staged.cut.clone());
    let older: Vec<u64> = (2..staged.units.len())
        .filter(|unit| !staged.due[*unit])
        .flat_map(|unit| rig.rows_of(1, unit))
        .collect();
    assert!(
        (400..900).contains(&older.len()),
        "premise: the pass left units as they stand: {}",
        older.len()
    );
    for (torn, lost) in [(0, Vec::new()), (1, older)] {
        let sound = rig.medium[1][torn].clone();
        rig.medium[1][torn][512..1_024].fill(0xA5);
        let (damage, load) = damaged(rig.load(1, &staged, (32, false)));
        assert!(damage.failed.contains(&(torn as u32)), "{damage:?}");
        let damage = (damage.first, damage.failed.len(), damage.unread.len());
        let mut kept = members.clone();
        kept.retain(|entry| !lost.contains(&entry.allocation));
        let held = super::checkpoint_tests::loaded(load.clone());
        assert_eq!(
            (held.len(), matches!(load, super::GuardedLoad::Warm(_))),
            (kept.len(), true),
            "unit {torn} torn: {damage:?}"
        );
        assert_eq!(load, super::GuardedLoad::Warm(kept), "unit {torn} torn");
        rig.medium[1][torn] = sound;
    }
}

/// A pass asks the device no more commands than a pass that writes each unit. Behind two landed passes, members
/// that change in units five apart are written with the units between them, in one run. Members that change in
/// three units ten apart would take three runs, where the slot's 24 units take one, so the pass writes each unit.
/// A standing that writes the due units alone gives three runs of one unit.
#[test]
fn due_units_five_apart_take_the_units_between_and_three_ten_apart_take_the_slot() {
    for (changed, written) in [(vec![0, 5], 2 + 6), (vec![0, 10, 20], 24)] {
        let mut rig = Rig::new(BlockWrite::Atomic);
        (0..900).for_each(|slot| rig.bind(slot));
        for slot in [0, 1] {
            let staged = rig.stage(slot, POOL);
            rig.land(slot, &staged, |_| true);
            rig.standing.landed(slot, staged.capture);
        }
        // The first pass gave the member of pool slot `n` row `n`, so unit `u` holds pool slot `41 * u`.
        changed.iter().for_each(|unit| rig.bind(41 * unit));
        let staged = rig.stage(0, POOL);
        let due = staged.due.iter().filter(|due| **due).count();
        assert_eq!(due, written, "{changed:?}: {:?}", staged.due);
        rig.land(0, &staged, |_| true);
        assert_eq!(
            whole(rig.load(0, &staged, (32, false))),
            super::GuardedLoad::Warm(canonical(staged.cut)),
            "{changed:?}"
        );
    }
}

/// The count the capture duty plans its next pass for. A pass that wrote each unit gives none, and so does a pass
/// that wrote one data unit of a slot whose 22 make one run, since its due units lay in more than three quarters
/// of the runs they may take. Behind two landed passes, a pass ahead of which nothing changed wrote unit 0 and the index unit,
/// and the standing expects twice those two. A standing that expects what the last pass wrote gives 2 there, and
/// one that gives a count next to the bound of its runs plans a short pass where the next may write each unit.
#[test]
fn a_standing_expects_twice_the_last_pass_and_no_count_near_the_bound_of_its_runs() {
    let mut rig = Rig::new(BlockWrite::Atomic);
    (0..900).for_each(|slot| rig.bind(slot));
    let mut expected = Vec::new();
    for (slot, changes) in [(0, false), (1, false), (0, false), (1, true)] {
        if changes {
            rig.bind(0);
        }
        let staged = rig.stage(slot, POOL);
        rig.land(slot, &staged, |_| true);
        assert!(rig.standing.landed(slot, staged.capture));
        expected.push(rig.standing.expected());
    }
    assert_eq!(expected, [None, None, Some(4), None]);
}
