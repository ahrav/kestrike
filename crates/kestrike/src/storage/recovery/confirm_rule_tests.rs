use super::checkpoint::*;
use super::checkpoint_tests::{SESSION, canonical, checkpoint, entries, settle};
use super::confirm_read_tests::{
    Unit, chunk_torn, issued, issued_by_read, read_by_read, suffix_decode, torn_at,
};
use super::delta::{BlockHole, Cause, Record, identity_of};
use super::delta_replay::Hole;
use super::delta_tests::{block, packed_at, packed_sectored_at, wide};
use super::{CaptureEntry, LoadCause};
use crate::storage::record::{Crc32c, HeaderMismatch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Right,
    Another,
    Malformed,
    Crossed,
    Lap,
    Zero,
    Torn,
    Noise,
}

const IMAGES: [Image; 8] = [
    Image::Right,
    Image::Another,
    Image::Malformed,
    Image::Crossed,
    Image::Lap,
    Image::Zero,
    Image::Torn,
    Image::Noise,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chunk,
    Content,
    Key,
    Allocation,
    Magic,
    Unread,
}

impl Image {
    fn opens(self) -> bool {
        matches!(self, Self::Right | Self::Another)
    }

    fn sealed(self) -> bool {
        self.opens() || matches!(self, Self::Malformed | Self::Crossed)
    }

    fn passes(self) -> bool {
        self.opens() || self == Self::Malformed
    }

    fn kind(self) -> Kind {
        match self {
            Self::Malformed => Kind::Content,
            Self::Crossed => Kind::Key,
            Self::Lap => Kind::Allocation,
            Self::Zero | Self::Noise => Kind::Magic,
            _ => Kind::Chunk,
        }
    }
}

