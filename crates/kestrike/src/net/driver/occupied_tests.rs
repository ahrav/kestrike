//! The set of occupied entries by itself: its members, the order a walk reads them in, a clear under the walk, and the bytes it allocates.

use std::collections::BTreeSet;

use super::occupied::{Occupied, Walk};
use crate::storage::seeded::SplitMix64;

/// The members a new walk reads, in the order it reads them.
fn walked(set: &Occupied) -> Vec<u32> {
    let mut walk = Walk::default();
    std::iter::from_fn(|| set.next(&mut walk)).collect()
}

/// The empty set over `entries` entries, whose words the allocator gives.
fn empty(entries: u32) -> Occupied {
    Occupied::new(Occupied::room(entries).expect("the allocator gives the set its words"))
}

/// LOW TO HIGH, BY RUNS, at the edges of a word and of the set. Over 4,096 entries the members 4,095, 64, 0, 129 and 63, set in that order, are read 0, 63, 64, 129, 4,095: the lowest and the highest entry, and two neighbours on either side of a word's edge. A word whose 64 entries are all members is read whole and in order between them. A cleared member is read no more, a clear of an entry that is no member changes nothing, and a member set again is read again.
#[test]
fn a_walk_reads_the_members_from_the_lowest_entry_up() {
    let mut set = empty(4_096);
    assert_eq!(walked(&set), [0u32; 0]);
    for entry in [4_095, 64, 0, 129, 63] {
        set.set(entry);
    }
    assert_eq!(walked(&set), [0, 63, 64, 129, 4_095]);
    (192..256).for_each(|entry| set.set(entry));
    let whole: Vec<u32> = [0, 63, 64, 129]
        .into_iter()
        .chain(192..256)
        .chain([4_095])
        .collect();
    assert_eq!(walked(&set), whole);
    (192..256).for_each(|entry| set.clear(entry));
    set.clear(64);
    set.clear(65);
    assert_eq!(walked(&set), [0, 63, 129, 4_095]);
    set.set(64);
    assert_eq!(walked(&set), [0, 63, 64, 129, 4_095]);
}

/// A clear under the walk, as a turn's step makes one where it releases the operation it stands on. A walk that clears each member as it reads it still reads every member once, in entry order, and leaves the set empty. A walk that stands on entry 3 of the run 3, 4, 5 and clears entry 4, inside that run, and entries 62, 64 and 200, ahead of it, still reads 4 and reads none of the other three: a run is read as it stood when the walk reached it. Entry 62 stands in the walk's own word and in a later run, so a walk that took a whole word at a time would still read it, and entry 64 stands in the next word, so in a run of its own behind entry 63.
#[test]
fn a_walk_reads_each_member_it_clears_once_and_none_cleared_ahead_of_its_run() {
    let members = [3, 4, 5, 62, 63, 64, 200, 201, 1_000];
    let filled = || {
        let mut set = empty(1_024);
        members.into_iter().for_each(|entry| set.set(entry));
        set
    };
    let mut set = filled();
    let (mut read, mut walk) = (Vec::new(), Walk::default());
    while let Some(at) = set.next(&mut walk) {
        set.clear(at);
        read.push(at);
    }
    assert_eq!(read, members);
    assert_eq!(walked(&set), [0u32; 0]);
    let mut set = filled();
    let (mut read, mut walk) = (Vec::new(), Walk::default());
    while let Some(at) = set.next(&mut walk) {
        if at == 3 {
            set.clear(4);
            set.clear(62);
            set.clear(64);
            set.clear(200);
        }
        read.push(at);
    }
    assert_eq!(read, [3, 4, 5, 63, 201, 1_000]);
}

/// ONE BIT AN ENTRY and LOW TO HIGH against an ordered set of the standard library, over 20,000 seeded sets and clears of 200 entries, a count that fills three words and part of a fourth: behind each call a new walk reads the model's members in the model's order. Half of the draws fall in 16 neighbouring entries, so runs of several members and whole runs cleared stand among them.
#[test]
fn a_seeded_run_of_sets_and_clears_reads_as_an_ordered_set_does() {
    const ENTRIES: u64 = 200;
    let mut draws = SplitMix64::new(0x5EED_4337);
    let (mut set, mut model) = (empty(ENTRIES as u32), BTreeSet::new());
    for _ in 0..20_000 {
        let entry = if draws.below(2) == 0 {
            56 + draws.below(16)
        } else {
            draws.below(ENTRIES)
        } as u32;
        if draws.below(2) == 0 {
            set.set(entry);
            model.insert(entry);
        } else {
            set.clear(entry);
            model.remove(&entry);
        }
        assert!(walked(&set).into_iter().eq(model.iter().copied()));
    }
}

/// The set allocates one word for each 64 entries or part of them, once, at its construction: the bytes it names are the bytes the allocator is asked for, and a set, a clear and a walk allocate nothing.
#[test]
fn a_set_allocates_the_bytes_it_names_once() {
    for (entries, bytes) in [(0, 0), (1, 8), (64, 8), (65, 16), (4_096, 512)] {
        assert_eq!(Occupied::bytes(entries), bytes, "{entries} entries");
        let before = crate::instrument::allocated_bytes();
        let mut set = empty(entries);
        assert_eq!(crate::instrument::allocated_bytes() - before, bytes);
        let calls = crate::instrument::allocations();
        let mut walk = Walk::default();
        if entries > 0 {
            set.set(entries - 1);
            assert_eq!(set.next(&mut walk), Some(entries - 1));
            set.clear(entries - 1);
        }
        assert_eq!(set.next(&mut walk), None);
        assert_eq!(crate::instrument::allocations(), calls);
    }
}
