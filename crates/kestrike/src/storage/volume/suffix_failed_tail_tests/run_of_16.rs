use super::*;
use crate::bind::DeviceKind::Ebs;
use crate::storage::CaptureEntry;
use crate::storage::recovery::delta::Record;
use crate::storage::warm_sim::regioned;

const RUN: u64 = 16;

const PLACES: [(u64, u8); 5] = [(0, BYSTANDER), (3, OTHER), (6, 2), (9, 4), (12, LATER)];

pub(super) fn removals<'e>(captured: impl Fn(u8) -> &'e CaptureEntry, last: Record) -> Vec<Record> {
    let ahead = (0..RUN - 1).map(|lsn| {
        let named = PLACES.iter().find(|(place, _)| *place == lsn);
        let mut entry = captured(named.map_or(BYSTANDER, |(_, n)| *n)).clone();
        if named.is_none() {
            entry.allocation += lsn;
        }
        removal_of(&entry)
    });
    ahead.chain([last]).collect()
}

pub(super) fn land(media: &Media, session: u64, missing: u64) {
    for lsn in START..START + RUN {
        let at = block_unit(lsn) as usize * IO_UNIT;
        let block = Block {
            shard: shard(),
            session,
            lsn,
        };
        let named = renamed(block, START, &media.borrow()[at..at + IO_UNIT]);
        let mut medium = media.borrow_mut();
        match lsn == START + missing {
            true => medium[at..at + IO_UNIT].fill(0),
            false => medium[at..at + IO_UNIT].copy_from_slice(&named[..]),
        }
    }
}

#[test]
fn a_standby_behind_a_command_of_16_blocks_with_any_one_missing_opens_warm_at_that_block_and_serves_no_invalidated_version()
 {
    let _region = regioned(64);
    for missing in 0..=RUN {
        let history = History {
            run: Some(missing),
            kind: Some(Ebs),
            ..AT_REST
        };
        let seen = recovered_under(Removal::Invalidated, Tail::Whole, history);
        assert_eq!(
            seen.sealed.len() as u64,
            RUN,
            "premise, block {missing}: {seen:?}"
        );
        assert!(
            seen.outcome == MetadataOutcome::Open && seen.live,
            "block {missing} is missing: {seen:?}"
        );
        let torn = missing < RUN;
        assert_eq!(
            (seen.damage, seen.tails, seen.behind, seen.unread),
            (0, u32::from(torn), (RUN - 1).saturating_sub(missing), 0),
            "block {missing} is missing: {seen:?}"
        );
        assert_eq!(
            (seen.covers, seen.admits, seen.late, seen.omitted),
            (true, false, (true, false), u64::from(torn)),
            "block {missing} is missing: the coverage holds the invalidated version: {seen:?}"
        );
        let removed = |n: u8| {
            PLACES
                .iter()
                .any(|(place, of)| *of == n && *place < missing)
        };
        let answers: Vec<_> = (1..=COUNT)
            .map(|n| match n == NAMED || removed(n) {
                true => (n, Answer::Missing),
                false => (n, Answer::Bytes(content(n))),
            })
            .collect();
        assert_eq!(seen.answers, answers, "block {missing} is missing");
    }
}