fn kind_of(cause: BlockHole) -> Kind {
    match cause {
        BlockHole::Chunk => Kind::Chunk,
        BlockHole::Content => Kind::Content,
        BlockHole::Unread => Kind::Unread,
        BlockHole::Header(HeaderMismatch::Key) => Kind::Key,
        BlockHole::Header(HeaderMismatch::Magic { .. }) => Kind::Magic,
        BlockHole::Header(HeaderMismatch::Allocation { .. }) => Kind::Allocation,
        other => panic!("no image of the table fails as {other:?}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ruled {
    Loads(Image),
    Classed(Image),
    Unread,
    Further,
}

fn ruled(images: &[Option<Image>]) -> Ruled {
    let whole: Option<Vec<Image>> = images.iter().copied().collect();
    let Some(images) = whole else {
        return Ruled::Unread;
    };
    let (latest, earlier) = images.split_last().expect("a read has an issue");
    let pairs = || (0..images.len()).flat_map(|a| (a + 1..images.len()).map(move |b| (a, b)));
    let differ =
        |(a, b): (usize, usize)| images[a].sealed() && images[b].sealed() && images[a] != images[b];
    if pairs().any(differ) {
        Ruled::Unread
    } else if latest.opens() {
        match earlier.is_empty() || earlier.contains(latest) {
            true => Ruled::Loads(*latest),
            false => Ruled::Further,
        }
    } else if earlier
        .iter()
        .any(|image| image.sealed() && image != latest)
    {
        Ruled::Further
    } else if earlier.contains(latest) {
        Ruled::Classed(*latest)
    } else {
        Ruled::Further
    }
}

type Issue = Option<Vec<Image>>;

struct Expected {
    issues: usize,
    unread: Vec<u64>,
    damage: Vec<(u64, Kind)>,
    tails: Vec<(u64, Kind)>,
    other: Vec<u64>,
    loaded: Vec<Option<Image>>,
    installs: bool,
}

fn expected(order: &[Issue], blocks: usize, certified: u64) -> Expected {
    let seen = |issues: usize, at: usize| -> Vec<Option<Image>> {
        let images = order[..issues].iter();
        images
            .map(|issue| issue.as_ref().map(|issue| issue[at]))
            .collect()
    };
    let further = |issues: usize| (0..blocks).any(|at| ruled(&seen(issues, at)) == Ruled::Further);
    let issues = match (further(1), further(2)) {
        (false, _) => 1,
        (true, false) => 2,
        (true, true) => 3,
    };
    let settled: Vec<Ruled> = (0..blocks)
        .map(|at| match ruled(&seen(issues, at)) {
            Ruled::Further => Ruled::Unread,
            settled => settled,
        })
        .collect();
    let loads = |ruled: &Ruled| matches!(ruled, Ruled::Loads(_));
    let passes = |ruled: &Ruled| match ruled {
        Ruled::Loads(_) => true,
        Ruled::Classed(image) => image.passes(),
        _ => false,
    };
    let first = settled.iter().position(|ruled| !loads(ruled));
    let hole = first.map(|at| {
        let kind = match settled[at] {
            Ruled::Classed(image) => image.kind(),
            _ => Kind::Unread,
        };
        let damaged = (at as u64) < certified || settled[at..].iter().any(passes);
        ((at as u64, kind), damaged)
    });
    let crossed =
        |at: &usize| settled[*at] == Ruled::Classed(Image::Crossed) && *at as u64 >= certified;
    let unread = (0..blocks).filter(|&at| settled[at] == Ruled::Unread);
    let unread: Vec<u64> = unread.map(|at| at as u64).collect();
    let other: Vec<u64> = (0..blocks).filter(crossed).map(|at| at as u64).collect();
    let damaged = hole.is_some_and(|hole| hole.1);
    Expected {
        issues,
        installs: unread.is_empty() && other.is_empty() && !damaged,
        unread,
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
        other,
        loaded: (settled.iter())
            .map(|ruled| match ruled {
                Ruled::Loads(image) => Some(*image),
                _ => None,
            })
            .collect(),
    }
}

pub(super) const ANOTHER: usize = 6;
const LAP: u64 = 1 << 12;

pub(super) fn small() -> (Vec<CaptureEntry>, Vec<Unit>) {
    let entries = entries(12);
    let units = encode(Crc32c::detect(), checkpoint(5), &entries, u32::MAX).unwrap();
    (entries, units)
}

pub(super) fn removal(entries: &[CaptureEntry], lsn: u64, seq: u64, entry: usize) -> Unit {
    let record = Record::Remove {
        identity: identity_of(&entries[entry]),
        cause: Cause::Evict,
    };
    let packed = packed_at(block(lsn), [(seq, &record)]);
    assert_eq!(packed.len(), 1, "one block a record");
    packed[0].clone()
}

fn crossed(entries: &[CaptureEntry], lsn: u64) -> Unit {
    let record = Record::Remove {
        identity: identity_of(&entries[lsn as usize]),
        cause: Cause::Evict,
    };
    packed_sectored_at(block(lsn), lsn, std::slice::from_ref(&record))[0].clone()
}

fn malformed(lsn: u64) -> Unit {
    let mut unit = Box::new([0; UNIT_LEN]);
    super::delta::seal_into(Crc32c::detect(), block(lsn), &[], &mut unit);
    unit
}

fn bank(entries: &[CaptureEntry], blocks: u64) -> Vec<[Unit; 8]> {
    let images = |lsn: u64| {
        let right = removal(entries, lsn, lsn, lsn as usize);
        let torn = chunk_torn(&right);
        [
            right,
            removal(entries, lsn, lsn, ANOTHER + lsn as usize),
            malformed(lsn),
            crossed(entries, lsn),
            removal(entries, lsn + LAP, lsn, lsn as usize),
            Box::new([0; UNIT_LEN]),
            torn,
            Box::new([0x11; UNIT_LEN]),
        ]
    };
    (0..blocks).map(images).collect()
}

fn issue_of(bank: &[[Unit; 8]], issue: &Issue) -> Vec<u8> {
    let Some(issue) = issue else {
        return Vec::new();
    };
    let units = issue.iter().zip(bank);
    let units = units.map(|(image, bank)| &bank[*image as usize]);
    units.flat_map(|unit| unit.iter().copied()).collect()
}

fn run(units: &[Unit], bank: &[[Unit; 8]], order: &[Issue], certified: u64) -> (SlotLoad, usize) {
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

fn held_to_the_rule(firsts: &[Issue], values: &[Issue], blocks: usize) -> usize {
    let (entries, units) = small();
    let bank = bank(&entries, blocks as u64);
    let mut rows = 0;
    for first in firsts {
        for second in values {
            for third in values {
                let order = [first.clone(), second.clone(), third.clone()];
                for certified in 0..=blocks as u64 {
                    let row = format!("{order:?}, certified {certified}");
                    let want = expected(&order, blocks, certified);
                    let (load, issued) = run(&units, &bank, &order, certified);
                    let report = &load.suffix;
                    assert_eq!(issued, want.issues, "{row}");
                    assert_eq!(
                        (&report.unread, report.missed),
                        (&want.unread, want.unread.len() as u64),
                        "{row}"
                    );
                    let named = |holes: &[Hole]| -> Vec<(u64, Kind)> {
                        let holes = holes.iter();
                        holes.map(|hole| (hole.lsn, kind_of(hole.cause))).collect()
                    };
                    assert_eq!(
                        (named(&report.damage), named(&report.tails)),
                        (want.damage.clone(), want.tails.clone()),
                        "{row}"
                    );
                    assert_eq!(report.other, want.other, "{row}");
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
                        let seen = |image: Image| {
                            let issues = order[..issued].iter().flatten();
                            issues.into_iter().any(|issue| issue[at] == image)
                        };
                        let classed = (want.damage.iter().chain(&want.tails))
                            .any(|hole| hole.0 == at as u64 && hole.1 != Kind::Unread);
                        let opened = seen(Image::Right) || seen(Image::Another);
                        assert!(!(opened && classed), "{row}: block {at} takes a class");
                        let lost = seen(Image::Right) && loaded.contains(&entries[at]);
                        assert!(
                            !lost || !report.unread.is_empty(),
                            "{row}: block {at} loses its removal"
                        );
                    }
                    assert_eq!(
                        (load.verdict, load.installable()),
                        (Ok(()), want.installs),
                        "{row}"
                    );
                    rows += 1;
                }
            }
        }
    }
    rows
}

fn issues_of(images: &[&[Image]]) -> Vec<Issue> {
    let mut issues = vec![Vec::new()];
    for images in images {
        let longer = issues.iter().flat_map(|issue| {
            images.iter().map(move |image| {
                let mut issue = issue.clone();
                issue.push(*image);
                issue
            })
        });
        issues = longer.collect();
    }
    issues.into_iter().map(Some).collect()
}

fn two_blocks(part: usize) {
    let behind = IMAGES.into_iter().filter(|image| *image != Image::Lap);
    let behind: Vec<Image> = behind.collect();
    let mut values = issues_of(&[&IMAGES[..], &behind[..]]);
    values.push(None);
    assert_eq!(values.len(), 57);
    let firsts = values
        .chunks(12)
        .nth(part)
        .expect("the table has five parts");
    assert_eq!(
        held_to_the_rule(firsts, &values, 2),
        firsts.len() * 57 * 57 * 3
    );
}

#[test]
fn every_order_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give_part_1_of_5() {
    two_blocks(0);
}

#[test]
fn every_order_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give_part_2_of_5() {
    two_blocks(1);
}

#[test]
fn every_order_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give_part_3_of_5() {
    two_blocks(2);
}

#[test]
fn every_order_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give_part_4_of_5() {
    two_blocks(3);
}

#[test]
fn every_order_of_a_read_of_two_blocks_ends_as_the_rule_s_words_give_part_5_of_5() {
    two_blocks(4);
}

#[test]
fn every_order_of_three_issues_of_a_read_of_three_blocks_ends_as_the_rule_s_words_give() {
    let images = [Image::Right, Image::Torn, Image::Another];
    let values = issues_of(&[&images[..]; 3]);
    assert_eq!(held_to_the_rule(&values, &values, 3), 19_683 * 4);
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
    assert_eq!(load.verdict, Ok(()), "{what}: the slot passes its rules");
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
    let lap = removal(&entries, 1 + LAP, 1, 1);
    let medium = read_of(&[&right[..], &lap[..]]);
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
    let torn = chunk_torn(&right);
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
            read_of(&[&torn[..], &first[..]]),
            read_of(&[&right[..], &later[..]]),
            read_of(&[&right[..], &later[..]]),
        ];
        let load = issued(
            &units,
            (certified, 2),
            &[&issues[0], &issues[1], &issues[2]],
        );
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);

        let ahead: [&[u8]; 3] = [&torn[..], &right[..], &right[..]];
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
            (rest.verdict, rest.installable()),
            (Ok(()), false),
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
            (damaged.verdict, damaged.installable()),
            (Ok(()), false),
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
        (3, 1),
        "control: a third read that opens the block is replayed, and its image agrees with no other read"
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

#[test]
fn a_block_that_one_read_shows_sealed_and_malformed_takes_no_class_from_reads_that_fail_its_checksums()
 {
    let (entries, units) = small();
    let sealed = malformed(0);
    let torn = chunk_torn(&removal(&entries, 0, 0, 0));
    let behind = removal(&entries, 1, 1, 1);
    let behind = [chunk_torn(&behind), behind.clone(), behind];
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
            (alike.verdict, alike.installable()),
            (Ok(()), false),
            "{what}"
        );
    }
}

