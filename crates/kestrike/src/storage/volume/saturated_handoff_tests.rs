//! A load over a saturated coverage page: what it may restore, and the records that a rule of restoring has
//! to refuse.
//!
//! A saturated page covers every version of every key on it. The tenure that serves keeps its residents there;
//! the tenure that loads next fences the page, and its load omits every checkpoint member on it, also one
//! that no INVALIDATE named. The cases here hold a rule that would let that load pass over the page's
//! saturation, and they run it over this tree's load: the rule only chooses the coverage that the warm source
//! carries, the page's saturation or an empty page in its place.
//!
//! The rule reads the record and the page value that the loading tenure's fence replaced
//! ([`passes_over`], [`Condition`]). It passes over the page where the tenure that fenced it last is the one
//! whose capture the record names, and the chain holds nothing but that tenure's own suffix with its reserved
//! end at its certified end. A tenure's log takes no record at or above the reserved end that the store
//! recorded for it, so under such a record every record of that tenure is certified: its checkpoint and its
//! suffix are its membership, and its membership holds no version it invalidated. Ahead of a planned
//! handoff the outgoing tenure's last certify closes the suffix, which lowers the reserved end to the
//! settled head ([`closing`], [`Demand`]); the handing write is this tree's and keeps what it read. This
//! tree has no closing certify and its load passes over nothing, so on this tree every history ends as
//! [`MAIN`] does.
//!
//! Each history is a made record over the media and the store pages of a tenure of twelve objects. The object
//! [`NAMED`] lies on the saturated page and its INVALIDATE was acknowledged; in each control the REMOVE of
//! that INVALIDATE is in no block that the load reads. A control asserts two things: under the rule the
//! object stays out, and under the rule less one condition, or behind a closing certify less one demand, it
//! is served again. The object [`Outgoing::spared`] lies on the same page and no INVALIDATE named it: the
//! gain is that a load behind a closed suffix serves its bytes, which a rule that restores nothing does not.
//!
//! Not shown here: the volume side of a handoff, which is the restart's.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::flip::{bumped, taken_over, transferred};
use crate::failover::records::{
    Ancestry, CoveragePage, Record, ShardRecord, SuccessorRule, Suffix,
};
use crate::failover::restart::tests::shard_now;
use crate::failover::retire::Target;
use crate::failover::takeover::tests::c_host;
use crate::net::ownership::session_of;
use crate::storage::checkpoint::{PossiblyNamed, certify, reserve_unbound, settled_floor};
use crate::storage::device::sim::Media;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::page_coverage::{Coverage, page_of};
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::UNIT_LEN;
use crate::storage::recovery::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use crate::storage::recovery::{LoadRefusal, session_at};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{arena_with, block_write, read_back};
use crate::storage::warm_sim::{
    SuffixRecord, TenureA, block_unit, invalidation_of, layout, object_key, predecessor_session,
    removal_of, shard_store, storage, tenure_a_with, tenure_replacing, warm_device,
};
use crate::storage::{IO_UNIT, MetadataOutcome, ReadStatus};

/// The objects the outgoing tenure publishes and captures.
const COUNT: u8 = 12;
/// The object whose INVALIDATE the outgoing side acknowledged.
const NAMED: u8 = 7;
/// An object the outgoing tenure evicted, whose REMOVE is durable and certified.
const EVICTED: u8 = 2;

/// Object `n`'s bytes: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

/// A condition of the loading tenure's rule. The load passes over a saturated page where all hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Condition {
    /// The page value that the loading tenure's fence replaced carries the session of the named
    /// checkpoint: the tenure that fenced the page last is the one whose capture the record names.
    Fence,
    /// The chain holds no suffix of another session than the named checkpoint's.
    Own,
    /// The chain holds nothing, or one suffix whose reserved end stands at its certified end.
    Closed,
}

impl Condition {
    const ALL: [Self; 3] = [Self::Fence, Self::Own, Self::Closed];

    /// Every condition but `self`: the wrong form that a control of `self` names.
    fn taken_out(self) -> Vec<Self> {
        (Self::ALL.into_iter())
            .filter(|kept| *kept != self)
            .collect()
    }
}

/// A demand of the closing certify on the outgoing tenure's log. The certify closes the suffix where both
/// hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Demand {
    /// The certify closes the suffix at the log's head. Without the demand it closes the suffix at the
    /// certified end that the record holds, wherever the head stands.
    SettledHead,
    /// The open block holds no record and no sealed block waits for its write.
    EmptyOpenBlock,
}

