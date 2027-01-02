//! Every crash of a small journal, enumerated: the crash falls at each point of the log's own writer, with the blocks
//! that it has in flight there, the device loses none or one of the blocks whose writes had ended, and two starts read
//! what stands.
//!
//! The case judges each start by a rule of its own, in these words. A start reads the blocks of its range in order.
//! Where a block is missing and a later one stands, the journal is damaged and the start installs nothing. Where none
//! stands behind the first missing block, the start installs the changes of the blocks ahead of it, in order. An
//! earlier tenure's range ends where the start behind that tenure certified it, and a block missing below that end is
//! damage. An entry that a whole block of the range removes is out of every start that reads the block.

use std::collections::HashMap;

use super::super::certified;
use super::*;
use crate::storage::device::BlockWrite;
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::delta::{UNIT_LEN, identity_of};
use crate::storage::recovery::delta_replay::{Fate, PLANT, Plant, patch};
use crate::storage::recovery::delta_replay_tests::limits;
use crate::storage::recovery::delta_tests::{remove, wide};
use crate::storage::recovery::suffix::SENDS_AHEAD;
use crate::storage::recovery::suffix_tests::take;

/// The blocks of the lost tenure's suffix, and of the suffix of the start behind it, a change each.
const FIRST: usize = 4;
const SECOND: usize = 2;
const KINDS: usize = 4;
/// The checkpoint's entries: one for each change, so a removal always finds an entry.
const BASE: usize = FIRST + SECOND;
/// The blocks each suffix reserves. The ones past its last change are never written.
const RESERVED: u64 = 6;

type Unit = Box<[u8; UNIT_LEN]>;

/// A change of one block, by the entries' places in [`World::entries`]: an upload adds one, an INVALIDATE or an
/// eviction takes one out, and a replacement does both in one record.
#[derive(Debug, Clone, Copy)]
struct Change {
    cause: Cause,
    out: Option<usize>,
    into: Option<usize>,
}

struct World {
    entries: Vec<CaptureEntry>,
    layout: Layout,
}

/// A suffix of the record, its changes and the blocks its writer sent for them.
struct Written {
    suffix: Suffix,
    changes: Vec<Change>,
    units: Vec<Unit>,
    /// The counts of blocks that the writer had in flight at once, in the order of the sends.
    flights: Vec<usize>,
}

/// What a start's load gave.
struct Load {
    /// The entries it installs, `None` where it installs nothing.
    installed: Option<Vec<usize>>,
    /// The checkpoint's entries that it takes out.
    out: Vec<usize>,
    /// The sessions of the suffixes that it certifies, each with the end.
    ends: Vec<(u64, u64)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    first: u64,
    second: u64,
    /// The crashes with no lost block that leave a whole block behind a missing one.
    torn_over: u64,
    /// The starts that keep an entry which a whole block of their range removes.
    brought_back: u64,
    /// The starts that end otherwise than the rule has it.
    apart: u64,
}