#[test]
fn a_block_of_the_other_encoding_that_its_third_read_returns_as_zeroes_is_unread_and_the_load_holds()
 {
    let (entries, units) = small();
    let (sealed, lap) = (crossed(&entries, 0), removal(&entries, 1 + LAP, 1, 1));
    let first = read_of(&[&sealed[..], &UNWRITTEN]);
    let second = read_of(&[&sealed[..], &lap[..]]);
    let third = read_of(&[&UNWRITTEN, &UNWRITTEN]);
    let load = issued(&units, (0, 2), &[&first, &second, &third]);
    unread_and_held(&load, &[0], "the third read returns zeroes");
    no_hole_at(&load, 0, "the third read returns zeroes");
    assert_eq!(load.suffix.other, Vec::<u64>::new());

    let control = issued(&units, (0, 2), &[&first, &second, &first]);
    assert_eq!(
        (&control.suffix.other[..], &control.suffix.unread[..]),
        (&[0][..], &[][..]),
        "control: each read returns the block of the other encoding"
    );
    assert!(!control.installable(), "control");
}

#[test]
fn an_unwritten_block_that_its_third_read_returns_under_the_other_encoding_is_unread_and_the_load_holds()
 {
    let (entries, units) = small();
    let (sealed, lap) = (crossed(&entries, 0), removal(&entries, 1 + LAP, 1, 1));
    let first = read_of(&[&UNWRITTEN, &UNWRITTEN]);
    let second = read_of(&[&UNWRITTEN, &lap[..]]);
    let third = read_of(&[&sealed[..], &UNWRITTEN]);
    let load = issued(&units, (0, 2), &[&first, &second, &third]);
    unread_and_held(&load, &[0], "the third read returns a sealed block");
    no_hole_at(&load, 0, "the third read returns a sealed block");
    assert_eq!(load.suffix.other, Vec::<u64>::new());

    let control = issued(&units, (0, 2), &[&first, &second, &first]);
    assert_eq!(control.suffix.unread, Vec::<u64>::new(), "control");
    installs_with_the_tail_at(&control, 0, "control: each read returns zeroes at block 0");
}