impl Demand {
    const ALL: [Self; 2] = [Self::SettledHead, Self::EmptyOpenBlock];
}

/// This tree's load: it passes over no page.
const MAIN: Option<&[Condition]> = None;
/// The rule the cases hold.
const RULE: Option<&[Condition]> = Some(&Condition::ALL);

/// What the outgoing tenure's log reads behind the records of a [`Journal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// The LSN of the open block.
    head: u64,
    /// A record is not yet durable: one in the open block, or a sealed block that waits for its write.
    pending: bool,
    /// The log's answer to the first record for the open block that it refused.
    refused: Option<SuffixRefusal>,
}

/// The chain that the closing certify of the owner of `read` leaves where `demands` hold of `log`, or `None`
/// where it closes nothing: the chain's last suffix is not the owner's, or a demand fails. The own suffix
/// is certified and ends at the log's head, and leaves the chain where that empties it.
fn closed(demands: &[Demand], read: &ShardRecord, log: Reading) -> Option<Ancestry> {
    let own = session_of(read.generation.get() as u32, read.attempts * 2);
    let (last, earlier) = read.ancestry.as_slice().split_last()?;
    if last.session != own {
        return None;
    }
    let end = match demands.contains(&Demand::SettledHead) {
        true => log.head,
        false => last.certified,
    };
    let settled = !(demands.contains(&Demand::EmptyOpenBlock) && log.pending);
    if !settled || end < last.certified || end > last.end {
        return None;
    }
    let kept = (end > last.start).then_some(Suffix {
        certified: end,
        end,
        ..*last
    });
    let chain: Vec<Suffix> = earlier.iter().copied().chain(kept).collect();
    Ancestry::new(&chain)
}

/// The record that the closing certify of the owner of `read` leaves under `demands`: `read` with the chain
/// of [`closed`], or `read` where the certify closes nothing.
fn closing(demands: &[Demand], read: &ShardRecord, log: Reading) -> ShardRecord {
    match closed(demands, read, log) {
        Some(ancestry) => ShardRecord { ancestry, ..*read },
        None => *read,
    }
}

/// This tree's handing write over `read`, to the standby that the record names.
fn handed(read: &ShardRecord) -> ShardRecord {
    transferred(read, (read.shard, Target::of(read)), c_host())
        .expect("the record admits the transfer")
}

/// Whether the loading tenure passes over a saturated page under `conditions`: `record` is the record that
/// its bump succeeded and `met` the page value that its fence replaced.
fn passes_over(conditions: &[Condition], record: &ShardRecord, met: &CoveragePage) -> bool {
    let Some(named) = record.checkpoint else {
        return false;
    };
    let chain = record.ancestry.as_slice();
    let holds = |condition: &Condition| match condition {
        Condition::Fence => met.fence == named.session,
        Condition::Own => chain.iter().all(|suffix| suffix.session == named.session),
        Condition::Closed => match chain {
            [] => true,
            [one] => one.end == one.certified,
            _ => false,
        },
    };
    met.saturated && conditions.iter().all(holds)
}

/// The records of one tenure's log, by what became of each.
#[derive(Default)]
struct Journal<'r> {
    /// Each sealed as one block that landed on the media; the store then certified the suffix to their end.
    certified: &'r [SuffixRecord],
    /// Each sealed as one block that landed behind that certify.
    landed: &'r [SuffixRecord],
    /// Each sealed as one block whose write never lands.
    unwritten: &'r [SuffixRecord],
    /// Offered to the open block, where each that the log admits stays.
    open: &'r [SuffixRecord],
}

/// The outgoing tenure: its media, its store and the objects that lie on the page of [`NAMED`]'s key.
struct Outgoing {
    a: TenureA,
    records: Shared,
    /// The page of [`NAMED`]'s key.
    page: u16,
    /// The objects whose key lies on `page`, in order.
    on_page: Vec<u8>,
}

/// A tenure of session `(3, 8)` that published and captured [`COUNT`] objects: the record names it owner at
/// `E = 4` with its own checkpoint at cut 0, no suffix and the handoff's target as standby.
fn outgoing() -> Outgoing {
    outgoing_of(tenure_a_with(COUNT, content))
}

