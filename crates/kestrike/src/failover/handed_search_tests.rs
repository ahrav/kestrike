//! A search over the handing write, the journal and the load behind it: every order of the events that the argument of
//! [`handed`](crate::storage::handed) leaves free, under the production functions that decide what the record, the
//! digest and the load hold.
//!
//! One coverage page holds the objects X and Y and is one INVALIDATE short of its limit, so the first INVALIDATE that
//! writes it saturates it. At the root a tenure serves X from the checkpoint that the record names, and Y can be
//! filled. The events:
//!
//! - `Fill` and `Invalidate` change the members and append the journal record, and an INVALIDATE of a tenure that
//!   knows the page saturated is acknowledged at once. `PageWrite` commits the page; its reply, where the tenure
//!   reads it, acknowledges each INVALIDATE that waits. `Publish` names a checkpoint of the members.
//! - `Take` is an INVALIDATE of X whose removal waits for the journal's open, in a tenure that has appended no record.
//!   An `Invalidate` of X behind it is its removal. The stop drops one that still waits, with no answer, and then no walk
//!   begins.
//! - `Lose` takes any one record out of the journal, whoever appended it: the record never landed, whatever the
//!   outgoing owner certified. Only a load reads the journal, so the loss stands between a start and its load.
//! - `Stop`, `Walk` and `Hand` are the planned exit: the stop of mutations, the digest over the members, and the
//!   transfer write, which commits or stays parked. A hand with no walk is that of an exit whose walk passed its limit.
//!   `Land` applies a parked transfer, whose condition fails behind any other write of the record.
//! - `Crash` ends the tenure at any point. `Start` and `TakeOver` begin the next one, `Load` reads
//!   the named checkpoint and what is left of the journal. `Designate` names a standby where no tenure serves: only a
//!   hand, a takeover and a parked transfer meet it.
//!
//! Three monitors judge every world:
//!
//! 1. [`NO_INVALIDATED_MEMBER`]: no tenure that finished its load holds an object whose INVALIDATE was acknowledged.
//! 2. [`HANDED_MEMBERS_SERVED`]: the load of the first tenure behind a hand with a digest, over a journal that lost no
//!    record, holds exactly the members that the outgoing tenure held.
//! 3. [`NO_DROPPED_MEMBER`]: the load of the first tenure behind a hand holds no object of the saturated page whose
//!    INVALIDATE the outgoing tenure's stop dropped.
//!
//! [`Rule`] is what the load takes as the evidence that it may keep the members of the saturated page, and [`Plant`] is
//! a step of the exit or of the next start done wrong. Each rule but the product's and each plant breaks a monitor
//! along the path that its case states.
//!
//! The bound: [`STARTS`] starts behind the root's tenure, and [`RECORDS`] journal records behind the named cut, with
//! which a tenure changes its members no more.
//!
//! Outside the search: the order within one load, the fence rounds, a page that keeps intervals, expiry and eviction,
//! a flip to another volume, and a tenure that serves beside another one, which the fencing searches judge.

use std::collections::BTreeSet;
use std::num::NonZeroU16;

use super::flip::{bumped, designated, taken_over, transferred};
use super::records::{CoveragePage, Handed, Host, NamedCheckpoint, Record, ShardRecord};
use super::retire::Target;
use super::search::{End, Model, Seen, Totals, Verdict, control, replay, search};
use crate::storage::CacheVersion;
use crate::storage::handed::Saturated;
use crate::storage::page_coverage::Coverage;
use crate::storage::record::RecordIdentity;
use crate::storage::store_tests::{OWNER, SPARE, record};

const NO_INVALIDATED_MEMBER: &str = "NoInvalidatedMember";
const HANDED_MEMBERS_SERVED: &str = "HandedMembersServed";
const NO_DROPPED_MEMBER: &str = "NoDroppedMember";

