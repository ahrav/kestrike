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
}

fn ruled(images: &[Option<Image>]) -> Ruled {
    let first = images[0];
    match first.filter(|_| images.iter().all(|image| *image == first)) {
        Some(image) if image.opens() => Ruled::Loads(image),
        Some(image) => Ruled::Classed(image),
        None => Ruled::Unread,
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
    let first: Vec<Option<Image>> = match &order[0] {
        Some(issue) => issue.iter().copied().map(Some).collect(),
        None => vec![None; blocks],
    };
    let fails = |image: &Option<Image>| image.is_some_and(|image| !image.opens());
    let issues = 1 + usize::from(first.iter().any(fails));
    let settled: Vec<Ruled> = (0..blocks)
        .map(|at| {
            let images = order[..issues].iter();
            let images = images.map(|issue| issue.as_ref().map(|issue| issue[at]));
            ruled(&images.collect::<Vec<_>>())
        })
        .collect();
    let opened = |image: &Option<Image>| image.is_some_and(Image::opens);
    let passed = |image: &Option<Image>| image.is_some_and(Image::passes);
    let hole = first.iter().position(|image| !opened(image)).map(|at| {
        let kind = match settled[at] {
            Ruled::Classed(image) => image.kind(),
            _ => Kind::Unread,
        };
        let damaged = (at as u64) < certified || first[at..].iter().any(passed);
        ((at as u64, kind), damaged)
    });
    let crossed =
        |at: &usize| settled[*at] == Ruled::Classed(Image::Crossed) && *at as u64 >= certified;
    let unread = (0..blocks).filter(|&at| settled[at] == Ruled::Unread);
    let unread: Vec<u64> = unread.map(|at| at as u64).collect();
    let other: Vec<u64> = (0..blocks).filter(crossed).map(|at| at as u64).collect();
    let damaged = hole.is_some_and(|hole| hole.1);
    let holes = |damage: bool| hole.filter(|hole| hole.1 == damage).map(|hole| hole.0);
    Expected {
        issues,
        installs: unread.is_empty() && other.is_empty() && !damaged,
        unread,
        damage: holes(true).into_iter().collect(),
        tails: holes(false).into_iter().collect(),
        other,
        loaded: (first.iter())
            .map(|image| image.filter(|image| image.opens()))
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
        assert!(issues < order.len(), "{order:?}: a read has two issues");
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
            {
                let order = [first.clone(), second.clone()];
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
                    let equal = issued == 1 || order[0] == order[1];
                    assert!(
                        equal || !load.installable(),
                        "{row}: a load installs over two reads that differ"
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

#[test]
fn every_pair_of_reads_of_two_blocks_ends_as_the_rule_s_words_give() {
    let mut values = issues_of(&[&IMAGES[..]; 2]);
    values.push(None);
    assert_eq!(values.len(), 65);
    assert_eq!(held_to_the_rule(&values, &values, 2), 65 * 65 * 3);
}

#[test]
fn every_pair_of_reads_of_three_blocks_ends_as_the_rule_s_words_give() {
    let images = [Image::Right, Image::Torn, Image::Another];
    let values = issues_of(&[&images[..]; 3]);
    assert_eq!(held_to_the_rule(&values, &values, 3), 27 * 27 * 4);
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

        let none = issued(&units, (certified, 2), &[&[]]);
        unread_and_held(&none, &[0, 1], &format!("{what}, one issue with no bytes"));
    }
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

    fn load(&self, certified: u64, block: [&Unit; 2]) -> (SlotLoad, Vec<usize>) {
        let issues = block.map(|block| read_of(&[&block[..], &self.behind[..]]));
        let issues: [&[u8]; 2] = [&issues[0], &issues[1]];
        let ahead: [&[u8]; 1] = [&self.ahead[..]];
        read_by_read(&self.units, (certified, 3), &[(0, &ahead), (1, &issues)])
    }

    fn last_block_read_wrong_once(&self, certified: u64) -> Result<(), String> {
        let torn = chunk_torn(&self.right);
        let ahead: [&[u8]; 1] = [&self.ahead[..]];
        let last: [&[u8]; 2] = [&torn[..], &self.right[..]];
        let reads: [(u64, &[&[u8]]); 2] = [(0, &ahead), (1, &last)];
        let (load, issues) = read_by_read(&self.units, (certified, 2), &reads);
        let what = format!("certified {certified}");
        assert_eq!(issues, [1, 2], "{what}");
        if load.installable() {
            return Err(
                "the load installs over a last block that its second read opens, and loses the block's removal"
                    .to_string(),
            );
        }
        unread_and_held(&load, &[1], &what);
        no_hole_at(&load, 1, &what);
        Ok(())
    }
}

#[test]
fn a_last_block_that_fails_its_first_read_alone_is_unread_and_no_tail() {
    let pair = Pair::new();
    for certified in 0..=2 {
        assert_eq!(pair.last_block_read_wrong_once(certified), Ok(()));
    }
}

#[test]
fn control_a_load_that_keeps_a_block_its_two_reads_dispute_installs_without_the_block_s_removal() {
    let pair = Pair::new();
    for certified in [0, 1] {
        KEEP_DISPUTED.with(|plant| plant.set(true));
        let refused = pair.last_block_read_wrong_once(certified);
        KEEP_DISPUTED.with(|plant| plant.set(false));
        assert_eq!(
            refused.expect_err("the planted load installs"),
            "the load installs over a last block that its second read opens, and loses the block's removal"
        );
    }
}

#[test]
fn a_failed_read_and_then_an_image_that_fits_leave_the_block_unread_whatever_the_image_holds() {
    let pair = Pair::new();
    let torn = chunk_torn(&pair.right);
    for (image, again) in [("wrong", &pair.wrong), ("right", &pair.right)] {
        for certified in 0..=3 {
            let what = format!("certified {certified}, a {image} image behind a failed read");
            let (load, issues) = pair.load(certified, [&torn, again]);
            assert!(
                !load.installable(),
                "{what}: the load installs an image that its first read did not return"
            );
            unread_and_held(&load, &[1], &what);
            no_hole_at(&load, 1, &what);
            assert_eq!(issues, [1, 2], "{what}: no read is issued a third time");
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
        let reads: [(u64, &[&[u8]]); 2] = [(0, &[&pair.ahead[..]]), (1, &[&wrong, &right])];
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