/// [`outgoing`] over what the tenure `a` left.
fn outgoing_of(a: TenureA) -> Outgoing {
    let records = shard_store(a.named, false);
    let pages = shard_now(&records).pages;
    let page = page_of(&object_key(NAMED), pages);
    let on_page: Vec<u8> = (1..=COUNT)
        .filter(|n| page_of(&object_key(*n), pages) == page)
        .collect();
    let from = Outgoing {
        a,
        records,
        page,
        on_page,
    };
    assert_ne!(
        from.spared(),
        0,
        "premise: an object beside two lies on the page"
    );
    from
}

impl Outgoing {
    /// An object on the saturated page that no INVALIDATE named and no REMOVE names, or 0 for none.
    fn spared(&self) -> u8 {
        let spared = |n: &u8| ![NAMED, EVICTED].contains(n);
        self.on_page.iter().copied().find(spared).unwrap_or(0)
    }

    /// The record the store holds.
    fn stored(&self) -> ShardRecord {
        shard_now(&self.records)
    }

    /// The owner restarts: its bump raises `E` by one and keeps every other field.
    fn restart(&self) {
        let mut owner = client(&self.records);
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        owner.bump(&read).expect("the restart's bump");
    }

    /// The suffix record of object `n`'s removal: an eviction's, or an INVALIDATE's for [`NAMED`].
    fn removal(&self, n: u8) -> SuffixRecord {
        let key = object_key(n);
        let entry = (self.a.entries.iter())
            .find(|entry| entry.key == key)
            .expect("the tenure captured the object");
        match n {
            NAMED => invalidation_of(entry),
            _ => removal_of(entry),
        }
    }

    /// Commits the page of [`NAMED`]'s key saturated under the fence `fence`.
    fn saturate(&self, fence: u64) {
        let mut client = client(&self.records);
        let read = client
            .read::<CoveragePage>(Key::Page(shard(), self.page))
            .unwrap();
        let value = CoveragePage {
            fence,
            saturated: true,
            entries: Vec::new(),
            ..read.value().clone()
        };
        client.replace(&read, value).unwrap();
    }

    /// The owner that the record names reserves the blocks `0..end` and opens its log, and the records of
    /// `journal` go into it in the order of [`Journal`]'s fields. Returns what the log reads behind them.
    fn journal(&self, end: u64, journal: Journal<'_>) -> Reading {
        let mut client = client(&self.records);
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let record = *read.value();
        let session = session_of(record.generation.get() as u32, record.attempts * 2);
        let mut possible = PossiblyNamed::new((shard(), session), layout(), record.checkpoint);
        let own = Target::of(&record);
        let suffix = Suffix {
            session,
            start: 0,
            certified: 0,
            end,
        };
        let reserved = reserve_unbound(&mut client, &mut possible, (&read, own), suffix)
            .expect("the store records the suffix");
        let floor = settled_floor(&possible, reserved.value()).expect("a settled set");
        let limits = SuffixLimits {
            flush_ns: 1,
            queue_blocks: 8,
            oldest_ns: 1 << 40,
            uncertified: 1 << 40,
            rest_ns: 50_000_000,
        };
        let mut log = SuffixLog::default();
        log.seals(block_write());
        assert!(log.open(
            (Crc32c::detect(), shard()),
            (limits, &layout()),
            suffix,
            floor
        ));
        let lands = |log: &mut SuffixLog, record: &SuffixRecord| {
            log.append(0, record).expect("the log admits the record");
            log.seal_cut();
            let mut unit = [0; UNIT_LEN];
            let lsn = log.take(&mut unit).expect("the sealed block");
            let at = block_unit(lsn) as usize * IO_UNIT;
            self.a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&unit);
            log.written(lsn);
        };
        for record in journal.certified {
            lands(&mut log, record);
        }
        if !journal.certified.is_empty() {
            certify(&mut client, &mut possible, (&reserved, own), log.durable())
                .expect("the store certifies the durable end");
            log.certified(log.durable());
        }
        for record in journal.landed {
            lands(&mut log, record);
        }
        for record in journal.unwritten {
            log.append(0, record).expect("the log admits the record");
            log.seal_cut();
        }
        let refused = (journal.open.iter()).find_map(|record| log.append(0, record).err());
        Reading {
            head: log.head(),
            pending: !log.idle(),
            refused,
        }
    }
}