/// A load kept an object of the saturated page while the INVALIDATE of the other stood acknowledged.
const KEPT_BESIDE_AN_INVALIDATED: &str = "kept-beside-an-invalidated";
/// A load kept the members of the saturated page over a checkpoint that an earlier tenure named.
const KEPT_OVER_AN_EARLIER_CUT: &str = "kept-over-an-earlier-cut";
/// A load with a digest at hand added up to another set and left the page's members out.
const LEFT_OUT_BY_DIFFERENCE: &str = "left-out-by-difference";
/// A load with no digest left members of the saturated page out.
const LEFT_OUT_WITH_NO_DIGEST: &str = "left-out-with-no-digest";
/// A later write of the record shut a parked transfer out.
const PARKED_HAND_SHUT_OUT: &str = "parked-hand-shut-out";
/// A load left an object of the saturated page out whose INVALIDATE the outgoing tenure's stop dropped.
const DROPPED_LEFT_OUT: &str = "dropped-left-out";

/// What a load takes as the evidence that it may keep the members of the saturated page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// The load adds up to the handed digest: the product's rule.
    Compared,
    /// A digest was handed over, whatever the load adds up to.
    Uncompared,
    /// The tenure before handed the shard over from a checkpoint and a journal of its own.
    OwnCut,
    /// The tenure before handed the shard over and no record that it appended was lost.
    OwnRecordsRead,
    /// The load leaves the page's members out behind every start.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    /// The next tenure's record keeps the digest that its start consumed.
    KeptBehindTheStart,
    /// The walk runs ahead of the stop of mutations, and the hand takes its digest whatever changed since.
    WalkedAheadOfTheStop,
    /// The walk begins although the stop dropped an INVALIDATE ahead of its removal.
    WalkedOverADropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Object {
    X,
    Y,
}

use Object::{X, Y};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Fill,
    Invalidate(Object),
    Take,
    PageWrite { replied: bool },
    Publish,
    Lose(usize),
    Stop,
    Walk,
    Hand { lands: bool },
    Land,
    Crash,
    Designate,
    Start,
    TakeOver,
    Load,
}

/// The most journal records behind the named cut.
const RECORDS: usize = 5;

/// The starts behind the root's tenure: of one that leaves an object out by the coverage alone and hands over, of the
/// one that takes over from it and of the one behind that.
const STARTS: u32 = 3;

const ALPHABET: [Action; 22] = [
    Action::Fill,
    Action::Invalidate(X),
    Action::Invalidate(Y),
    Action::Take,
    Action::PageWrite { replied: true },
    Action::PageWrite { replied: false },
    Action::Publish,
    Action::Lose(0),
    Action::Lose(1),
    Action::Lose(2),
    Action::Lose(3),
    Action::Lose(4),
    Action::Stop,
    Action::Walk,
    Action::Hand { lands: true },
    Action::Hand { lands: false },
    Action::Land,
    Action::Crash,
    Action::Designate,
    Action::Start,
    Action::TakeOver,
    Action::Load,
];

const KINDS: [&str; 15] = [
    "Fill",
    "Invalidate",
    "Take",
    "PageWrite",
    "Publish",
    "Lose",
    "Stop",
    "Walk",
    "Hand",
    "Land",
    "Crash",
    "Designate",
    "Start",
    "TakeOver",
    "Load",
];

/// A set of the two objects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Set(u8);

impl Set {
    const fn of(object: Object) -> Self {
        Self(1 << object as u8)
    }

    fn has(self, object: Object) -> bool {
        self.0 & Self::of(object).0 != 0
    }

    fn with(self, object: Object) -> Self {
        Self(self.0 | Self::of(object).0)
    }

    fn without(self, object: Object) -> Self {
        Self(self.0 & !Self::of(object).0)
    }

    fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    fn objects(self) -> impl Iterator<Item = Object> {
        [X, Y].into_iter().filter(move |&object| self.has(object))
    }
}

/// One journal record behind the named cut: an INSERT or a REMOVE of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    insert: bool,
    object: Object,
    /// Whether the last tenure that finished its load appended it.
    own: bool,
}

