use super::checkpoint::*;
use super::checkpoint_tests::{SESSION, canonical, checkpoint, entries, settle};
use super::confirm_read_tests::{
    Unit, chunk_torn, fallback, issued, issued_by_read, suffix_decode, torn_at,
};
use super::delta::{BlockHole, Cause, Record, identity_of};
use super::delta_replay::Hole;
use super::delta_tests::{block, packed_at, wide};
use super::{CaptureEntry, LoadCause};
use crate::host::fallback::{Held, Verdict};
use crate::storage::record::Crc32c;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Right,
    Torn,
    TornElsewhere,
    Another,
    Malformed,
}

impl Image {
    fn opens(self) -> bool {
        matches!(self, Self::Right | Self::Another)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ruled {
    Loads(Image),
    Classed,
    Unread,
    Third,
}

fn ruled(images: &[Image]) -> Ruled {
    let latest = images[images.len() - 1];
    let sealed = |image: &Image| image.opens() || *image == Image::Malformed;
    let pairs = || (0..images.len()).flat_map(|a| (a + 1..images.len()).map(move |b| (a, b)));
    let differ =
        |(a, b): (usize, usize)| sealed(&images[a]) && sealed(&images[b]) && images[a] != images[b];
    let earlier = &images[..images.len() - 1];
    let alike = pairs().any(|(a, b)| images[a] == images[b]);
    if pairs().any(differ) {
        Ruled::Unread
    } else if latest.opens() {
        Ruled::Loads(latest)
    } else if (sealed(&latest) && earlier.contains(&latest))
        || (!images.iter().any(sealed) && alike)
    {
        Ruled::Classed
    } else {
        Ruled::Third
    }
}

struct Expected {
    issues: usize,
    unread: Vec<u64>,
    damage: Vec<Hole>,
    tails: Vec<Hole>,
    loaded: Vec<Option<Image>>,
}

fn expected(order: &[Vec<Image>], certified: u64) -> Expected {
    let blocks = order[0].len();
    let seen = |issues: usize, at: usize| -> Vec<Image> {
        order[..issues].iter().map(|issue| issue[at]).collect()
    };
    let holed = order[0].iter().any(|image| !image.opens());
    let third = (0..blocks).any(|at| ruled(&seen(2, at)) == Ruled::Third);
    let issues = match (holed, third) {
        (false, _) => 1,
        (true, false) => 2,
        (true, true) => 3,
    };
    let settled: Vec<Ruled> = (0..blocks)
        .map(|at| match ruled(&seen(issues, at)) {
            Ruled::Third => Ruled::Unread,
            settled => settled,
        })
        .collect();
    let loads = |ruled: &Ruled| matches!(ruled, Ruled::Loads(_));
    let malformed = |at: usize| order[issues - 1][at] == Image::Malformed;
    let passes =
        |at: usize| loads(&settled[at]) || (settled[at] == Ruled::Classed && malformed(at));
    let first = settled.iter().position(|ruled| !loads(ruled));
    let hole = first.map(|at| {
        let cause = match settled[at] {
            Ruled::Unread => BlockHole::Unread,
            _ if malformed(at) => BlockHole::Content,
            _ => BlockHole::Chunk,
        };
        let damaged = (at as u64) < certified || (at..blocks).any(passes);
        (
            Hole {
                lsn: at as u64,
                cause,
            },
            damaged,
        )
    });
    let unread = (0..blocks).filter(|&at| settled[at] == Ruled::Unread);
    Expected {
        issues,
        unread: unread.map(|at| at as u64).collect(),
        damage: hole
            .filter(|hole| hole.1)
            .map(|hole| hole.0)
            .into_iter()
            .collect(),
        tails: hole
            .filter(|hole| !hole.1)
            .map(|hole| hole.0)
            .into_iter()
            .collect(),
        loaded: (settled.iter())
            .map(|ruled| match ruled {
                Ruled::Loads(image) => Some(*image),
                _ => None,
            })
            .collect(),
    }
}

const ANOTHER: usize = 6;

fn small() -> (Vec<CaptureEntry>, Vec<Unit>) {
    let entries = entries(12);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    (entries, units)
}

fn removal(entries: &[CaptureEntry], lsn: u64, seq: u64, entry: usize) -> Unit {
    let record = Record::Remove {
        identity: identity_of(&entries[entry]),
        cause: Cause::Evict,
    };
    let packed = packed_at(block(lsn), [(seq, &record)]);
    assert_eq!(packed.len(), 1, "one block a record");
    packed[0].clone()
}

fn bank(entries: &[CaptureEntry], blocks: u64) -> Vec<[Unit; 5]> {
    let images = |lsn: u64| {
        let right = removal(entries, lsn, lsn, lsn as usize);
        let another = removal(entries, lsn, lsn, ANOTHER + lsn as usize);
        let torn = [chunk_torn(&right), torn_at(&right, UNIT_LEN - 2)];
        let [torn, elsewhere] = torn;
        [right, torn, elsewhere, another, malformed(lsn)]
    };
    (0..blocks).map(images).collect()
}

fn issue_of(bank: &[[Unit; 5]], issue: &[Image]) -> Vec<u8> {
    let units = issue
        .iter()
        .zip(bank)
        .map(|(image, bank)| &bank[*image as usize]);
    units.flat_map(|unit| unit.iter().copied()).collect()
}

fn run(
    units: &[Unit],
    bank: &[[Unit; 5]],
    order: &[Vec<Image>],
    certified: u64,
) -> (SlotLoad, usize) {
    let blocks = bank.len() as u64;
    let mut decode = suffix_decode(units, (certified, blocks));
    decode.blocks(0, blocks, issue_of(bank, &order[0]));
    settle(&mut decode, None);
    let mut issues = 1;
    while let Some(again) = decode.take_reread(|_, _| true) {
        let whole = Reread::Blocks {
            lsn: 0,
            count: blocks,
        };
        assert_eq!(again, whole, "{order:?}");
        assert!(issues < order.len(), "{order:?}: a read has three issues");
        decode.blocks(0, blocks, issue_of(bank, &order[issues]));
        settle(&mut decode, None);
        issues += 1;
    }
    assert!(decode.done(), "{order:?}");
    (decode.finish().expect("no helper failed"), issues)
}

fn issues_of(images: &[Image], blocks: usize) -> Vec<Vec<Image>> {
    let mut issues = vec![Vec::new()];
    for _ in 0..blocks {
        let longer = issues.iter().flat_map(|issue| {
            images.iter().map(move |image| {
                let mut issue = issue.clone();
                issue.push(*image);
                issue
            })
        });
        issues = longer.collect();
    }
    issues
}

fn held_to_the_rule(images: &[Image], blocks: usize) -> usize {
    let (entries, units) = small();
    let bank = bank(&entries, blocks as u64);
    let issues = issues_of(images, blocks);
    let mut rows = 0;
    for first in &issues {
        for second in &issues {
            for third in &issues {
                let order = [first.clone(), second.clone(), third.clone()];
                for certified in 0..=blocks as u64 {
                    let row = format!("{order:?}, certified {certified}");
                    let want = expected(&order, certified);
                    let (load, issued) = run(&units, &bank, &order, certified);
                    let report = &load.suffix;
                    assert_eq!(issued, want.issues, "{row}");
                    assert_eq!(
                        (&report.unread, report.missed),
                        (&want.unread, want.unread.len() as u64),
                        "{row}"
                    );
                    assert_eq!(
                        (&report.damage, &report.tails),
                        (&want.damage, &want.tails),
                        "{row}"
                    );
                    let gone: Vec<usize> = (want.loaded.iter().enumerate())
                        .filter_map(|(at, image)| match image {
                            Some(Image::Right) => Some(at),
                            Some(_) => Some(ANOTHER + at),
                            None => None,
                        })
                        .collect();
                    let kept = entries.iter().enumerate();
                    let kept = kept.filter(|(at, _)| !gone.contains(at));
                    let kept: Vec<CaptureEntry> = kept.map(|(_, entry)| entry.clone()).collect();
                    let loaded = super::checkpoint_tests::loaded(load.load());
                    assert_eq!(loaded, canonical(kept), "{row}");
                    for at in 0..blocks {
                        let seen =
                            |image: Image| order[..issued].iter().any(|issue| issue[at] == image);
                        let classed = (report.damage.iter().chain(&report.tails))
                            .any(|hole| hole.lsn == at as u64 && hole.cause != BlockHole::Unread);
                        let opened = seen(Image::Right) || seen(Image::Another);
                        assert!(!(opened && classed), "{row}: block {at} takes a class");
                        let lost = seen(Image::Right) && loaded.contains(&entries[at]);
                        assert!(
                            !lost || !report.unread.is_empty(),
                            "{row}: block {at} loses its removal"
                        );
                    }
                    let dropped = fallback(&load, report.damage_cause()) == Verdict::Drop;
                    assert!(!dropped || report.unread.is_empty(), "{row}");
                    rows += 1;
                }
            }
        }
    }
    rows
}

#[test]
fn every_order_of_three_issues_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give() {
    let images = [
        Image::Right,
        Image::Torn,
        Image::TornElsewhere,
        Image::Another,
        Image::Malformed,
    ];
    assert_eq!(held_to_the_rule(&images, 2), 15_625 * 3);
}

#[test]
fn every_order_of_three_issues_of_a_read_of_three_blocks_ends_as_the_rule_s_words_give() {
    let images = [Image::Right, Image::Torn, Image::Another];
    assert_eq!(held_to_the_rule(&images, 3), 19_683 * 4);
}

fn read_of(blocks: &[&[u8]]) -> Vec<u8> {
    blocks.concat()
}

const UNWRITTEN: [u8; UNIT_LEN] = [0; UNIT_LEN];

fn unread_and_held(load: &SlotLoad, unread: &[u64], what: &str) {
    let report = &load.suffix;
    assert_eq!(
        (&report.unread[..], report.missed),
        (unread, unread.len() as u64),
        "{what}"
    );
    assert!(!load.installable(), "{what}");
    let cause = report.damage_cause();
    let held = matches!(fallback(load, cause), Verdict::Hold(_));
    assert!(held, "{what}: the fallback holds");
    assert_eq!(
        fallback(load, Some(LoadCause::Saved)),
        Verdict::Hold(Held::Unread),
        "{what}: the fallback holds on the unread block"
    );
}

fn no_hole_at(load: &SlotLoad, lsn: u64, what: &str) {
    let report = &load.suffix;
    let holes = report.damage.iter().chain(&report.tails);
    let named = holes.filter(|hole| hole.lsn == lsn && hole.cause != BlockHole::Unread);
    assert_eq!(named.count(), 0, "{what}: block {lsn} takes no class");
}

#[test]
fn a_block_that_its_second_read_alone_opened_is_unread_and_its_removal_is_not_lost() {
    let (entries, units) = small();
    let right = removal(&entries, 0, 0, 0);
    let medium = read_of(&[&right[..], &UNWRITTEN]);
    let misread: Vec<u8> = medium.iter().map(|byte| byte ^ 0x5A).collect();
    for certified in [0, 1] {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 2), &[&misread, &medium, &misread]);
        unread_and_held(&load, &[0], &what);
        no_hole_at(&load, 0, &what);
        let loaded = super::checkpoint_tests::loaded(load.load());
        assert!(
            loaded.contains(&entries[0]),
            "{what}: control, the load that is held still names the removed entry"
        );

        let agreed = issued(&units, (certified, 2), &[&misread, &medium, &medium]);
        assert_eq!(agreed.suffix.unread, Vec::<u64>::new(), "{what}, control");
        let loaded = super::checkpoint_tests::loaded(agreed.load());
        assert!(
            !loaded.contains(&entries[0]),
            "{what}, control: a third read that returns the medium applies the removal"
        );
    }
}