/// What one load showed.
#[derive(Debug, PartialEq, Eq)]
struct Loaded {
    /// Whether the rule passed over the saturated page.
    passed: bool,
    /// How the warm load ended.
    outcome: MetadataOutcome,
    /// The objects whose key a lookup at `Live` found, each with whether its bytes read back exactly.
    served: Vec<(u8, bool)>,
    /// The objects whose lookup at `Live` answered `Missing`.
    missing: Vec<u8>,
    /// Lookups that ended another way.
    other: usize,
}

/// The load of the tenure that bumps `record`, under `rule`: a warm load over a copy of the outgoing
/// tenure's media and under the fenced coverage of the page values the store holds, the ones that the
/// loading tenure's fence replaces, with an empty page in the saturated one's place where `rule` passes over
/// it. Returns how the load ended and a lookup of every object at `Live`.
fn recovered(from: &Outgoing, record: &ShardRecord, rule: Option<&[Condition]>) -> Loaded {
    recovered_as(from, record, rule, &content)
}

/// [`recovered`] that holds the bytes of object `n` to `bytes(n)`.
fn recovered_as(
    from: &Outgoing,
    record: &ShardRecord,
    rule: Option<&[Condition]>,
    bytes: &dyn Fn(u8) -> Vec<u8>,
) -> Loaded {
    assert_eq!(
        ShardRecord::decode(&record.encode()),
        Ok(*record),
        "premise: the codec admits the record"
    );
    let mut client = client(&from.records);
    let mut pages: Vec<CoveragePage> = (0..record.pages.get())
        .map(|page| {
            let read = client.read::<CoveragePage>(Key::Page(shard(), page));
            read.unwrap().value().clone()
        })
        .collect();
    let met = &mut pages[usize::from(from.page)];
    let passed = rule.is_some_and(|conditions| passes_over(conditions, record, met));
    met.saturated &= !passed;
    let media: Media = Rc::new(RefCell::new(from.a.media.borrow().clone()));
    let coverage = Coverage::of_pages(record.pages, &pages);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let source = (record, layout(), session_at(3, record.attempts));
    let mut dev = warm_device(&storage, &buffers, &media, source, None, Some(&coverage))
        .expect("the record names a checkpoint and the attach holds");
    let outcome = dev.volume.metadata_outcome();
    let (mut served, mut missing, mut other) = (Vec::new(), Vec::new(), 0);
    if outcome == MetadataOutcome::Open {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=COUNT {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
                    let exact =
                        delivered.status == ReadStatus::Complete && delivered.bytes == bytes(n);
                    served.push((n, exact));
                }
                Err(LookupError::Missing) => missing.push(n),
                Err(_) => other += 1,
            }
        }
    }
    Loaded {
        passed,
        outcome,
        served,
        missing,
        other,
    }
}

/// A load that ended open with the objects of `left_out` missing and every other object served exactly.
fn open_without(passed: bool, left_out: &[u8]) -> Loaded {
    let mut missing = left_out.to_vec();
    missing.sort_unstable();
    Loaded {
        passed,
        outcome: MetadataOutcome::Open,
        served: (1..=COUNT)
            .filter(|n| !left_out.contains(n))
            .map(|n| (n, true))
            .collect(),
        missing,
        other: 0,
    }
}

/// The objects a load leaves out where it passes over no page: every object of the saturated page and each
/// object of `removed`.
fn page_and(from: &Outgoing, removed: &[u8]) -> Vec<u8> {
    let mut out = from.on_page.clone();
    out.extend(removed.iter().filter(|n| !from.on_page.contains(n)));
    out
}

/// The session of the record's generation at the attempt `attempts`.
fn session(attempts: u32) -> u64 {
    session_of(3, attempts * 2)
}

/// Whether `loaded` served [`NAMED`], the object whose INVALIDATE was acknowledged, with its bytes.
fn revived(loaded: &Loaded) -> bool {
    loaded.served.contains(&(NAMED, true))
}

/// Holds a control: under the rule the load passes over nothing and leaves out the page and `removed`, and
/// under the rule less `condition` it passes over the page and serves [`NAMED`] again.
fn assert_control(from: &Outgoing, record: &ShardRecord, removed: &[u8], condition: Condition) {
    assert_eq!(
        recovered(from, record, RULE),
        open_without(false, &page_and(from, removed)),
        "the rule restored over a record it has to refuse"
    );
    let wrong = recovered(from, record, Some(&condition.taken_out()));
    assert!(
        wrong.passed && revived(&wrong),
        "the history is no control of {condition:?}: {wrong:?}"
    );
}