/// One hand of the shard, with the members that its digest is over where it carries one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Hand {
    held: Option<Set>,
    /// The objects whose INVALIDATE the stop dropped.
    dropped: Set,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Tenure {
    members: Set,
    /// The digest of the record that the start replaced, until the load.
    handed: Option<Handed>,
    /// The hand that this tenure is the first behind, until the load.
    behind: Option<Hand>,
    /// Whether the load meets a loss, and whether the tenure before appended a lost record.
    lost: bool,
    lost_own: bool,
    loaded: bool,
    stopped: bool,
    /// Whether the fence or an acknowledged write of this tenure shows the page saturated.
    knows: bool,
    /// The INVALIDATEs with a removal behind them and no acknowledged page write.
    waits: Set,
    /// The INVALIDATEs whose removal waits, and behind the stop those that it dropped.
    taken: Set,
    walked: Option<Handed>,
}

#[derive(Debug, Clone)]
struct World {
    record: ShardRecord,
    /// The transfer that the store has not applied.
    parked: Option<(ShardRecord, Hand)>,
    saturated: bool,
    /// The members of the checkpoint that the record names, and whether the last tenure that finished its load named it.
    cut: (Set, bool),
    journal: Vec<Row>,
    tenure: Option<Tenure>,
    acknowledged: Set,
    /// The hand that no start has followed yet.
    hand: Option<Hand>,
    starts: u32,
}

/// What a load held where the hand ahead of it states what it should hold, and the objects that it held of those that
/// the hand's stop dropped.
struct Event(Option<(Set, Set)>, Set);

/// Whether the record's owner is the root's, whether it names a standby, and its digest.
type Stands = (bool, bool, Option<Handed>);

fn stands(record: &ShardRecord) -> Stands {
    (
        record.owner == host(false),
        record.standby.is_some(),
        record.handed,
    )
}

struct Handing {
    rule: Rule,
    plant: Option<Plant>,
    /// Whether `Take` is enabled. A control of [`NO_INVALIDATED_MEMBER`] that would also break [`NO_DROPPED_MEMBER`], on a
    /// shorter path, searches without it.
    takes: bool,
}

const PAGES: NonZeroU16 = NonZeroU16::MIN;

fn digest(members: Set) -> Handed {
    let pages = Saturated::of([true]).expect("the one page is saturated");
    let sum = (members.objects()).fold(0u128, |sum, object| {
        sum.wrapping_add(pages.term(&member(object)))
    });
    pages.handed(sum)
}

fn member(object: Object) -> RecordIdentity {
    let slot = object as u64;
    RecordIdentity {
        key: [object as u8 + 1; 32],
        allocation: slot << 32 | 1,
        session: 3 << 32 | 2,
        version: 7,
    }
}

fn host(other: bool) -> Host {
    Host::new(if other { SPARE } else { OWNER }).expect("a host")
}

impl Handing {
    fn planted(&self, plant: Plant) -> bool {
        self.plant == Some(plant)
    }

    /// Writes `next` over the record: the write's condition shuts a parked transfer out.
    fn write(&self, world: &mut World, next: ShardRecord, seen: &mut Seen) {
        if world.parked.take().is_some() {
            seen.witness(PARKED_HAND_SHUT_OUT);
        }
        world.record = next;
    }

    fn start(&self, world: &mut World, next: ShardRecord, seen: &mut Seen) {
        let handed = world.record.handed;
        let kept = handed.filter(|_| self.planted(Plant::KeptBehindTheStart));
        let next = ShardRecord {
            handed: kept.or(next.handed),
            ..next
        };
        self.write(world, next, seen);
        world.starts += 1;
        world.tenure = Some(Tenure {
            handed,
            behind: world.hand.take(),
            knows: world.saturated,
            ..Tenure::default()
        });
    }