#[test]
fn a_last_block_that_two_reads_open_with_a_whole_record_and_with_an_opening_part_is_unread() {
    let (entries, units) = small();
    let torn = chunk_torn(&removal(&entries, 0, 0, 0));
    let whole = removal(&entries, 1, 1, 1);
    let spanning = Record::Insert(wide(1, 8, 700));
    let opening = packed_at(block(1), [(1, &spanning)]);
    assert_eq!(opening.len(), 2, "the insert spans two blocks");
    let first = read_of(&[&torn[..], &whole[..]]);
    let second = read_of(&[&torn[..], &opening[0][..]]);
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 2), &[&first, &second]);
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);

        let agreed = issued(&units, (certified, 2), &[&first, &first]);
        assert_eq!(agreed.suffix.unread, Vec::<u64>::new(), "{what}, control");
    }
}

#[test]
fn a_block_that_two_reads_open_with_other_sequences_is_unread_when_the_block_ahead_is_restored() {
    let (entries, units) = small();
    let right = removal(&entries, 0, 0, 0);
    let torn = [chunk_torn(&right), torn_at(&right, UNIT_LEN - 2)];
    let (first, later) = (removal(&entries, 1, 1, 1), removal(&entries, 1, 7, 1));
    let sealed = {
        let record = Record::Remove {
            identity: identity_of(&entries[2]),
            cause: Cause::Evict,
        };
        super::delta_tests::packed_sectored_at(block(2), 2, std::slice::from_ref(&record))[0]
            .clone()
    };
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let issues = [
            read_of(&[&torn[0][..], &first[..]]),
            read_of(&[&torn[1][..], &later[..]]),
            read_of(&[&right[..], &later[..]]),
        ];
        let load = issued(
            &units,
            (certified, 2),
            &[&issues[0], &issues[1], &issues[2]],
        );
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);

        let ahead: [&[u8]; 3] = [&torn[0][..], &torn[1][..], &right[..]];
        let behind = [
            read_of(&[&first[..], &sealed[..]]),
            read_of(&[&later[..], &sealed[..]]),
        ];
        let behind: [&[u8]; 2] = [&behind[0], &behind[1]];
        let load = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &behind)]);
        unread_and_held(&load, &[1], &format!("{what}, two reads"));
        no_hole_at(&load, 1, &format!("{what}, two reads"));
    }
}