impl World {
    fn new() -> Self {
        let entries = (0..BASE).map(|slot| wide(slot, 8 * slot as u64, 1));
        Self {
            entries: entries.collect(),
            layout: Layout {
                units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 10),
                slots: 0,
                slot_units: 0,
                entries: 0,
            },
        }
    }

    /// The changes that `kinds` names over `live`, digit by digit in base [`KINDS`]: an upload, an INVALIDATE of the
    /// oldest entry, an eviction of it, a replacement of it.
    fn changes(
        &mut self,
        session: u64,
        (kinds, count): (usize, usize),
        live: &[usize],
    ) -> Vec<Change> {
        let (mut live, mut left) = (live.to_vec(), kinds);
        let mut changes = Vec::new();
        for _ in 0..count {
            let kind = left % KINDS;
            left /= KINDS;
            let out = (kind > 0).then(|| live.remove(0));
            let into = (kind == 0 || kind == 3).then(|| {
                let at = self.entries.len();
                let mut entry = wide(at, 8 * at as u64, 1);
                entry.session = session;
                if let Some(old) = out {
                    entry.key = self.entries[old].key;
                    entry.version = self.entries[old].version + 1;
                }
                self.entries.push(entry);
                live.push(at);
                at
            });
            let cause = if kind == 1 {
                Cause::Invalidate
            } else {
                Cause::Evict
            };
            changes.push(Change { cause, out, into });
        }
        changes
    }

    fn write(&self, suffix: Suffix, changes: Vec<Change>) -> Written {
        let limits = SuffixLimits {
            queue_blocks: FIRST + 1,
            ..SUFFIX_LIMITS
        };
        let mut log = SuffixLog::default();
        let identity = (Crc32c::detect(), shard());
        assert!(log.open(identity, (limits, &self.layout), suffix, suffix.start));
        for change in &changes {
            let record = match (change.out, change.into) {
                (Some(old), None) => remove(&self.entries[old], change.cause),
                (None, Some(new)) => Record::Insert(self.entries[new].clone()),
                (Some(old), Some(new)) => Record::Replace {
                    old: identity_of(&self.entries[old]),
                    cause: change.cause,
                    new: self.entries[new].clone(),
                },
                (None, None) => unreachable!("a change adds or takes out"),
            };
            log.append(1, &record).expect("premise: the log has room");
            log.seal();
        }
        let (mut units, mut flights) = (Vec::new(), Vec::new());
        loop {
            let (ahead, mut out) = (units.len(), Vec::new());
            while let Some((lsn, unit)) = take(&mut log) {
                assert_eq!(lsn, suffix.start + units.len() as u64, "premise: in order");
                units.push(unit);
                out.push(lsn);
            }
            if out.is_empty() {
                break;
            }
            flights.push(units.len() - ahead);
            out.into_iter().for_each(|lsn| log.written(lsn));
        }
        assert_eq!(units.len(), changes.len(), "premise: a block a change");
        Written {
            suffix,
            changes,
            units,
            flights,
        }
    }

    /// The load of a start over `suffixes`, each with what the record states of it and whether each block stands whole.
    fn start(&self, suffixes: &[(&Written, Suffix, &[bool])]) -> Load {
        let ancestry: Vec<Suffix> = suffixes.iter().map(|(_, recorded, _)| *recorded).collect();
        let reader = ancestry.last().expect("a suffix").session + 2;
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = [0; UNIT_LEN];
            for (written, recorded, whole) in suffixes {
                let at = lsn.checked_sub(recorded.start).map(|at| at as usize);
                if let Some(at) = at.filter(|&at| whole.get(at) == Some(&true)) {
                    *unit = *written.units[at];
                }
            }
            true
        };
        let (live, report, patch, _) = patch(
            BlockWrite::Atomic,
            (Crc32c::detect(), shard(), reader),
            (&self.layout, &limits(), None),
            0,
            &ancestry,
            read,
        )
        .expect("premise: the limits hold the suffixes");
        let places: HashMap<u64, usize> = (self.entries.iter().enumerate())
            .map(|(at, entry)| (entry.allocation, at))
            .collect();
        let fates: Vec<Fate> = (self.entries[..BASE].iter())
            .map(|entry| patch.fate_of(entry))
            .collect();
        let fates = &fates;
        let of = |wanted: Fate| (0..BASE).filter(move |&at| fates[at] == wanted);
        let out: Vec<usize> = of(Fate::Excluded).collect();
        let mut installed: Vec<usize> = of(Fate::Kept).collect();
        installed.extend(live.iter().map(|entry| places[&entry.allocation]));
        installed.sort_unstable();
        let chain = Ancestry::new(&ancestry).expect("a chain of two");
        Load {
            installed: report.installable().then_some(installed),
            out,
            ends: certified(&chain, 0, &self.layout, &report),
        }
    }
}

/// One state that a crash leaves of a suffix, and the blocks whose writes had ended ahead of it.
struct Crash {
    /// Whether each block stands whole.
    whole: Vec<bool>,
    /// The block that the device lost behind its write's end.
    lost: Option<usize>,
    ended: usize,
}

/// Each state a crash leaves of `flights`. The writes ahead of one flight have ended; of that one any set of the blocks
/// landed; and of the ended blocks the device lost none or one.
fn crashes(flights: &[usize]) -> Vec<Crash> {
    let blocks: usize = flights.iter().sum();
    let (mut states, mut ended) = (Vec::new(), 0);
    for at in 0..=flights.len() {
        let out = flights.get(at).copied().unwrap_or(0);
        for landed in 0..1_u32 << out {
            for lost in [None].into_iter().chain((0..ended).map(Some)) {
                let whole = (0..blocks).map(|block| match block.checked_sub(ended) {
                    None => lost != Some(block),
                    Some(at) => at < out && landed >> at & 1 == 1,
                });
                states.push(Crash {
                    whole: whole.collect(),
                    lost,
                    ended,
                });
            }
        }
        ended += out;
    }
    states
}