    /// The members that the tenure's load restores.
    fn load(&self, world: &World, tenure: &Tenure, seen: &mut Seen) -> Set {
        let (cut, own_cut) = world.cut;
        let entries = (world.journal.iter()).fold(cut, |members, row| match row.insert {
            true => members.with(row.object),
            false => members.without(row.object),
        });
        let behind_a_hand = tenure.behind.is_some();
        let keeps = match self.rule {
            Rule::Compared => tenure.handed == Some(digest(entries)),
            Rule::Uncompared => tenure.handed.is_some(),
            Rule::OwnCut => behind_a_hand && own_cut && world.journal.iter().all(|row| row.own),
            Rule::OwnRecordsRead => behind_a_hand && !tenure.lost_own,
            Rule::Never => false,
        };
        let page = CoveragePage {
            saturated: world.saturated,
            ..CoveragePage::default()
        };
        let coverage = Coverage::of_pages(PAGES, &[page]);
        let members = (entries.objects())
            .filter(|&object| {
                let member = member(object);
                !coverage.omits(&member.key, CacheVersion(member.version), keeps)
            })
            .fold(Set::default(), Set::with);
        if world.saturated && members != Set::default() {
            if world.acknowledged != Set::default() {
                seen.witness(KEPT_BESIDE_AN_INVALIDATED);
            }
            if !own_cut {
                seen.witness(KEPT_OVER_AN_EARLIER_CUT);
            }
        }
        if members != entries {
            seen.witness(match tenure.handed {
                Some(_) => LEFT_OUT_BY_DIFFERENCE,
                None => LEFT_OUT_WITH_NO_DIGEST,
            });
        }
        members
    }
}

impl World {
    fn append(&mut self, insert: bool, object: Object) {
        self.journal.push(Row {
            insert,
            object,
            own: true,
        });
    }

    /// The store applies the parked transfer.
    fn land(&mut self) {
        let (record, hand) = self.parked.take().expect("a parked transfer");
        (self.record, self.hand) = (record, Some(hand));
    }
}

impl Model for Handing {
    type World = World;
    type Action = Action;
    type Event = Event;
    /// The record stands in it by its owner, its standby and its digest: a step reads `E` of the record it just read
    /// alone, and no path here comes near the last attempt.
    type Canon = (
        (Stands, Option<(Stands, Hand)>, Option<Hand>, u32),
        (bool, (Set, bool), Vec<Row>),
        (Option<Tenure>, Set),
    );

    fn root(&self) -> World {
        let record = ShardRecord {
            attempts: 1,
            checkpoint: Some(NamedCheckpoint {
                slot: 0,
                session: 3 << 32 | 2,
                capture: 1,
                units: 2,
            }),
            standby: Some(host(true)),
            ..record()
        };
        let cut = Set::of(X);
        World {
            record,
            parked: None,
            saturated: false,
            cut: (cut, true),
            journal: Vec::new(),
            tenure: Some(Tenure {
                members: cut,
                loaded: true,
                ..Tenure::default()
            }),
            acknowledged: Set::default(),
            hand: None,
            starts: 0,
        }
    }

    fn alphabet(&self) -> &[Action] {
        &ALPHABET
    }

    fn enabled(&self, world: &World, action: Action) -> bool {
        let tenure = world.tenure.as_ref();
        let serves = tenure.filter(|tenure| tenure.loaded && !tenure.stopped);
        let changes = serves.filter(|_| world.journal.len() < RECORDS);
        let starts = tenure.is_none() && world.starts < STARTS;
        match action {
            Action::Fill => changes.is_some_and(|tenure| {
                let admits = !tenure.knows && tenure.waits == Set::default();
                admits && !tenure.members.has(Y)
            }),
            Action::Invalidate(object) => changes
                .is_some_and(|tenure| !world.acknowledged.has(object) && !tenure.waits.has(object)),
            Action::Take => changes.is_some_and(|tenure| {
                let unopened = !world.journal.iter().any(|row| row.own);
                self.takes && unopened && tenure.members.has(X) && !tenure.taken.has(X)
            }),
            Action::PageWrite { .. } => serves.is_some_and(|tenure| tenure.waits != Set::default()),
            Action::Publish => serves.is_some() && !world.journal.is_empty(),
            Action::Lose(at) => {
                at < world.journal.len() && tenure.is_some_and(|tenure| !tenure.loaded)
            }
            Action::Stop => serves.is_some(),
            Action::Walk => {
                let ahead = self.planted(Plant::WalkedAheadOfTheStop);
                let walks = tenure.filter(|tenure| tenure.stopped || ahead && tenure.loaded);
                let over = self.planted(Plant::WalkedOverADropped);
                walks.is_some_and(|tenure| {
                    let removed = !tenure.stopped || tenure.taken == Set::default();
                    tenure.knows && tenure.walked.is_none() && (removed || over)
                })
            }
            Action::Hand { .. } => {
                tenure.is_some_and(|tenure| tenure.stopped) && world.record.standby.is_some()
            }
            Action::Land => world.parked.is_some(),
            Action::Crash => tenure.is_some(),
            Action::Designate => {
                world.record.standby.is_none() && tenure.is_none_or(|tenure| tenure.stopped)
            }
            Action::Start => starts,
            Action::TakeOver => starts && world.record.standby.is_some(),
            Action::Load => tenure.is_some_and(|tenure| !tenure.loaded),
        }
    }