#[test]
fn a_block_that_two_reads_open_with_other_bytes_is_unread_and_the_block_behind_it_takes_no_class() {
    let (entries, units) = small();
    let spanning = packed_at(block(0), [(0, &Record::Insert(wide(1, 8, 700)))]);
    assert_eq!(spanning.len(), 2, "the insert spans two blocks");
    let whole = removal(&entries, 0, 0, 0);
    let first = read_of(&[&spanning[0][..], &spanning[1][..], &UNWRITTEN]);
    let second = read_of(&[&whole[..], &spanning[1][..], &UNWRITTEN]);
    for certified in 0..=3 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 3), &[&first, &second]);
        unread_and_held(&load, &[0], &what);
        no_hole_at(&load, 1, &what);
        assert_eq!(load.suffix.damage_cause(), None, "{what}");

        let agreed = issued(&units, (certified, 3), &[&first, &first]);
        assert_eq!(agreed.suffix.unread, Vec::<u64>::new(), "{what}, control");
    }
}

#[test]
fn a_record_of_two_blocks_whose_first_part_two_reads_open_with_other_bytes_leaves_that_block_unread()
 {
    let (_, units) = small();
    let fits = packed_at(block(0), [(0, &Record::Insert(wide(1, 8, 700)))]);
    let limit = super::checkpoint_tests::limits().slot_count;
    let past = packed_at(block(0), [(0, &Record::Insert(wide(limit, 8, 700)))]);
    assert_eq!(
        (fits.len(), past.len()),
        (2, 2),
        "each insert spans two blocks"
    );
    assert_eq!(fits[1], past[1], "the inserts share their last part");
    let first = read_of(&[&fits[0][..], &fits[1][..], &UNWRITTEN]);
    let second = read_of(&[&past[0][..], &fits[1][..], &UNWRITTEN]);
    for certified in 0..=3 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 3), &[&first, &second]);
        unread_and_held(&load, &[0], &what);
        no_hole_at(&load, 1, &what);

        let rest = issued(&units, (certified, 3), &[&second, &second]);
        let hole = Hole {
            lsn: 1,
            cause: BlockHole::Content,
        };
        assert_eq!(
            (&rest.suffix.damage[..], &rest.suffix.unread[..]),
            (&[hole][..], &[][..]),
            "{what}, control: two reads that return the same bytes fail the insert's limits"
        );
    }
}