/// The handoff that the gain stands on. The outgoing tenure's page is saturated under its own fence, the
/// REMOVE of [`EVICTED`] and the REMOVE of [`NAMED`]'s INVALIDATE are durable and certified, one reserved
/// block stands unused above them and the log is settled. The closing certify lowers the reserved end to
/// the head, and this tree's handing write keeps that chain. Returns the tenure, the record its certify
/// left and the record the target bumps.
fn closed_handoff() -> (Outgoing, ShardRecord, ShardRecord) {
    let from = outgoing();
    from.saturate(session(4));
    let removals = [from.removal(EVICTED), from.removal(NAMED)];
    let log = from.journal(
        3,
        Journal {
            certified: &removals,
            ..Journal::default()
        },
    );
    let settled = Reading {
        head: 2,
        pending: false,
        refused: None,
    };
    assert_eq!(log, settled);
    let read = from.stored();
    let closed = closing(&Demand::ALL, &read, log);
    let own = Suffix {
        session: session(4),
        start: 0,
        certified: 2,
        end: 2,
    };
    assert_eq!(
        (read.ancestry.as_slice()[0].end, closed.ancestry.as_slice()),
        (3, &[own][..])
    );
    let record = handed(&closed);
    assert_eq!(record.ancestry, closed.ancestry);
    (from, closed, record)
}

/// This tree's load behind that handoff leaves out every object of the saturated page, the one that no
/// INVALIDATE named among them: the loss. The closed record is one that this tree's codec admits and this
/// tree's load replays.
#[test]
fn this_tree_s_load_leaves_out_every_object_of_a_saturated_page_behind_a_handoff() {
    let (from, _, record) = closed_handoff();
    let loaded = recovered(&from, &record, MAIN);
    assert_eq!(
        loaded,
        open_without(false, &page_and(&from, &[EVICTED, NAMED]))
    );
    assert!(loaded.missing.contains(&from.spared()));
}

/// The gain. Behind the closed suffix the rule passes over the saturated page: the object that no
/// INVALIDATE named is served with its bytes, and the object whose INVALIDATE was acknowledged stays out
/// by its replayed REMOVE, as the evicted one does. A rule that restores nothing serves no object of the
/// page, as the case above shows of this tree's load.
#[test]
fn an_object_of_a_saturated_page_that_no_invalidate_named_is_served_behind_a_closed_suffix() {
    let (from, _, record) = closed_handoff();
    let loaded = recovered(&from, &record, RULE);
    assert_eq!(loaded, open_without(true, &[EVICTED, NAMED]));
    assert!(
        loaded.served.contains(&(from.spared(), true)),
        "the object no INVALIDATE named is not served: {loaded:?}"
    );
}

/// An entry of the tenure before. The tenure of `E = 4` captured the checkpoint and acknowledged the
/// INVALIDATE; its REMOVE was lost with its unflushed tail. The tenure of `E = 5` fenced the page, left the
/// entry out by the coverage alone, journaled nothing and hands off under a record that still names the
/// earlier capture and holds no suffix. The control of [`Condition::Fence`].
#[test]
fn an_entry_that_the_tenure_before_invalidated_stays_out_where_the_record_names_its_capture() {
    let from = outgoing();
    from.restart();
    from.saturate(session(5));
    let record = handed(&from.stored());
    assert_eq!(record.ancestry.as_slice(), []);
    assert_control(&from, &record, &[], Condition::Fence);
}

/// A REMOVE that no device holds. The outgoing tenure answers the INVALIDATE from its saturated page behind
/// the removal of the resident, and the REMOVE goes into a block at the certified end whose write never
/// lands. The handing write is this tree's, which reads no log. A block that was never written reads as
/// one that was never used, so the replay meets no damage; the record shows the reserved end above the
/// certified one. The control of [`Condition::Closed`].
#[test]
fn a_removal_that_no_device_holds_stays_out_where_the_reserved_end_stands_above_the_certified_end()
{
    let from = outgoing();
    from.saturate(session(4));
    let removal = [from.removal(NAMED)];
    from.journal(
        1,
        Journal {
            unwritten: &removal,
            ..Journal::default()
        },
    );
    let record = handed(&from.stored());
    let own = record.ancestry.as_slice()[0];
    assert_eq!((own.certified, own.end), (0, 1));
    assert_control(&from, &record, &[], Condition::Closed);
}