#[test]
fn a_block_of_the_other_encoding_that_its_third_read_returns_torn_is_unread_beside_a_block_that_loads()
 {
    let (entries, units) = small();
    let (right, sealed) = (removal(&entries, 0, 0, 0), crossed(&entries, 1));
    let torn = [chunk_torn(&right), chunk_torn(&removal(&entries, 1, 1, 1))];
    let first = read_of(&[&right[..], &sealed[..]]);
    let second = read_of(&[&torn[0][..], &sealed[..]]);
    let third = read_of(&[&right[..], &torn[1][..]]);
    for certified in [0, 1] {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 2), &[&first, &second, &third]);
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);
        assert_eq!(load.suffix.other, Vec::<u64>::new(), "{what}");

        let control = issued(&units, (certified, 2), &[&first, &second, &first]);
        assert_eq!(
            (&control.suffix.other[..], &control.suffix.unread[..]),
            (&[1][..], &[][..]),
            "{what}, control: each read returns the block of the other encoding"
        );
    }
}

#[test]
fn a_block_that_one_issue_of_its_read_left_without_bytes_is_unread_and_its_read_is_not_issued_again()
 {
    let (entries, units) = small();
    let right = removal(&entries, 0, 0, 0);
    let torn = chunk_torn(&right);
    let below = issued(&units, (1, 1), &[&torn[..], &[]]);
    unread_and_held(&below, &[0], "a chunk failure and an issue with no bytes");
    no_hole_at(&below, 0, "a chunk failure and an issue with no bytes");
    let control = issued(&units, (1, 1), &[&torn[..], &torn[..]]);
    assert_eq!(
        (control.suffix.damage.len(), &control.suffix.unread[..]),
        (1, &[][..]),
        "control: two reads that return the chunk failure alike class the block"
    );

    let behind = chunk_torn(&removal(&entries, 1, 1, 1));
    let first = read_of(&[&right[..], &behind[..]]);
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 2), &[&first, &[]]);
        unread_and_held(&load, &[0, 1], &what);
        no_hole_at(&load, 1, &what);
        let loaded = super::checkpoint_tests::loaded(load.load());
        assert!(
            loaded.contains(&entries[0]),
            "{what}: the block that opened once applies no removal"
        );

        let none = issued(&units, (certified, 2), &[&[]]);
        unread_and_held(&none, &[0, 1], &format!("{what}, one issue with no bytes"));
    }
}