#[test]
fn a_block_behind_an_orphan_part_that_two_reads_open_with_other_bytes_is_unread() {
    let (entries, units) = small();
    let spanning = packed_at(block(0), [(0, &Record::Insert(wide(1, 8, 700)))]);
    assert_eq!(spanning.len(), 2, "the insert spans two blocks");
    let torn = chunk_torn(&spanning[0]);
    let (right, another) = (removal(&entries, 2, 1, 2), removal(&entries, 2, 9, 3));
    let first = read_of(&[&torn[..], &spanning[1][..], &right[..], &UNWRITTEN]);
    let second = read_of(&[&torn[..], &spanning[1][..], &another[..], &UNWRITTEN]);
    for certified in 0..=4 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 4), &[&first, &second]);
        unread_and_held(&load, &[2], &what);
        no_hole_at(&load, 2, &what);
        let chunk = Hole {
            lsn: 0,
            cause: BlockHole::Chunk,
        };
        assert_eq!(
            load.suffix.damage,
            [chunk],
            "{what}: block 1 passes behind the hole"
        );
    }
}

#[test]
fn a_block_that_two_reads_open_with_other_bytes_behind_a_hole_that_stays_is_unread() {
    let (entries, units) = small();
    let torn = chunk_torn(&removal(&entries, 0, 0, 0));
    let right = removal(&entries, 1, 1, 1);
    let limit = super::checkpoint_tests::limits().slot_count;
    let failing = packed_at(block(1), [(1, &Record::Insert(wide(limit, 0, 1)))]);
    assert_eq!(failing.len(), 1, "one block a record");
    let first = read_of(&[&torn[..], &right[..], &UNWRITTEN]);
    let second = read_of(&[&torn[..], &failing[0][..], &UNWRITTEN]);
    let chunk = Hole {
        lsn: 0,
        cause: BlockHole::Chunk,
    };
    for certified in 1..=3 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 3), &[&first, &second]);
        unread_and_held(&load, &[1], &what);
        assert_eq!(
            load.suffix.damage,
            [chunk],
            "{what}: the damage stays at LSN 0"
        );
        no_hole_at(&load, 1, &what);
    }
}