    fn kind(&self, action: Action) -> &'static str {
        match action {
            Action::Fill => "Fill",
            Action::Invalidate(_) => "Invalidate",
            Action::Take => "Take",
            Action::PageWrite { .. } => "PageWrite",
            Action::Publish => "Publish",
            Action::Lose(_) => "Lose",
            Action::Stop => "Stop",
            Action::Walk => "Walk",
            Action::Hand { .. } => "Hand",
            Action::Land => "Land",
            Action::Crash => "Crash",
            Action::Designate => "Designate",
            Action::Start => "Start",
            Action::TakeOver => "TakeOver",
            Action::Load => "Load",
        }
    }

    fn step(
        &self,
        world: &World,
        action: Action,
        seen: &mut Seen,
    ) -> Result<(World, Event), String> {
        let refused = |refusal| format!("{action:?}: {refusal:?}");
        let mut next = world.clone();
        let mut event = Event(None, Set::default());
        let (record, own) = (world.record, Target::of(&world.record));
        let mut tenure = next.tenure.take();
        if let Some(tenure) = tenure.as_mut() {
            match action {
                Action::Fill => {
                    tenure.members = tenure.members.with(Y);
                    next.append(true, Y);
                }
                Action::Invalidate(object) => {
                    tenure.taken = tenure.taken.without(object);
                    if tenure.members.has(object) {
                        tenure.members = tenure.members.without(object);
                        next.append(false, object);
                    }
                    match tenure.knows {
                        true => next.acknowledged = next.acknowledged.with(object),
                        false => tenure.waits = tenure.waits.with(object),
                    }
                }
                Action::Take => tenure.taken = tenure.taken.with(X),
                Action::PageWrite { replied } => {
                    next.saturated = true;
                    if replied {
                        tenure.knows = true;
                        next.acknowledged = next.acknowledged.or(std::mem::take(&mut tenure.waits));
                    }
                }
                Action::Publish => {
                    next.cut = (tenure.members, true);
                    next.journal.clear();
                }
                Action::Stop => (tenure.stopped, tenure.waits) = (true, Set::default()),
                Action::Walk => tenure.walked = Some(digest(tenure.members)),
                Action::Lose(at) => {
                    tenure.lost = true;
                    tenure.lost_own |= next.journal.remove(at).own;
                }
                Action::Load => {
                    let members = self.load(world, tenure, seen);
                    let held = tenure.behind.and_then(|hand| hand.held);
                    let dropped = tenure.behind.map_or(Set::default(), |hand| hand.dropped);
                    let covered = match world.saturated {
                        true => dropped,
                        false => Set::default(),
                    };
                    if covered != Set::default() && !members.meets(covered) {
                        seen.witness(DROPPED_LEFT_OUT);
                    }
                    event = Event(
                        held.filter(|_| !tenure.lost).map(|held| (held, members)),
                        (covered.objects())
                            .filter(|&object| members.has(object))
                            .fold(Set::default(), Set::with),
                    );
                    *tenure = Tenure {
                        members,
                        loaded: true,
                        knows: tenure.knows,
                        ..Tenure::default()
                    };
                    next.cut.1 = false;
                    next.journal.iter_mut().for_each(|row| row.own = false);
                }
                _ => {}
            }
        }
        match action {
            Action::Hand { lands } => {
                let tenure = tenure.take().expect("an enabled hand has a tenure");
                let target = record.standby.expect("an enabled hand names a standby");
                let handed = tenure.walked;
                let handed_over = transferred(&record, (record.shard, own), target, handed);
                let held = handed.map(|_| tenure.members);
                let hand = Hand {
                    held,
                    dropped: tenure.taken,
                };
                next.parked = Some((handed_over.map_err(refused)?, hand));
                if lands {
                    next.land();
                }
            }
            Action::Land => next.land(),
            Action::Crash => tenure = None,
            Action::Designate => {
                let standby = host(record.owner == host(false));
                let designated = designated(&record, own, standby).map_err(refused)?;
                self.write(&mut next, designated, seen);
            }
            Action::Start => {
                let started = bumped(&record).map_err(refused)?;
                self.start(&mut next, started, seen);
                return Ok((next, event));
            }
            Action::TakeOver => {
                let successor = record.standby.expect("an enabled takeover has a standby");
                let started = taken_over(&record, own, successor).map_err(refused)?;
                self.start(&mut next, started, seen);
                return Ok((next, event));
            }
            _ => {}
        }
        next.tenure = tenure;
        Ok((next, event))
    }

    fn monitor(&self, world: &World, event: Option<&Event>) -> Option<&'static str> {
        let serving = world.tenure.as_ref().filter(|tenure| tenure.loaded);
        if serving.is_some_and(|tenure| tenure.members.meets(world.acknowledged)) {
            return Some(NO_INVALIDATED_MEMBER);
        }
        match event {
            Some(Event(_, dropped)) if *dropped != Set::default() => Some(NO_DROPPED_MEMBER),
            Some(Event(Some((held, members)), _)) if held != members => Some(HANDED_MEMBERS_SERVED),
            _ => None,
        }
    }

    fn canonical(&self, world: &World) -> Self::Canon {
        let World {
            record,
            parked,
            saturated,
            cut,
            journal,
            tenure,
            acknowledged,
            hand,
            starts,
        } = world;
        let parked = parked.map(|(parked, hand)| (stands(&parked), hand));
        (
            (stands(record), parked, *hand, *starts),
            (*saturated, *cut, journal.clone()),
            (tenure.clone(), *acknowledged),
        )
    }
}