#[test]
fn a_failed_record_check_asks_again_for_a_block_behind_it_whose_latest_bytes_one_read_returned() {
    let (entries, units) = small();
    let limit = super::checkpoint_tests::limits().slot_count;
    let past = packed_at(block(0), [(0, &Record::Insert(wide(limit, 0, 1)))]);
    assert_eq!(past.len(), 1, "one block a record");
    let (right, another) = (removal(&entries, 1, 1, 1), removal(&entries, 1, 1, ANOTHER));
    let first = read_of(&[&past[0][..], &chunk_torn(&right)[..]]);
    let second = read_of(&[&past[0][..], &right[..]]);
    let third = read_of(&[&past[0][..], &another[..]]);
    for certified in 0..=2 {
        let what = format!("certified {certified}");
        let load = issued(&units, (certified, 2), &[&first, &second, &third]);
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);

        let control = issued(&units, (certified, 2), &[&first, &second, &second]);
        assert_eq!(
            (control.suffix.unread.len(), control.suffix.missed),
            (0, 0),
            "{what}, control: the third read returns the second read's bytes"
        );
        assert_eq!(
            control.suffix.damage_cause(),
            Some(LoadCause::Limit),
            "{what}, control"
        );
    }
}

#[test]
fn two_inserts_that_claim_one_unit_ask_again_for_the_block_that_opened_on_its_second_read_alone() {
    let (_, units) = small();
    let insert = |lsn: u64, slot: usize| {
        let packed = packed_at(block(lsn), [(lsn, &Record::Insert(wide(slot, 8, 1)))]);
        assert_eq!(packed.len(), 1, "one block a record");
        packed[0].clone()
    };
    let (first, other, behind) = (insert(0, 1), insert(0, 3), insert(1, 2));
    let torn = chunk_torn(&first);
    let once: [&[u8]; 1] = [&behind[..]];
    let ahead: [&[u8]; 3] = [&torn[..], &first[..], &other[..]];
    let load = issued_by_read(&units, (0, 2), &[(0, &ahead), (1, &once)]);
    unread_and_held(&load, &[0], "the third issue returns another insert");
    no_hole_at(&load, 0, "the third issue returns another insert");

    let ahead: [&[u8]; 3] = [&torn[..], &first[..], &first[..]];
    let control = issued_by_read(&units, (0, 2), &[(0, &ahead), (1, &once)]);
    assert_eq!(
        (control.suffix.withheld.len(), &control.suffix.unread[..]),
        (2, &[][..]),
        "control: the third issue returns the second issue's bytes, and the two inserts are withheld"
    );
}