fn installs_with_the_tail_at(load: &SlotLoad, lsn: u64, what: &str) {
    let report = &load.suffix;
    assert_eq!(
        (&report.damage[..], &report.unread[..], report.missed),
        (&[][..], &[][..], 0),
        "{what}"
    );
    assert_eq!(report.tails.len(), 1, "{what}");
    assert_eq!(report.tails[0].lsn, lsn, "{what}");
    assert!(load.installable(), "{what}");
}

#[test]
fn a_record_check_that_fails_over_a_block_read_once_asks_for_that_block_s_read_again() {
    let (_, units) = small();
    let fits = packed_at(block(0), [(0, &Record::Insert(wide(1, 8, 700)))]);
    let limit = super::checkpoint_tests::limits().slot_count;
    let past = packed_at(block(0), [(0, &Record::Insert(wide(limit, 8, 700)))]);
    assert_eq!(fits[1], past[1], "the inserts share their last part");
    let behind = read_of(&[&fits[1][..], &UNWRITTEN]);
    let twice: [&[u8]; 2] = [&behind, &behind];
    let hole = Hole {
        lsn: 1,
        cause: BlockHole::Content,
    };
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let ahead: [&[u8]; 2] = [&past[0][..], &fits[0][..]];
        let load = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        unread_and_held(&load, &[0], &what);
        no_hole_at(&load, 1, &what);

        let ahead: [&[u8]; 1] = [&fits[0][..]];
        let control = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        installs_with_the_tail_at(&control, 2, &format!("{what}, the true first part"));

        let ahead: [&[u8]; 2] = [&past[0][..], &past[0][..]];
        let rest = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        assert_eq!(
            (&rest.suffix.damage[..], &rest.suffix.unread[..]),
            (&[hole][..], &[][..]),
            "{what}: each block of the failed check returned its bytes twice"
        );
        assert_eq!(
            fallback(&rest, rest.suffix.damage_cause()),
            Verdict::Drop,
            "{what}"
        );
    }
}