/// The block that is still open. The log's head stands at the certified end, and the REMOVE of the
/// INVALIDATE stands in the open block, which the head does not count. The certify that asks for an empty
/// open block closes nothing and the load leaves the page out. The certify that asks for the head alone
/// lowers the reserved end to it, and the loading tenure, which is told to read no further, passes over
/// the page and serves the invalidated object. The control of [`Demand::EmptyOpenBlock`].
#[test]
fn a_removal_in_the_open_block_stays_out_where_the_closing_certify_asks_for_an_empty_one() {
    let from = outgoing();
    from.saturate(session(4));
    let (evicted, removal) = ([from.removal(EVICTED)], [from.removal(NAMED)]);
    let log = from.journal(
        2,
        Journal {
            certified: &evicted,
            open: &removal,
            ..Journal::default()
        },
    );
    let at_the_certified_end = Reading {
        head: 1,
        pending: true,
        refused: None,
    };
    assert_eq!(log, at_the_certified_end);
    let read = from.stored();
    let record = handed(&closing(&Demand::ALL, &read, log));
    assert_eq!(record.ancestry, read.ancestry, "the certify closed nothing");
    assert_eq!(
        recovered(&from, &record, RULE),
        open_without(false, &page_and(&from, &[EVICTED]))
    );
    let wrong = handed(&closing(&[Demand::SettledHead], &read, log));
    assert_ne!(wrong.ancestry, read.ancestry, "the wrong certify closes");
    let loaded = recovered(&from, &wrong, RULE);
    assert!(
        loaded.passed && revived(&loaded),
        "the history is no control of the empty open block: {loaded:?}"
    );
}

/// A REMOVE above the certified end. Its block landed behind the last certify, so the log is settled with
/// its head above the certified end that the record holds. The certify that closes at the head certifies
/// the block, and the load replays the REMOVE and serves the object that no INVALIDATE named. The certify
/// that closes at the record's certified end lowers the reserved end below the REMOVE: the loading tenure
/// reads no further, passes over the page and serves the invalidated object. The control of
/// [`Demand::SettledHead`].
#[test]
fn a_removal_above_the_certified_end_stays_out_where_the_closing_certify_closes_at_the_head() {
    let from = outgoing();
    from.saturate(session(4));
    let (evicted, removal) = ([from.removal(EVICTED)], [from.removal(NAMED)]);
    let log = from.journal(
        3,
        Journal {
            certified: &evicted,
            landed: &removal,
            ..Journal::default()
        },
    );
    let above_the_certified_end = Reading {
        head: 2,
        pending: false,
        refused: None,
    };
    assert_eq!(log, above_the_certified_end);
    let read = from.stored();
    assert_eq!(read.ancestry.as_slice()[0].certified, 1);
    let record = handed(&closing(&Demand::ALL, &read, log));
    let loaded = recovered(&from, &record, RULE);
    assert_eq!(loaded, open_without(true, &[EVICTED, NAMED]));
    let wrong = handed(&closing(&[Demand::EmptyOpenBlock], &read, log));
    assert_eq!(wrong.ancestry.as_slice()[0].end, 1);
    let loaded = recovered(&from, &wrong, RULE);
    assert!(
        loaded.passed && revived(&loaded),
        "the history is no control of the settled head: {loaded:?}"
    );
}

/// A certified block that the media lost. Under a closed suffix every block lies below the certified end,
/// so a block that does not read is damage and never the unflushed tail: the load is refused and installs
/// nothing, under the rule as on this tree. The rule needs no condition on the replay.
#[test]
fn a_lost_block_of_a_closed_suffix_ends_the_load_with_nothing_installed() {
    let (from, _, record) = closed_handoff();
    let at = block_unit(1) as usize * IO_UNIT;
    from.a.media.borrow_mut()[at..at + IO_UNIT].fill(0x5a);
    for (rule, passed) in [(MAIN, false), (RULE, true)] {
        let refused = Loaded {
            passed,
            outcome: MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
            served: Vec::new(),
            missing: Vec::new(),
            other: 0,
        };
        assert_eq!(recovered(&from, &record, rule), refused);
    }
}