#[test]
fn a_final_set_past_its_entry_cap_holds_the_load_where_a_unit_opened_on_its_second_read_alone() {
    use super::checkpoint_tests::{limits, no_suffix, routing};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    use crate::storage::device::BlockWrite;
    let (entries, units) = small();
    let insert = packed_at(block(0), [(0, &Record::Insert(wide(40, 5000, 1)))]);
    assert_eq!(insert.len(), 1, "one block a record");
    let read = |first: &Unit| {
        let prefix = Layout {
            units: FIRST_SLOT_UNIT + 1,
            ..no_suffix()
        };
        let ancestry = [Suffix {
            session: SESSION,
            start: 0,
            certified: 0,
            end: 1,
        }];
        let limits = super::LoadLimits {
            n_max: entries.len(),
            ..limits()
        };
        let mut decode = SlotDecode::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            checkpoint(5),
            units.len() as u32,
            SESSION,
            limits,
            routing(4),
            (prefix, 0, &ancestry),
        )
        .unwrap();
        super::confirm_read_tests::land(&mut decode, 0, &units[..1]);
        super::confirm_read_tests::land(&mut decode, 1, std::slice::from_ref(first));
        if let Some(again) = decode.take_reread(|_, _| true) {
            assert_eq!(again, Reread::Units { first: 1, count: 1 });
            super::confirm_read_tests::land(&mut decode, 1, &units[1..2]);
        }
        for at in 2..units.len() {
            super::confirm_read_tests::land(&mut decode, at, &units[at..at + 1]);
        }
        decode.blocks(0, 1, insert[0].to_vec());
        settle(&mut decode, None);
        assert_eq!(decode.take_reread(|_, _| true), None);
        assert!(decode.done());
        decode.finish().expect("no helper failed")
    };
    let once = read(&units[1]);
    assert_eq!(
        (once.verdict, once.cause, once.refused_by_final_set()),
        (
            Err(super::LoadRefusal::Entries),
            Some(LoadCause::Limit),
            true
        ),
        "control: the slot's entries and the suffix's insert pass the cap of the final set"
    );
    assert_eq!(once.reread_units, 0, "control");

    let twice = read(&chunk_torn(&units[1]));
    assert_eq!(
        (twice.verdict, twice.cause, twice.reread_units),
        (Err(super::LoadRefusal::Unreadable), None, 1),
        "unit 1 opens on its second read alone"
    );
    let damage = twice.damage.expect("the load names its unread unit");
    assert_eq!((damage.failed, damage.unread), (vec![], vec![1]));
}

struct Pair {
    entries: Vec<CaptureEntry>,
    units: Vec<Unit>,
    ahead: Unit,
    right: Unit,
    wrong: Unit,
    behind: Unit,
}