#[test]
fn a_sequence_that_breaks_behind_a_block_read_once_asks_for_that_block_s_read_again() {
    let (entries, units) = small();
    let (right, another) = (removal(&entries, 0, 0, 0), removal(&entries, 0, 5, 3));
    let next = removal(&entries, 1, 1, 1);
    let behind = read_of(&[&next[..], &UNWRITTEN]);
    let twice: [&[u8]; 2] = [&behind, &behind];
    let hole = Hole {
        lsn: 1,
        cause: BlockHole::Content,
    };
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let ahead: [&[u8]; 2] = [&another[..], &right[..]];
        let load = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        unread_and_held(&load, &[0], &what);
        no_hole_at(&load, 1, &what);

        let ahead: [&[u8]; 1] = [&right[..]];
        let control = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        installs_with_the_tail_at(&control, 2, &format!("{what}, the true block ahead"));

        let ahead: [&[u8]; 2] = [&another[..], &another[..]];
        let rest = issued_by_read(&units, (certified, 3), &[(0, &ahead), (1, &twice)]);
        assert_eq!(
            (&rest.suffix.damage[..], &rest.suffix.unread[..]),
            (&[hole][..], &[][..]),
            "{what}: each block of the failed check returned its bytes twice"
        );
    }
}

#[test]
fn a_block_that_opens_and_fails_its_records_on_its_first_and_third_read_takes_its_class_from_what_the_second_read_returned()
 {
    let (entries, units) = small();
    let limit = super::checkpoint_tests::limits().slot_count;
    let failing = packed_at(block(0), [(0, &Record::Insert(wide(limit, 0, 1)))]);
    assert_eq!(failing.len(), 1, "one block a record");
    let failing = failing[0].to_vec();
    let torn = chunk_torn(&removal(&entries, 0, 0, 0)).to_vec();
    let right = removal(&entries, 0, 0, 0).to_vec();
    let hole = Hole {
        lsn: 0,
        cause: BlockHole::Content,
    };
    for certified in [0, 1] {
        let what = format!("certified {certified}");
        let damaged = issued(&units, (certified, 1), &[&failing, &torn, &failing]);
        assert_eq!(
            (&damaged.suffix.damage[..], &damaged.suffix.unread[..]),
            (&[hole][..], &[][..]),
            "{what}: the second read opens no block"
        );
        assert_eq!(
            fallback(&damaged, damaged.suffix.damage_cause()),
            Verdict::Drop,
            "{what}"
        );

        let opened = issued(&units, (certified, 1), &[&failing, &right]);
        unread_and_held(
            &opened,
            &[0],
            &format!("{what}: the second read opens another block"),
        );
        no_hole_at(&opened, 0, &what);
    }
}