/// The rule's words for one suffix: the count of blocks ahead of the first missing one, or `None` for damage.
fn prefix(whole: &[bool]) -> Option<usize> {
    let first = whole.iter().take_while(|whole| **whole).count();
    (!whole[first..].contains(&true)).then_some(first)
}

fn applied(live: &[usize], changes: &[Change]) -> Vec<usize> {
    let mut live = live.to_vec();
    for change in changes {
        live.retain(|at| Some(*at) != change.out);
        live.extend(change.into);
    }
    live
}

fn sorted(mut live: Vec<usize>) -> Vec<usize> {
    live.sort_unstable();
    live
}

/// The checkpoint's entries that a block of `changes` removes where it stands whole.
fn removed(changes: &[Change], whole: &[bool]) -> Vec<usize> {
    let whole = changes.iter().zip(whole).filter(|(_, whole)| **whole);
    whole
        .filter_map(|(change, _)| change.out.filter(|at| *at < BASE))
        .collect()
}

impl Tally {
    fn judge(&mut self, ruled: Option<Vec<usize>>, gone: &[usize], load: &Load) {
        self.brought_back += u64::from(!gone.iter().all(|at| load.out.contains(at)));
        self.apart += u64::from(ruled.map(sorted) != load.installed);
    }

    fn enumerated() -> Self {
        let mut tally = Self::default();
        let session = predecessor_session().get();
        let base: Vec<usize> = (0..BASE).collect();
        for kinds in 0..KINDS.pow(FIRST as u32) {
            let mut world = World::new();
            let changes = world.changes(session, (kinds, FIRST), &base);
            let own = Suffix {
                session,
                start: 0,
                certified: 0,
                end: RESERVED,
            };
            let first = world.write(own, changes);
            let mut read = [false; FIRST + 1];
            for crash in crashes(&first.flights) {
                for certified in 0..=crash.ended {
                    let live = tally.first_start(&world, (&first, certified), (&base, &crash));
                    // No block stands behind the ones that an opened start read, so one medium of each length is all.
                    if let Some((live, ahead)) = live.zip(prefix(&crash.whole))
                        && !std::mem::replace(&mut read[ahead], true)
                    {
                        tally.second_starts(&mut world, (&first, &crash.whole), &live);
                    }
                }
            }
        }
        tally
    }

    /// Judges the start behind `crash` of `first`, of which the store certified `certified` blocks, and returns the
    /// entries the rule has it install.
    fn first_start(
        &mut self,
        world: &World,
        (first, certified): (&Written, usize),
        (base, crash): (&[usize], &Crash),
    ) -> Option<Vec<usize>> {
        let recorded = Suffix {
            certified: certified as u64,
            ..first.suffix
        };
        let whole = &crash.whole;
        let ahead = prefix(whole).filter(|ahead| *ahead >= certified);
        let ruled = ahead.map(|ahead| applied(base, &first.changes[..ahead]));
        let load = world.start(&[(first, recorded, whole)]);
        self.first += 1;
        self.torn_over += u64::from(crash.lost.is_none() && ahead.is_none());
        let gone = removed(&first.changes, whole);
        self.judge(ruled.clone(), &gone, &load);
        if let Some(ahead) = ahead {
            let raised = (ahead > certified).then_some((recorded.session, ahead as u64));
            assert_eq!(
                load.ends,
                Vec::from_iter(raised),
                "the end of the blocks read"
            );
        }
        ruled
    }