/// A tenure behind the loading one. The target of the closed handoff fenced the page and stopped; the
/// tenure that loads next finds the same closed chain and the target's fence on the page, and passes over
/// nothing: the record does not say what the target answered.
#[test]
fn a_tenure_behind_the_target_finds_the_target_s_fence_and_restores_nothing() {
    let (from, _, handed) = closed_handoff();
    from.saturate(session(6));
    let record = ShardRecord {
        attempts: handed.attempts + 1,
        ..handed
    };
    assert_eq!(
        recovered(&from, &record, RULE),
        open_without(false, &page_and(&from, &[EVICTED, NAMED]))
    );
}

/// An owner lost at equal ends. An ordinary certify reached the reserved end, and the log refuses the next
/// record until the store records an extension, so no REMOVE stands outside the certified suffix: the
/// INVALIDATE that would remove a resident is not answered. The host is lost there and the standby takes
/// the shard over by this tree's write, which keeps the chain. The rule passes over the page, and the
/// object whose INVALIDATE was acknowledged earlier stays out by its replayed REMOVE.
#[test]
fn an_owner_lost_where_its_certify_reached_the_reserved_end_left_no_removal_outside() {
    let from = outgoing();
    from.saturate(session(4));
    let removals = [from.removal(EVICTED), from.removal(NAMED)];
    let next = [from.removal(from.spared())];
    let log = from.journal(
        2,
        Journal {
            certified: &removals,
            open: &next,
            ..Journal::default()
        },
    );
    let full = Reading {
        head: 2,
        pending: false,
        refused: Some(SuffixRefusal::Reserved),
    };
    assert_eq!(log, full);
    let read = from.stored();
    let record = taken_over(&read, Target::of(&read), c_host()).unwrap();
    assert_eq!(record.ancestry, read.ancestry);
    assert_eq!(
        recovered(&from, &record, RULE),
        open_without(true, &[EVICTED, NAMED])
    );
}

/// No write of this tree lowers a reserved end, so equal ends on a record of this tree come from a certify
/// that reached the end. The successor rule refuses the closed chain as the next value of the record that
/// the closing certify read; the bump, the takeover and the transfer keep the chain they read. The codec
/// admits the closed record, which [`recovered`] holds of every record it loads.
#[test]
fn no_write_of_this_tree_lowers_a_reserved_end() {
    let (from, closed, _) = closed_handoff();
    let read = from.stored();
    assert_eq!(closed.succeeds(&read), Err(SuccessorRule::Ancestry));
    let own = Target::of(&read);
    let kept = [
        bumped(&read).unwrap().ancestry,
        taken_over(&read, own, c_host()).unwrap().ancestry,
        handed(&read).ancestry,
    ];
    assert_eq!(kept, [read.ancestry; 3]);
}

/// The bytes of the later version that a history puts under [`NAMED`]'s key.
fn renewed() -> Vec<u8> {
    [&object_key(NAMED)[..4], &[0xa7; 40][..]].concat()
}

/// A suffix of another tenure above the cut. The tenure of `E = 4` captured the checkpoint and fenced the
/// page. The chain's one suffix is of `E = 5`, its reserved end at its certified end, and it holds the
/// REPLACE that put a later version under [`NAMED`]'s key; the INVALIDATE of that version was acknowledged
/// and its REMOVE is in no block. No exit leaves such a record, and the codec admits it. The control of
/// [`Condition::Own`]: less the condition the load passes over the page and the key serves the later
/// version's bytes.
#[test]
fn a_version_that_another_tenure_s_suffix_inserts_stays_out_where_the_suffix_is_not_the_capture_s()
{
    let replaced = Some((NAMED, renewed()));
    let (a, replace) = tenure_replacing(predecessor_session(), COUNT, content, replaced);
    let from = outgoing_of(a);
    from.saturate(session(4));
    from.restart();
    let replace = [replace.expect("the replacement's record")];
    from.journal(
        1,
        Journal {
            certified: &replace,
            ..Journal::default()
        },
    );
    let record = handed(&from.stored());
    let other = Suffix {
        session: session(5),
        start: 0,
        certified: 1,
        end: 1,
    };
    assert_eq!(record.ancestry.as_slice(), [other]);
    assert_eq!(
        recovered(&from, &record, RULE),
        open_without(false, &page_and(&from, &[]))
    );
    let later = |n: u8| match n {
        NAMED => renewed(),
        _ => content(n),
    };
    let wrong = recovered_as(&from, &record, Some(&Condition::Own.taken_out()), &later);
    assert!(
        wrong.passed && revived(&wrong),
        "the history is no control of {:?}: {wrong:?}",
        Condition::Own
    );
}