#[test]
fn a_third_read_that_returns_the_second_read_s_bytes_starts_no_further_replay() {
    let (entries, units) = small();
    let right = removal(&entries, 0, 0, 0);
    let torn = [chunk_torn(&right), torn_at(&right, UNIT_LEN - 2)];
    let read = |block: &[u8]| read_of(&[block, &UNWRITTEN]);
    let replays = |third: &[u8]| {
        REPLAYS.with(|replays| replays.set(0));
        let issues = [read(&torn[0][..]), read(&torn[1][..]), read(third)];
        let load = issued(&units, (0, 2), &[&issues[0], &issues[1], &issues[2]]);
        (REPLAYS.with(std::cell::Cell::get), load.suffix.unread.len())
    };
    assert_eq!(
        replays(&torn[1][..]),
        (2, 0),
        "the third read returns the second read's bytes"
    );
    assert_eq!(
        replays(&right[..]),
        (3, 0),
        "control: a third read that opens the block is replayed"
    );
}

#[test]
fn a_round_that_withholds_a_block_leaves_no_replay_owed_to_the_round_behind_it() {
    let (entries, units) = small();
    let right = removal(&entries, 0, 0, 0);
    let torn = [chunk_torn(&right), torn_at(&right, UNIT_LEN - 2)];
    let (first, other) = (
        removal(&entries, 1, 1, 1),
        removal(&entries, 1, 1, ANOTHER + 1),
    );
    let read = |ahead: &[u8], block: &[u8]| read_of(&[ahead, block, &UNWRITTEN]);
    let issues = [
        read(&torn[0][..], &first[..]),
        read(&torn[1][..], &other[..]),
        read(&torn[1][..], &other[..]),
    ];
    REPLAYS.with(|replays| replays.set(0));
    let load = issued(&units, (0, 3), &[&issues[0], &issues[1], &issues[2]]);
    assert_eq!(
        (REPLAYS.with(std::cell::Cell::get), &load.suffix.unread[..]),
        (2, &[1][..]),
        "the second issue withholds block 1 and changes block 0, and the third issue repeats it"
    );
}

fn malformed(lsn: u64) -> Unit {
    let mut unit = Box::new([0; UNIT_LEN]);
    super::delta::seal_into(Crc32c::detect(), block(lsn), &[], &mut unit);
    unit
}

#[test]
fn a_block_that_one_read_shows_sealed_and_malformed_takes_no_class_from_reads_that_fail_its_checksums()
 {
    let (entries, units) = small();
    let sealed = malformed(0);
    let torn = chunk_torn(&removal(&entries, 0, 0, 0));
    let behind = removal(&entries, 1, 1, 1);
    let behind = [chunk_torn(&behind), torn_at(&behind, UNIT_LEN - 2), behind];
    let read = |ahead: [&Unit; 3]| -> Vec<Vec<u8>> {
        let issues = ahead.iter().zip(&behind);
        issues
            .map(|(ahead, behind)| read_of(&[&ahead[..], &behind[..]]))
            .collect()
    };
    let content = Hole {
        lsn: 0,
        cause: BlockHole::Content,
    };
    for certified in [0, 1] {
        let what = format!("certified {certified}");
        let issues = read([&sealed, &torn, &torn]);
        let ahead = issued(
            &units,
            (certified, 2),
            &[&issues[0], &issues[1], &issues[2]],
        );
        unread_and_held(
            &ahead,
            &[0],
            &format!("{what}, malformed and then one misread twice"),
        );
        no_hole_at(&ahead, 0, &what);

        let issues = read([&torn, &torn, &sealed]);
        let last = issued(
            &units,
            (certified, 2),
            &[&issues[0], &issues[1], &issues[2]],
        );
        unread_and_held(
            &last,
            &[0],
            &format!("{what}, one misread twice and then malformed"),
        );
        no_hole_at(&last, 0, &what);

        let issues = read([&sealed, &sealed, &sealed]);
        let alike = issued(
            &units,
            (certified, 2),
            &[&issues[0], &issues[1], &issues[2]],
        );
        assert_eq!(
            (&alike.suffix.damage[..], &alike.suffix.unread[..]),
            (&[content][..], &[][..]),
            "{what}: each read returns the malformed block alike"
        );
        assert_eq!(
            fallback(&alike, alike.suffix.damage_cause()),
            Verdict::Drop,
            "{what}"
        );
    }
}