impl Pair {
    fn new() -> Self {
        let (entries, units) = small();
        let [ahead, right, behind] = [0, 1, 2].map(|lsn| removal(&entries, lsn, lsn, lsn as usize));
        let wrong = removal(&entries, 1, 1, ANOTHER);
        Self {
            entries,
            units,
            ahead,
            right,
            wrong,
            behind,
        }
    }

    fn load(&self, certified: u64, block: [&Unit; 3]) -> (SlotLoad, Vec<usize>) {
        let issues = block.map(|block| read_of(&[&block[..], &self.behind[..]]));
        let issues: [&[u8]; 3] = [&issues[0], &issues[1], &issues[2]];
        let ahead: [&[u8]; 1] = [&self.ahead[..]];
        read_by_read(&self.units, (certified, 3), &[(0, &ahead), (1, &issues)])
    }

    fn held_between_two_images(&self, certified: u64) -> Result<(), String> {
        let torn = chunk_torn(&self.right);
        let (load, issues) = self.load(certified, [&torn, &self.wrong, &self.right]);
        if load.installable() {
            return Err(format!(
                "the load installs the records of one wrong read behind a failed one, over {issues:?} issues, and loses block 1's removal"
            ));
        }
        let what = format!("certified {certified}");
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);
        assert_eq!(issues, [1, 3], "{what}");
        Ok(())
    }

    fn installs_without(
        &self,
        (load, issues): (SlotLoad, Vec<usize>),
        gone: [usize; 3],
        what: &str,
    ) {
        assert_eq!(issues, [1, 3], "{what}: the issues of each read");
        let report = &load.suffix;
        assert_eq!(
            (&report.damage[..], &report.tails[..], &report.unread[..]),
            (&[][..], &[][..], &[][..]),
            "{what}"
        );
        assert!(load.installable(), "{what}");
        let kept = self.entries.iter().enumerate();
        let kept = kept.filter(|(at, _)| !gone.contains(at));
        let kept = kept.map(|(_, entry)| entry.clone()).collect();
        assert_eq!(
            super::checkpoint_tests::loaded(load.load()),
            canonical(kept),
            "{what}: each block's removal applies"
        );
    }
}

#[test]
fn a_block_that_opens_on_its_second_read_with_other_records_than_its_third_is_unread_and_installs_nothing()
 {
    let pair = Pair::new();
    for certified in 0..=3 {
        assert_eq!(
            pair.held_between_two_images(certified),
            Ok(()),
            "certified {certified}"
        );
    }
}

#[test]
fn control_a_block_that_loads_on_its_latest_read_alone_installs_one_wrong_read_behind_a_failed_one()
{
    let pair = Pair::new();
    for certified in 0..=3 {
        LATEST_OPENS.with(|plant| plant.set(true));
        let refused = pair.held_between_two_images(certified);
        LATEST_OPENS.with(|plant| plant.set(false));
        assert_eq!(
            refused.expect_err("the planted load installs"),
            "the load installs the records of one wrong read behind a failed one, over [1, 2] issues, and loses block 1's removal"
        );
    }
}

#[test]
fn a_block_whose_first_read_fails_and_whose_later_two_reads_return_one_wrong_image_that_fits_loads_with_that_image()
 {
    let pair = Pair::new();
    let torn = chunk_torn(&pair.right);
    for certified in 0..=3 {
        let loaded = pair.load(certified, [&torn, &pair.wrong, &pair.wrong]);
        pair.installs_without(loaded, [0, ANOTHER, 2], &format!("certified {certified}"));
    }
}

#[test]
fn a_block_whose_first_read_fails_and_whose_later_two_reads_are_right_loads_over_three_issues() {
    let pair = Pair::new();
    for first in [chunk_torn(&pair.right), Box::new(UNWRITTEN)] {
        for certified in 0..=3 {
            let loaded = pair.load(certified, [&first, &pair.right, &pair.right]);
            pair.installs_without(loaded, [0, 1, 2], &format!("certified {certified}"));
        }
    }
}