/// A cap above the transitions of every search here, so each ends by exhausting its bound or by a failure.
const CAP: u64 = 1_000_000;

const PRODUCT: Handing = Handing {
    rule: Rule::Compared,
    plant: None,
    takes: true,
};

/// The totals of the product's search.
const PINNED: Totals = Totals {
    states: 136_467,
    transitions: 423_199,
    depth: 28,
};

const WITNESSES: [&str; 6] = [
    DROPPED_LEFT_OUT,
    KEPT_BESIDE_AN_INVALIDATED,
    KEPT_OVER_AN_EARLIER_CUT,
    LEFT_OUT_BY_DIFFERENCE,
    LEFT_OUT_WITH_NO_DIGEST,
    PARKED_HAND_SHUT_OUT,
];

const SATURATES: Action = Action::PageWrite { replied: true };
const HANDS: Action = Action::Hand { lands: true };
/// The next tenure begins, and its load finds the oldest record of the journal lost.
const LOADS_ONE_SHORT: [Action; 3] = [Action::Start, Action::Lose(0), Action::Load];

#[test]
fn no_order_of_the_events_keeps_an_invalidated_member_or_loses_a_handed_one() {
    let report = search(&PRODUCT, CAP);
    assert_eq!(report.verdict, Verdict::Exhaustive, "{:?}", report.totals);
    assert_eq!(report.totals, PINNED);
    assert_eq!(report.seen.witnesses, BTreeSet::from(WITNESSES));
    assert_eq!(report.seen.kinds, BTreeSet::from(KINDS));
}