    /// Judges every start behind a tenure that loaded `live` from `first`, recorded the end of what it read and wrote
    /// its own suffix. Beside each crash with nothing lost, each block below that end is lost in turn.
    fn second_starts(
        &mut self,
        world: &mut World,
        (first, whole): (&Written, &[bool]),
        live: &[usize],
    ) {
        let ahead = prefix(whole).expect("the first start opened");
        let recorded = Suffix {
            certified: ahead as u64,
            ..first.suffix
        };
        let next = Suffix {
            session: recorded.session + 2,
            start: RESERVED,
            certified: RESERVED,
            end: 2 * RESERVED,
        };
        let named = world.entries.len();
        for kinds in 0..KINDS.pow(SECOND as u32) {
            let changes = world.changes(next.session, (kinds, SECOND), live);
            let second = world.write(next, changes);
            for crash in crashes(&second.flights) {
                let read = prefix(&crash.whole);
                self.torn_over += u64::from(crash.lost.is_none() && read.is_none());
                let earlier = (0..ahead).map(Some).filter(|_| crash.lost.is_none());
                for lost_below in [None].into_iter().chain(earlier) {
                    let mut below = whole.to_vec();
                    if let Some(at) = lost_below {
                        below[at] = false;
                    }
                    let ruled = (read.filter(|_| lost_below.is_none()))
                        .map(|read| applied(live, &second.changes[..read]));
                    let mut gone = removed(&first.changes[..ahead], &below);
                    gone.extend(removed(&second.changes, &crash.whole));
                    let suffixes = [(first, recorded, &below[..]), (&second, next, &crash.whole)];
                    let load = world.start(&suffixes);
                    self.second += 1;
                    self.judge(ruled, &gone, &load);
                }
            }
            world.entries.truncate(named);
        }
    }
}

/// Every history of four changes of four kinds, and behind each start that opens every history of two more, a block
/// each. A writer that sends the four blocks in one command leaves whole blocks behind a missing one at ordinary
/// crashes, and a start that reads them as an ordinary tear keeps entries whose whole removals stand.
///
/// The counts, by hand. Behind `n` ended writes the next one landed or did not, where there is one; none or one of
/// the `n` is lost; and the store certified 0 to `n` of them. That is `2 + 8 + 18 + 32 + 25 = 85` first starts for each
/// of the 256 histories. A start that opened read 0 to 4 blocks. Two more commands leave 9 states, `2 + 4 + 3`, 5 of them
/// with nothing lost, and beside each of those 5 each block read before is lost in turn: `5 * 9 + 5 * 10 = 95` second
/// starts for each of the 16 histories of two changes.
#[test]
fn each_crash_of_a_journal_of_four_blocks_and_of_two_behind_its_start_ends_as_the_rule_has_it() {
    let counted = Tally {
        first: 256 * 85,
        second: 256 * 16 * 95,
        ..Tally::default()
    };
    assert_eq!(Tally::enumerated(), counted);
}

/// A writer that takes a block for ended while its write is out has the four blocks in flight at once, and the two of
/// the second suffix. By hand: the crash leaves each of the 16 sets of four, of which 11 hold a whole block behind a
/// missing one, and behind the four writes' ends none or one is lost under 0 to 4 certified, `16 + 5 * 5 = 41` first starts a
/// history. Two in flight leave 4 sets, one of them with such a block, and then none or one lost, 7 states with 5 that
/// lost nothing, so the 5 first starts that open have `5 * 7 + 10 * 5 = 85` seconds. Each such crash is an ordinary one,
/// and the start behind it holds.
#[test]
fn control_a_writer_that_sends_the_next_block_ahead_of_the_durable_end_holds_starts_behind_ordinary_crashes()
 {
    SENDS_AHEAD.set(true);
    let tally = Tally::enumerated();
    SENDS_AHEAD.set(false);
    let counted = Tally {
        first: 256 * 41,
        second: 256 * 16 * 85,
        torn_over: 256 * (11 + 16 * 5),
        ..Tally::default()
    };
    assert_eq!(
        tally, counted,
        "a writer that takes a block for ended while its write is out leaves whole blocks behind a missing one at ordinary crashes"
    );
}

/// A replay that takes a hole for the tail although a checked block stands behind it installs where the rule says damage,
/// and keeps entries that whole blocks behind the hole remove. By hand, for a loss at block `k` of `n` ended writes with a
/// whole block behind it, it installs under each of the `k + 1` certified ends up to the hole: 20 first starts a history.
/// Each of the 5 second suffixes has 2 such losses, of its block 0 under a whole block 1.
#[test]
fn control_a_replay_that_takes_a_hole_under_a_checked_block_for_the_tail_brings_removed_entries_back()
 {
    PLANT.set(Some(Plant::TailUnderChecked));
    let tally = Tally::enumerated();
    PLANT.set(None);
    assert_eq!(
        (tally.first, tally.second, tally.torn_over),
        (256 * 85, 256 * 16 * 95, 0)
    );
    assert_eq!(
        tally.apart,
        256 * (20 + 16 * 5 * 2),
        "a replay that takes a hole for the tail although a checked block stands behind it installs where the rule says damage"
    );
    assert!(tally.brought_back > 0, "{tally:?}");
}