#[test]
fn a_block_whose_only_read_returns_a_wrong_image_that_fits_loads_with_that_image() {
    let pair = Pair::new();
    let right = read_of(&[&pair.right[..], &pair.behind[..]]);
    let wrong = read_of(&[&pair.wrong[..], &pair.behind[..]]);
    for certified in 0..=3 {
        let what = format!("certified {certified}");
        let reads: [(u64, &[&[u8]]); 2] = [(0, &[&pair.ahead[..]]), (1, &[&wrong, &right, &right])];
        let (load, issues) = read_by_read(&pair.units, (certified, 3), &reads);
        assert_eq!(issues, [1, 1], "{what}: no block asks for a further read");
        assert!(load.installable(), "{what}");
        let loaded = super::checkpoint_tests::loaded(load.load());
        assert_eq!(
            (
                loaded.contains(&pair.entries[1]),
                loaded.contains(&pair.entries[ANOTHER])
            ),
            (true, false),
            "{what}: the wrong image's removal applies in the place of block 1's"
        );
    }
}

#[test]
fn a_block_that_opened_on_two_equal_reads_is_unread_where_its_neighbour_s_third_read_returns_it_wrong()
 {
    let pair = Pair::new();
    let [torn, behind_torn] = [chunk_torn(&pair.right), chunk_torn(&pair.behind)];
    let issues = [
        read_of(&[&torn[..], &pair.behind[..]]),
        read_of(&[&pair.right[..], &pair.behind[..]]),
        read_of(&[&pair.right[..], &behind_torn[..]]),
    ];
    let issues: [&[u8]; 3] = [&issues[0], &issues[1], &issues[2]];
    for certified in 0..=3 {
        let what = format!("certified {certified}");
        let reads: [(u64, &[&[u8]]); 2] = [(0, &[&pair.ahead[..]]), (1, &issues)];
        let (load, issued) = read_by_read(&pair.units, (certified, 3), &reads);
        assert_eq!(issued, [1, 3], "{what}");
        unread_and_held(&load, &[2], &what);
        no_hole_at(&load, 2, &what);
    }
}

#[test]
fn a_block_that_first_opens_on_a_read_of_the_last_round_is_unread_and_one_round_earlier_it_loads() {
    let rounds = CONFIRM_ROUNDS as usize;
    let (entries, units, written) = super::confirm_read_tests::removals(rounds);
    for (chain, unread) in [(rounds - 1, vec![]), (rounds, vec![rounds as u64 - 1])] {
        let torn: Vec<Unit> = written[..chain].iter().map(chunk_torn).collect();
        let issues: Vec<[&[u8]; 3]> = (torn.iter().zip(&written))
            .map(|(torn, right)| [&torn[..], &right[..], &right[..]])
            .collect();
        let reads = issues.iter().enumerate();
        let reads: Vec<(u64, &[&[u8]])> =
            reads.map(|(lsn, read)| (lsn as u64, &read[..])).collect();
        let (load, issued) = read_by_read(&units, (chain as u64, chain as u64), &reads);
        let what = format!("{chain} blocks below the certified end, each wrong on its first read");
        let mut expected = vec![3; chain];
        expected[chain - 1] -= unread.len();
        assert_eq!(
            (&load.suffix.unread, load.installable(), issued),
            (&unread, unread.is_empty(), expected),
            "{what}"
        );
        assert_eq!(load.suffix.missed, unread.len() as u64, "{what}");
        if unread.is_empty() {
            assert_eq!(
                super::checkpoint_tests::whole(load),
                super::GuardedLoad::Warm(canonical(entries[chain..].to_vec())),
                "{what}: each block's removal applies"
            );
        }
    }
}