/// A digest that the load compares with nothing, and a hand from the outgoing owner's own checkpoint and journal, say
/// nothing of a removal record that never landed. That each record of the outgoing owner was read says nothing of an
/// object that an earlier tenure removed and the outgoing owner left out by the coverage alone. The product's rule
/// holds along each path.
#[test]
fn each_weaker_evidence_keeps_an_invalidated_member() {
    let acknowledged = [Action::Invalidate(X), SATURATES];
    let walked = [Action::Stop, Action::Walk, HANDS];
    let hands = [Action::Stop, HANDS];
    let behind_an_earlier_tenure = [
        &[Action::Crash][..],
        &LOADS_ONE_SHORT,
        &hands,
        &[Action::Start, Action::Load],
    ]
    .concat();
    for (rule, behind) in [
        (Rule::Uncompared, [&walked[..], &LOADS_ONE_SHORT].concat()),
        (Rule::OwnCut, [&hands[..], &LOADS_ONE_SHORT].concat()),
        (Rule::OwnRecordsRead, behind_an_earlier_tenure),
    ] {
        let weaker = Handing {
            rule,
            takes: false,
            ..PRODUCT
        };
        let path = [&acknowledged[..], &behind].concat();
        control(&weaker, &PRODUCT, CAP, NO_INVALIDATED_MEMBER, &path);
    }
}

/// A load that leaves the page's members out behind every start passes the first monitor and loses what was handed
/// over.
#[test]
fn a_load_that_keeps_no_member_loses_a_handed_one() {
    let never = Handing {
        rule: Rule::Never,
        ..PRODUCT
    };
    let hands = [Action::Stop, Action::Walk, HANDS];
    let loads = [Action::Start, Action::Load];
    let path = [&[Action::Invalidate(Y), SATURATES][..], &hands, &loads].concat();
    control(&never, &PRODUCT, CAP, HANDED_MEMBERS_SERVED, &path);
}

/// The first tenure behind the hand acknowledges an INVALIDATE from its saturated page and loses the removal's record
/// in its crash. A second start that still finds the digest adds up to it again.
#[test]
fn a_digest_that_outlives_the_start_keeps_an_invalidated_member() {
    let kept = Handing {
        plant: Some(Plant::KeptBehindTheStart),
        ..PRODUCT
    };
    let path = [
        &[Action::Invalidate(Y), SATURATES][..],
        &[Action::Stop, Action::Walk, HANDS],
        &[Action::Start, Action::Load],
        &[Action::Invalidate(X), Action::Crash],
        &LOADS_ONE_SHORT,
    ]
    .concat();
    control(&kept, &PRODUCT, CAP, NO_INVALIDATED_MEMBER, &path);
}

/// A digest taken ahead of the stop stands for an object that an INVALIDATE removes behind the walk. The product walks
/// behind the stop alone.
#[test]
fn a_walk_ahead_of_the_stop_keeps_an_invalidated_member() {
    let ahead = Handing {
        plant: Some(Plant::WalkedAheadOfTheStop),
        takes: false,
        ..PRODUCT
    };
    let path = [
        &[Action::Invalidate(Y), SATURATES, Action::Walk][..],
        &[Action::Invalidate(X), Action::Stop, HANDS],
        &LOADS_ONE_SHORT,
    ]
    .concat();
    let end = End::Disabled {
        at: 2,
        action: Action::Walk,
    };
    assert_eq!(replay(&PRODUCT, &path).end, end);
    let property = NO_INVALIDATED_MEMBER;
    let verdict = Verdict::Violation { property, path };
    assert_eq!(search(&ahead, CAP).verdict, verdict);
}

/// The stop drops an INVALIDATE of X ahead of its removal, so X is still a member. A digest over the members stands for
/// X, and the next load keeps it, whose client never learned an outcome.
#[test]
fn a_walk_over_a_dropped_invalidate_keeps_its_object() {
    let over = Handing {
        plant: Some(Plant::WalkedOverADropped),
        ..PRODUCT
    };
    let path = [
        &[Action::Invalidate(Y), Action::Take, SATURATES][..],
        &[Action::Stop, Action::Walk, HANDS],
        &[Action::Start, Action::Load],
    ]
    .concat();
    let end = End::Disabled {
        at: 4,
        action: Action::Walk,
    };
    assert_eq!(replay(&PRODUCT, &path).end, end);
    let property = NO_DROPPED_MEMBER;
    let verdict = Verdict::Violation { property, path };
    assert_eq!(search(&over, CAP).verdict, verdict);
}
