//! The in-flight limit over histories of surveys: the units a survey counts, and the slots it gives a step.
//!
//! Property U, for a zone with `enroll_inflight_max = m` and every survey `s` of a history that read a census:
//!
//! - U1: `s.plan.inflight <= m`, and the count is the number of slots the plan marks held
//!   ([`ShardPlan::unit`]).
//! - U2: every census slot whose host `s.plan.steps` gives a `RecordAttach` or an `Attach` is a marked slot. The
//!   one exception is the obligation's: a named standby whose live entry is in `s`'s stuck set or past its bound
//!   (`ZoneLoop::overdue`) keeps its attach step with no unit.
//! - U3: a slot that the loop's last survey marked or reserved does not wait on `s`. A slot waits where its
//!   shard reads `Enrolling` in phase `Reserved`, `Recorded` or `Attached`, the plan does not mark it and its
//!   host's live entry is in neither set: its clauses hold, it asked for a unit and found none. So no unit
//!   passes from a slot that keeps its clauses to another slot.
//!
//! [`no_history_of_four_events_over_two_shards_counts_more_units_than_the_limit`] holds every history of four
//! [`Event`]s to U at a limit of 1. The tests behind it are single histories written out: a slot that gave its
//! unit away and reads whole again beside another start, once for each way a slot's reading turns back.

use std::collections::BTreeSet;

use crate::failover::evidence::Pair;
use crate::failover::records::{ERA, EventKind, Host, RecordedPair, VolumeId, attachment_key};
use crate::failover::report::Gauge;
use crate::failover::retire::Target;
use crate::failover::sim::on_threads;
use crate::failover::standbys::{Census, Need};
use crate::failover::zone_loop::actuate::Verdict;
use crate::failover::zone_loop::plan::{ShardPlan, Step, Survey, Unit};
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, Limit, ShardState};
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, census_of, plant_volume, reconciler_client, relist, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, ZONE, volume};
use super::reclaim::{aged_standby, rebind, release_named, reserved_aged_standby};
use super::world::AttachFault;

type Entry = (VolumeId, u32);

/// The ticks in `attach_stuck_us` of the scenes here: 120 s at the fixture's tick of 10 s.
const STUCK_TICKS: usize = 12;

fn requests_of(standby: Host) -> impl Fn(&Step) -> bool {
    move |step: &Step| matches!(step, Step::Attach { host, .. } if *host == standby)
}

fn reserves(step: &Step) -> bool {
    matches!(step, Step::Reserve { .. })
}

pub(super) fn slot_host(cell: &Cell, number: u32) -> Option<Host> {
    let census = census_of(cell.store())?;
    census.slot(shard(number)).map(|slot| slot.host)
}

pub(super) fn empty_census(cell: &Cell) {
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
}

/// Two shards under `enroll_inflight_max = limit` and an `attach_stuck_us` of 120 s. Shard 1's named standby is
/// reserved on its own slot at the record's target with a live, unenrolled entry this loop never requested.
/// With `other_needs`, shard 2's standby was released and the census holds no entry for it, so shard 2 needs a
/// start and waits for a unit; without, shard 2 stays `Protected`. Returns the cell, shard 1's standby and its
/// entry.
fn reserved_standby(limit: u32, other_needs: bool) -> (Held, Host, Entry) {
    let mut config = config_of(8);
    config.attach_stuck_us = STUCK_TICKS as u64 * 10 * S;
    config.enroll_inflight_max = limit;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);
    cell.planned(requests_of(standby));
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    assert!(!cell.zone.requests.contains_key(&entry));
    if other_needs {
        let other = cell.shard(2).standby.unwrap();
        release_named(&mut cell, 2, other);
    }
    empty_census(&cell);
    cell.run_until(5, |cell| slot_host(cell, 1).is_some());
    assert_eq!(slot_host(&cell, 1), Some(standby));
    (Held::of(cell), standby, entry)
}

/// [`reserved_aged_standby`] as a cell held to U: shard 1's named standby, its sighting aged past
/// `attach_stuck_us` with no census entry, reserved again on its own slot at a limit of 1, and shard 2 waiting.
fn aged_and_reserved() -> (Held, Host) {
    let (cell, standby, _) = reserved_aged_standby();
    (Held::of(cell), standby)
}

/// A cell whose surveys are held to U: the cell, and the shards whose slot its loop's last survey that read a
/// census marked or reserved, which U3 reads.
struct Held {
    cell: Cell,
    last: BTreeSet<u32>,
}

impl core::ops::Deref for Held {
    type Target = Cell;

    fn deref(&self) -> &Cell {
        &self.cell
    }
}

impl core::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Cell {
        &mut self.cell
    }
}

impl Held {
    fn of(cell: Cell) -> Self {
        let last = BTreeSet::new();
        Self { cell, last }
    }

    /// A new loop takes the store over; it has marked no slot.
    fn restart(&mut self) {
        self.cell.restart();
        self.last.clear();
    }

    /// Whether `host`'s live entry of shard `number`'s volume is in the stuck set or the overdue set of `survey`.
    fn waited(&mut self, survey: &Survey, number: u32, host: Host) -> bool {
        let now_us = self.now_us;
        let stuck = self.zone.stuck(survey.observation(), now_us);
        let overdue = self.zone.overdue(survey.observation(), now_us);
        let held = self.volume(number);
        let entry = held.live(host).map(|seq| (held.volume, seq));
        entry.is_some_and(|entry| stuck.contains(&entry) || overdue.contains(&entry))
    }

    /// The shards of `survey` whose census slot host the plan gives a `RecordAttach` or an `Attach` and that U2
    /// owes a unit: every such shard but one whose slot host is the record's named standby with its live entry
    /// in the survey's stuck set or past its bound.
    fn owed(&mut self, survey: &Survey) -> BTreeSet<u32> {
        let mut owed = BTreeSet::new();
        for step in &survey.plan().steps {
            let (Step::RecordAttach { shard, host, .. } | Step::Attach { shard, host, .. }) = *step
            else {
                continue;
            };
            let number = shard.get();
            let named = self.shard(number).standby == Some(host);
            let enrolled = self.volume(number).enrolled(host).is_some();
            if !named || !(enrolled || self.waited(survey, number, host)) {
                owed.insert(number);
            }
        }
        owed
    }

    /// The shards of `survey` whose census slot waits for a unit (U3).
    fn waiting(&mut self, survey: &Survey) -> BTreeSet<u32> {
        let mut waiting = BTreeSet::new();
        for held in (survey.plan().shards.iter()).filter(|held| held.unit != Unit::Held) {
            let ShardState::Enrolling { phase, host, .. } = held.state else {
                continue;
            };
            let past = [
                EnrollPhase::Reserved,
                EnrollPhase::Recorded,
                EnrollPhase::Attached,
            ];
            let number = held.shard.get();
            let record = self.volume(number);
            let view = survey.observation().zone.as_ref().ok();
            let unread = view.is_some_and(|view| view.listing(record.volume).is_none());
            let blocked = record.live(host).is_none() && unread;
            let named = self.shard(number).standby == Some(host);
            let relisting = named && record.enrolled(host).is_some();
            let idle = blocked || relisting;
            if past.contains(&phase) && !idle && !self.waited(survey, number, host) {
                waiting.insert(number);
            }
        }
        waiting
    }

    /// What `survey` breaks of U at a limit of `limit`, read before the survey's actuation.
    fn breaks(&mut self, survey: &Survey, limit: usize) -> Option<String> {
        let plan = survey.plan();
        survey.status().inflight?;
        let marks = (plan.shards.iter()).filter(|held| held.unit == Unit::Held);
        let marked: BTreeSet<u32> = marks.map(|held: &ShardPlan| held.shard.get()).collect();
        if plan.inflight > limit || plan.inflight != marked.len() {
            let units = plan.inflight;
            return Some(format!(
                "U1: {units} units at a limit of {limit}, on shards {marked:?}"
            ));
        }
        let unheld: Vec<u32> = (self.owed(survey).difference(&marked)).copied().collect();
        if !unheld.is_empty() {
            return Some(format!(
                "U2: attach steps of shards {unheld:?}, whose slots hold no unit"
            ));
        }
        let waiting = self.waiting(survey);
        let robbed: Vec<u32> = waiting.intersection(&self.last).copied().collect();
        self.last = marked;
        if !robbed.is_empty() {
            return Some(format!(
                "U3: the slots of shards {robbed:?} held a unit behind the last survey and wait on this one"
            ));
        }
        None
    }

    /// The rest of a round behind `survey`: its check against U at a limit of `limit`, its actuation, whose
    /// committed reservations join the slots U3 reads, and the cell's own end of round.
    fn round(&mut self, survey: &Survey, limit: usize) -> Option<String> {
        let broken = self.breaks(survey, limit);
        for outcome in self.cell.actuate(survey) {
            if reserves(&outcome.step) && outcome.verdict == Verdict::Advance {
                self.last.insert(outcome.step.shard().get());
            }
        }
        self.after_actuate();
        broken
    }
}

/// One tick of `cell`, its survey held to U at a limit of 1.
fn tick(cell: &mut Held) -> Result<Survey, String> {
    let survey = cell.survey();
    let broken = cell.round(&survey, 1);
    broken.map_or(Ok(survey), Err)
}

/// One event of a history, which changes the scene ahead of a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    /// The row of shard 1's volume shows the standby's instance, and the standby does not enroll.
    Shows,
    /// The row holds neither the standby's instance nor an unreadable identifier, and the standby may enroll.
    Omits,
    /// The row holds an identifier that does not parse, so the volume's listing cannot tell.
    Unreadable,
    /// The attach requests from here on do not land.
    Unlanded,
    /// A recorded pair takes the key of the standby's live entry, or of its next entry where it holds none.
    Closes,
    /// That pair is dropped.
    Opens,
    /// The standby's live entry binds no instance.
    Unbinds,
    /// The entry binds the directory's instance again.
    Rebinds,
    /// The host of shard 2's census slot is kept from enrolling.
    Stalls,
    /// That host may enroll.
    Resumes,
    /// `attach_stuck_us` passes, with a survey every tick.
    Ages,
    /// A new loop takes the store over.
    Restarts,
    /// The operator's zone hold stands.
    Holds,
    /// The hold is lifted.
    Lifts,
}

const EVENTS: [Event; 14] = [
    Event::Shows,
    Event::Omits,
    Event::Unreadable,
    Event::Unlanded,
    Event::Closes,
    Event::Opens,
    Event::Unbinds,
    Event::Rebinds,
    Event::Stalls,
    Event::Resumes,
    Event::Ages,
    Event::Restarts,
    Event::Holds,
    Event::Lifts,
];

/// What the events of a history have set, by which [`Flags::admits`] leaves out an event that would change
/// nothing where it stands.
#[derive(Debug, Clone, Copy, Default)]
struct Flags {
    shows: bool,
    unreadable: bool,
    unlanded: bool,
    closed: bool,
    unbound: bool,
    stalled: bool,
    held: bool,
}

impl Flags {
    fn admits(&self, event: Event) -> bool {
        match event {
            Event::Shows => !self.shows,
            Event::Unreadable => !self.unreadable,
            Event::Unlanded => !self.unlanded,
            Event::Closes => !self.closed,
            Event::Opens => self.closed,
            Event::Unbinds => !self.unbound,
            Event::Rebinds => self.unbound,
            Event::Stalls => !self.stalled,
            Event::Resumes => self.stalled,
            Event::Holds => !self.held,
            Event::Lifts => self.held,
            Event::Omits | Event::Ages | Event::Restarts => true,
        }
    }

    fn after(mut self, event: Event) -> Self {
        match event {
            Event::Shows => (self.shows, self.unreadable) = (true, false),
            Event::Omits => (self.shows, self.unreadable) = (false, false),
            Event::Unreadable => self.unreadable = true,
            Event::Unlanded => self.unlanded = true,
            Event::Closes => self.closed = true,
            Event::Opens => self.closed = false,
            Event::Unbinds => self.unbound = true,
            Event::Rebinds => self.unbound = false,
            Event::Stalls => self.stalled = true,
            Event::Resumes => self.stalled = false,
            Event::Holds => self.held = true,
            Event::Lifts => self.held = false,
            Event::Ages | Event::Restarts => {}
        }
        self
    }
}

/// Every history of `left` more events behind `history` that [`Flags::admits`], appended to `all`.
fn histories(history: &mut Vec<Event>, flags: Flags, left: usize, all: &mut Vec<Vec<Event>>) {
    if left == 0 {
        all.push(history.clone());
        return;
    }
    for event in EVENTS {
        if flags.admits(event) {
            history.push(event);
            histories(history, flags.after(event), left - 1, all);
            history.pop();
        }
    }
}

fn row_of(cell: &mut Cell) -> &mut Vec<String> {
    let mut rows = cell.fixture.world.volumes.iter_mut();
    &mut rows
        .find(|row| row.volume == volume(1))
        .unwrap()
        .attachments
}

/// Plants a recorded pair of a host outside the zone under the key of `standby`'s live entry of shard 1's volume,
/// or of the volume's next entry where the standby holds none, so the standby's attach reads `Closed`. The pair's
/// own entry reads ended, so the cell keeps the pair only while `drops` is off. A standby whose pair is enrolled
/// holds its key itself, and the scene stays as it is.
fn close(cell: &mut Cell, standby: Host) {
    if cell.volume(1).enrolled(standby).is_some() {
        return;
    }
    cell.drops = false;
    let outside = crate::failover::sim::host(9);
    plant_volume(cell, 1, |held| {
        let other = held.push(EventKind::Attach, outside, ERA).unwrap();
        let taken = attachment_key(held.live(standby).unwrap_or(held.next)).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == other);
        let entry = entry.unwrap();
        entry.kind = EventKind::Ended;
        entry.instance = Some(instance(9));
        let pair = Pair {
            key: taken,
            ..crate::failover::evidence_tests::pair(9, 1, 1)
        };
        held.pairs.push(RecordedPair {
            host: outside,
            attach: other,
            pair,
            limits: None,
        });
    });
}

/// Drops the pair [`close`] planted.
fn open(cell: &mut Cell) {
    let outside = crate::failover::sim::host(9);
    plant_volume(cell, 1, |held| {
        held.pairs.retain(|pair| pair.host != outside)
    });
    cell.drops = true;
}

/// Writes `to` as the instance of `standby`'s live entry of shard 1's volume, where it holds one.
fn bind(cell: &Cell, standby: Host, to: Option<crate::failover::attachments::InstanceId>) {
    plant_volume(cell, 1, |held| {
        let live = held.live(standby);
        let event = held.events.iter_mut().find(|event| Some(event.seq) == live);
        if let Some(event) = event {
            event.instance = to;
        }
    });
}

fn zone_hold(cell: &mut Cell, on: bool) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    listing.zone_hold = on;
    cell.fixture.listing = Some(listing);
}

/// A history's scene: the cell of [`reserved_standby`] at a limit of 1 with a need of shard 2, and what its
/// events have set.
struct Scene {
    cell: Held,
    standby: Host,
    flags: Flags,
}

impl Scene {
    fn new() -> Self {
        let (cell, standby, _) = reserved_standby(1, true);
        assert_eq!(slot_host(&cell, 2), None);
        Self {
            cell,
            standby,
            flags: Flags::default(),
        }
    }

    /// One tick held to U. The hosts the events keep from enrolling are named anew ahead of it, since shard 2's
    /// slot host is known only once the plan reserved it.
    fn tick(&mut self) -> Result<Survey, String> {
        let cell = &mut self.cell;
        cell.unenrolled.clear();
        if self.flags.shows {
            cell.unenrolled.push(self.standby.get());
        }
        if let Some(other) = slot_host(cell, 2).filter(|_| self.flags.stalled) {
            cell.unenrolled.push(other.get());
        }
        tick(cell)
    }

    /// Applies `event` and runs the ticks behind it: `attach_stuck_us` of them for [`Event::Ages`], else one.
    fn apply(&mut self, event: Event) -> Result<(), String> {
        let (cell, standby) = (&mut self.cell, self.standby);
        let own = instance(standby.get()).as_str().to_owned();
        match event {
            Event::Shows => {
                row_of(cell).retain(|id| *id != own && id != "i-unreadable");
                row_of(cell).push(own);
            }
            Event::Omits => row_of(cell).retain(|id| *id != own && id != "i-unreadable"),
            Event::Unreadable => row_of(cell).push("i-unreadable".to_owned()),
            Event::Unlanded => {
                let faults = &mut cell.fixture.world.faults.attach;
                faults.extend([AttachFault::Unlanded; 4 * STUCK_TICKS]);
            }
            Event::Closes => close(cell, standby),
            Event::Opens => open(cell),
            Event::Unbinds => bind(cell, standby, None),
            Event::Rebinds => bind(cell, standby, Some(instance(standby.get()))),
            Event::Holds => zone_hold(cell, true),
            Event::Lifts => zone_hold(cell, false),
            Event::Restarts => cell.restart(),
            Event::Stalls | Event::Resumes | Event::Ages => {}
        }
        self.flags = self.flags.after(event);
        let ticks = if event == Event::Ages { STUCK_TICKS } else { 1 };
        for _ in 0..ticks {
            self.tick()?;
        }
        Ok(())
    }
}

/// Runs `history` from the scene of [`Scene::new`] and ten ticks more, and returns the first break of U.
fn run(history: &[Event]) -> Result<(), String> {
    let mut scene = Scene::new();
    for &event in history {
        scene.apply(event)?;
    }
    for _ in 0..10 {
        scene.tick()?;
    }
    Ok(())
}

/// U over every history of four events on two shards at a limit of 1. An event that would change nothing where
/// it stands is left out ([`Flags::admits`]); [`Event::Omits`] at the start of a history is a tick with no event.
#[test]
fn no_history_of_four_events_over_two_shards_counts_more_units_than_the_limit() {
    let mut all = Vec::new();
    histories(&mut Vec::new(), Flags::default(), 4, &mut all);
    let restarts = |history: &&Vec<Event>| history.contains(&Event::Restarts);
    let holds = |history: &&Vec<Event>| history.contains(&Event::Holds);
    assert!(all.iter().filter(restarts).count() > 1000);
    assert!(all.iter().filter(holds).count() > 1000);
    let runs = on_threads(all.len(), |at| run(&all[at]).err());
    let broken: Vec<_> = (all.iter().zip(runs))
        .filter_map(|(history, first)| Some((history.clone(), first?)))
        .collect();
    let shown = &broken[..broken.len().min(12)];
    assert!(
        broken.is_empty(),
        "{} of {} histories break U; the first: {shown:#?}",
        broken.len(),
        all.len()
    );
}

fn attaches(survey: &Survey, number: u32) -> bool {
    let attach = |step: &Step| {
        matches!(step, Step::RecordAttach { shard: held, .. } | Step::Attach { shard: held, .. }
            if *held == shard(number))
    };
    survey.plan().steps.iter().any(attach)
}

fn protected(survey: &Survey, number: u32) -> bool {
    let mut shards = survey.plan().shards.iter();
    shards.any(|held| held.shard == shard(number) && held.state == ShardState::Protected)
}

/// Keeps the host of shard 2's census slot from enrolling, so shard 2's start stays in flight.
fn stall_other(cell: &mut Cell) {
    let other = slot_host(cell, 2).expect("shard 2's start is reserved");
    assert!(cell.volume(2).enrolled(other).is_none());
    if !cell.unenrolled.contains(&other.get()) {
        cell.unenrolled.push(other.get());
    }
}

/// `ticks` ticks with shard 2's start kept in flight, each survey counting its one unit.
fn other_start_in_flight(cell: &mut Held, ticks: usize) {
    for _ in 0..ticks {
        stall_other(cell);
        let survey = tick(cell).unwrap();
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    }
}

/// The wait of shard 1's slot behind shard 2's start. For `ticks` ticks shard 2's slot host is kept from
/// enrolling, and each survey counts the one unit and gives shard 1's slot host no `RecordAttach` and no
/// `Attach`: the slot gave its unit away, reads whole again and asks, and shard 2's start holds the unit.
fn waits_behind_the_other_start(cell: &mut Held, ticks: usize) {
    for _ in 0..ticks {
        stall_other(cell);
        let survey = tick(cell).unwrap();
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        assert!(!attaches(&survey, 1), "{:?}", survey.plan().steps);
    }
}

/// The end of the wait: every host may enroll, and until shard 1 reads `Protected` each survey counts one unit,
/// so the waiting slot takes its unit on the first survey that reads shard 2's start without one. Both shards end
/// `Protected` with no break of U on the way.
fn takes_its_unit_behind_the_other_start(cell: &mut Held) {
    cell.unenrolled.clear();
    for _ in 0..80 {
        let survey = tick(cell).unwrap();
        if protected(&survey, 1) && protected(&survey, 2) {
            cell.clean();
            return;
        }
        if !protected(&survey, 1) {
            assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        }
    }
    panic!("the shards do not end protected");
}

/// The first survey of a scene in which shard 1's slot reads without its unit: it counts none and reserves a
/// host for shard 2.
fn gives_its_unit_to_the_other_start(cell: &mut Held) {
    let survey = tick(cell).unwrap();
    assert_eq!(survey.plan().inflight, 0, "{:?}", survey.plan());
    let started: Vec<_> = (survey.plan().steps.iter())
        .filter(|step| reserves(step))
        .map(Step::shard)
        .collect();
    assert_eq!(started, [shard(2)], "{:?}", survey.plan());
}

/// A named standby whose sighting aged on its own slot while a readable listing showed its instance gives its
/// unit to shard 2's start. The listing then omits the instance, which ends the sighting, so the slot reads
/// whole again: it waits for its unit while shard 2's start is in flight and takes it once that start is done.
#[test]
fn a_named_standby_whose_listing_drops_its_instance_after_its_sighting_aged_on_its_slot() {
    let (mut cell, standby) = aged_and_reserved();
    let own = instance(standby.get()).as_str().to_owned();
    cell.unenrolled.push(standby.get());
    row_of(&mut cell).push(own.clone());
    gives_its_unit_to_the_other_start(&mut cell);
    row_of(&mut cell).retain(|id| *id != own);
    waits_behind_the_other_start(&mut cell, 7);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The scene of the test above with an identifier that does not parse in place of the omission: the listing
/// cannot tell, the survey leaves the aged sighting unjudged and the entry out of its stuck set, and the slot,
/// whole again, waits for its unit as it does behind the omission.
#[test]
fn a_named_standby_left_unjudged_after_its_sighting_aged_on_its_slot_waits_for_its_unit() {
    let (mut cell, standby) = aged_and_reserved();
    let own = instance(standby.get()).as_str().to_owned();
    cell.unenrolled.push(standby.get());
    row_of(&mut cell).push(own.clone());
    gives_its_unit_to_the_other_start(&mut cell);
    row_of(&mut cell).retain(|id| *id != own);
    row_of(&mut cell).push("i-unreadable".to_owned());
    waits_behind_the_other_start(&mut cell, 7);
    row_of(&mut cell).retain(|id| id != "i-unreadable");
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A named standby whose attach reads `Closed` on its own slot gives its unit to shard 2's start; three ticks
/// later the pair is dropped and the attach opens, with the entry's sighting younger than `attach_stuck_us`.
#[test]
fn a_named_standby_whose_attach_opens_on_its_own_slot_beside_another_start_waits_for_its_unit() {
    let (mut cell, standby, _) = reserved_standby(1, true);
    close(&mut cell, standby);
    gives_its_unit_to_the_other_start(&mut cell);
    other_start_in_flight(&mut cell, 3);
    open(&mut cell);
    waits_behind_the_other_start(&mut cell, 6);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The scene of the test above with a sighting that aged past `attach_stuck_us` before the attach closed.
#[test]
fn a_named_standby_whose_attach_opens_with_an_aged_sighting_beside_another_start_waits_for_its_unit()
 {
    let (mut cell, standby) = aged_and_reserved();
    close(&mut cell, standby);
    gives_its_unit_to_the_other_start(&mut cell);
    other_start_in_flight(&mut cell, 3);
    open(&mut cell);
    waits_behind_the_other_start(&mut cell, 6);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A named standby on its own slot with no live attach, its entry released again behind the reservation, whose
/// next entry's key a recorded pair holds: the bare slot reads `Closed` and gives its unit to shard 2's start.
/// The pair is dropped, and the slot takes no attach record while that start is in flight.
#[test]
fn a_named_standby_whose_bare_slot_opens_beside_another_start_waits_for_its_unit() {
    let (mut cell, standby, _) = reserved_standby(1, true);
    release_named(&mut cell, 1, standby);
    close(&mut cell, standby);
    gives_its_unit_to_the_other_start(&mut cell);
    other_start_in_flight(&mut cell, 3);
    open(&mut cell);
    waits_behind_the_other_start(&mut cell, 6);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A named standby's bare slot whose record step reads page 0 without reading the owner ready gives its unit to shard
/// 2's start, over a fence above the record's attempt, where the step waits, and over a page that does not decode,
/// where it alarms.
#[test]
fn a_named_standby_s_bare_slot_beside_an_unfenced_owner_gives_its_unit_to_the_other_start() {
    use crate::failover::reconcile::ReconcileError;
    use crate::failover::records::CodecError;
    use crate::failover::zone_loop::actuate::Reason;
    use crate::storage::store::StoreError;
    let undecoded = ReconcileError::Store(StoreError::Codec(CodecError::Field));
    for (epoch, verdict) in [
        (4, Verdict::Wait(Reason::OwnerNotReady)),
        (3, Verdict::Alarm(Reason::Step(undecoded))),
    ] {
        let (mut cell, standby, _) = reserved_standby(1, true);
        release_named(&mut cell, 1, standby);
        let generation = cell.shard(1).generation.get();
        super::unfenced::stamp(&cell, (generation << 32) | epoch);
        let (_, outcomes) = cell.tick();
        let record = |outcome: &&crate::failover::zone_loop::actuate::Outcome| matches!(outcome.step, Step::RecordAttach { host, .. } if host == standby);
        let waited: Vec<Verdict> = (outcomes.iter().filter(record))
            .map(|outcome| outcome.verdict)
            .collect();
        assert_eq!(waited, [verdict]);
        assert_eq!(slot_host(&cell, 1), Some(standby), "epoch {epoch}");
        assert!(cell.volume(1).live(standby).is_none(), "epoch {epoch}");
        let behind = cell.survey();
        let plan = behind.plan();
        assert_eq!(
            (plan.shards[0].unit, plan.inflight),
            (Unit::Absent, 0),
            "epoch {epoch}"
        );
        let started: Vec<_> = (plan.steps.iter())
            .filter(|step| reserves(step))
            .map(Step::shard)
            .collect();
        assert_eq!(started, [shard(2)], "epoch {epoch}: {plan:?}");
    }
}

#[test]
fn a_named_standby_s_bare_slot_gives_its_unit_to_the_other_start_while_its_host_reads_unknown() {
    use crate::failover::zone_loop::evidence::HostEvidence;
    let (mut cell, standby, _) = reserved_standby(1, true);
    cell.unenrolled.push(standby.get());
    cell.silent.push(standby.get());
    let unknown = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let seen = view.hosts.iter().find(|seen| seen.entry.host == standby);
        seen.map(|seen| seen.verdict) == Some(HostEvidence::Unknown)
    };
    let silent = (0..6).any(|_| unknown(&tick(&mut cell).unwrap()));
    assert!(silent, "the standby's host reads unknown");
    release_named(&mut cell, 1, standby);
    for at in 0..STUCK_TICKS + 4 {
        let survey = tick(&mut cell).unwrap();
        assert!(unknown(&survey), "tick {at}");
        assert_eq!(survey.plan().shards[0].unit, Unit::Absent, "tick {at}");
        assert!(
            !attaches(&survey, 1),
            "tick {at}: {:?}",
            survey.plan().steps
        );
    }
    assert_eq!(slot_host(&cell, 1), Some(standby));
    assert!(cell.volume(1).live(standby).is_none());
    assert!(
        slot_host(&cell, 2).is_some(),
        "shard 2's start took the unit"
    );
}

/// A named standby whose entry binds `bound`, which the attach step refuses, stays in the stuck set on its own
/// slot and gives its unit to shard 2's start. The entry then binds the directory's instance again.
fn binding_repaired(bound: Option<crate::failover::attachments::InstanceId>) {
    let (cell, standby, _) = aged_standby(|cell, standby| rebind(cell, standby, bound));
    let mut cell = Held::of(cell);
    cell.run_until(5, |cell| slot_host(cell, 1).is_some());
    gives_its_unit_to_the_other_start(&mut cell);
    other_start_in_flight(&mut cell, 3);
    rebind(&cell, standby, Some(instance(standby.get())));
    waits_behind_the_other_start(&mut cell, 6);
    takes_its_unit_behind_the_other_start(&mut cell);
}

#[test]
fn a_named_standby_whose_binding_is_repaired_beside_another_start_waits_for_its_unit() {
    binding_repaired(None);
    binding_repaired(Some(instance(77)));
}

/// Two named standbys whose enrolled attaches ended and were released on their own slots. Each slot gave its
/// unit back at its enrollment and reads whole again with no admission between it and a unit: the plan counts
/// one of them, by shard, and the other takes its attach record once the first has enrolled.
#[test]
fn a_released_named_standby_on_its_own_slot_takes_its_unit_only_when_one_is_free() {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Held::of(Cell::with(6, 2, true, config.validate().unwrap()));
    cell.run_until(80, Cell::designated);
    assert_eq!(tick(&mut cell).unwrap().plan().inflight, 0);
    for number in [1, 2] {
        let standby = cell.shard(number).standby.unwrap();
        assert_eq!(slot_host(&cell, number), Some(standby));
        release_named(&mut cell, number, standby);
    }
    for _ in 0..80 {
        let survey = tick(&mut cell).unwrap();
        if protected(&survey, 1) && protected(&survey, 2) {
            cell.clean();
            return;
        }
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        assert!(!attaches(&survey, 1) || !attaches(&survey, 2));
        assert!(protected(&survey, 1) || !attaches(&survey, 2));
    }
    panic!("the shards do not end protected");
}

/// The ticks of a new loop over a store that holds two slots in flight at a limit of 1. Every survey counts at
/// most one unit, the warm-up surveys included, and until `done` holds of a survey the unit is shard 1's: the
/// plan's order asks the slots of a loop that has read neither, and shard 2's start, admitted under the limit
/// ahead of the restart, gets no attach step. Returns the number of planning surveys ahead of the one `done`
/// holds of.
fn restarted(cell: &mut Held, done: impl Fn(&Survey) -> bool) -> usize {
    cell.restart();
    let mut planned = 0;
    for _ in 0..4 * STUCK_TICKS {
        let survey = tick(cell).unwrap();
        if done(&survey) {
            return planned;
        }
        let (counted, warming) = (survey.plan().inflight, survey.plan().holds.warm_up);
        assert!(
            counted == 1 || (counted == 0 && warming),
            "{:?}",
            survey.plan()
        );
        assert!(!attaches(&survey, 2), "{:?}", survey.plan().steps);
        planned += usize::from(!survey.plan().holds.warm_up);
    }
    panic!("shard 2's start does not get its unit back");
}

/// A named standby whose attach requests do not land gives its unit away `attach_stuck_us` behind its first
/// request, and shard 2's start takes it. A new loop then takes the store over with neither request time. It
/// counts one unit from its first survey; the unit is shard 1's, and shard 2's start waits until the standby's
/// first request under the new loop is `attach_stuck_us` old.
#[test]
fn a_restarted_loop_counts_at_most_the_limit_beside_a_standby_past_its_bound() {
    let (mut cell, _, _) = reserved_standby(1, true);
    let faults = &mut cell.fixture.world.faults.attach;
    faults.extend([AttachFault::Unlanded; 8 * STUCK_TICKS]);
    for _ in 0..=STUCK_TICKS {
        tick(&mut cell).unwrap();
    }
    assert!(slot_host(&cell, 2).is_some());
    other_start_in_flight(&mut cell, 3);
    let waited = restarted(&mut cell, |survey| attaches(survey, 2));
    assert!(waited <= STUCK_TICKS + 1, "{waited}");
    cell.fixture.world.faults.attach.clear();
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The scene of the test above with the standby away by its sighting: a readable listing shows its instance
/// and it does not enroll. The new loop's sighting of the entry starts at its first survey, so its slot reads
/// whole there, and the new loop counts one unit all the same until that sighting is `attach_stuck_us` old.
#[test]
fn a_restarted_loop_counts_at_most_the_limit_beside_a_standby_whose_sighting_aged() {
    let (mut cell, standby) = aged_and_reserved();
    let own = instance(standby.get()).as_str().to_owned();
    cell.unenrolled.push(standby.get());
    row_of(&mut cell).push(own.clone());
    gives_its_unit_to_the_other_start(&mut cell);
    other_start_in_flight(&mut cell, 3);
    let waited = restarted(&mut cell, |survey| survey.plan().inflight == 0);
    assert!(waited <= STUCK_TICKS + 1, "{waited}");
    row_of(&mut cell).retain(|id| *id != own);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A named standby past its bound whose shard the directory leaves out until the loop has dropped the entry's
/// request time, with shard 2 `Protected` meanwhile. Shard 2 then needs a start, which takes the free unit, and
/// the directory lists shard 1 again: its slot reads whole, with no request time to make it overdue, and waits
/// for its unit.
#[test]
fn a_relisted_shard_counts_at_most_the_limit_beside_a_standby_past_its_bound() {
    let (mut cell, _, entry) = reserved_standby(1, false);
    let faults = &mut cell.fixture.world.faults.attach;
    faults.extend([AttachFault::Unlanded; 8 * STUCK_TICKS]);
    for _ in 0..=STUCK_TICKS {
        tick(&mut cell).unwrap();
    }
    assert_eq!(tick(&mut cell).unwrap().plan().inflight, 0);
    let mut left_out = None;
    relist(&mut cell, |shards| {
        let at = shards.iter().position(|held| held.shard == shard(1));
        left_out = Some(shards.remove(at.unwrap()));
    });
    for _ in 0..32 {
        tick(&mut cell).unwrap();
    }
    assert!(!cell.zone.requests.contains_key(&entry));
    let other = cell.shard(2).standby.unwrap();
    release_named(&mut cell, 2, other);
    cell.run_until(5, |cell| slot_host(cell, 2).is_some());
    relist(&mut cell, |shards| shards.insert(0, left_out.unwrap()));
    waits_behind_the_other_start(&mut cell, 3);
    cell.fixture.world.faults.attach.clear();
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The scene of [`a_named_standby_whose_listing_drops_its_instance_after_its_sighting_aged_on_its_slot`] up to the
/// wait: shard 1's slot gave its unit to shard 2's start, reads whole again behind the listing's omission and has
/// waited two ticks.
fn waiting_standby() -> (Held, Host) {
    let (mut cell, standby) = aged_and_reserved();
    let own = instance(standby.get()).as_str().to_owned();
    cell.unenrolled.push(standby.get());
    row_of(&mut cell).push(own.clone());
    gives_its_unit_to_the_other_start(&mut cell);
    row_of(&mut cell).retain(|id| *id != own);
    waits_behind_the_other_start(&mut cell, 2);
    (cell, standby)
}

/// A survey that reads the census and fails the read of shard 1's records leaves the waiting slot without a
/// unit: it counts shard 2's one unit, and the slot waits on as before once the shard reads again.
#[test]
fn an_unread_shard_keeps_a_returned_slot_returned() {
    let (mut cell, _) = waiting_standby();
    stall_other(&mut cell);
    cell.fixture.store.schedule(Arm::Pass);
    cell.fixture.store.schedule(Arm::Unavailable);
    let survey = tick(&mut cell).unwrap();
    let view = survey.observation().zone.as_ref().unwrap();
    assert!(view.census.is_ok() && view.shards[0].records.is_err());
    assert!(view.shards[1].records.is_ok());
    assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    waits_behind_the_other_start(&mut cell, 2);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A survey whose census read fails judges no slot and plans nothing, and the survey behind it finds the
/// waiting slot as it was: without a unit, behind shard 2's start.
#[test]
fn a_survey_with_no_census_keeps_a_returned_slot_returned() {
    let (mut cell, _) = waiting_standby();
    stall_other(&mut cell);
    cell.fixture.store.schedule(Arm::Unavailable);
    let survey = tick(&mut cell).unwrap();
    assert!(survey.observation().zone.as_ref().unwrap().census.is_err());
    assert_eq!(survey.status().inflight, None);
    assert!(survey.plan().steps.is_empty(), "{:?}", survey.plan().steps);
    waits_behind_the_other_start(&mut cell, 2);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// No unit idles: with shard 2 `Protected` and no start admitted while the standby's attach read `Closed`, the
/// slot takes its unit and its attach request on the survey that reads the attach open.
#[test]
fn a_returned_slot_with_no_other_start_takes_its_unit_back_at_once() {
    let (mut cell, standby, _) = reserved_standby(1, false);
    close(&mut cell, standby);
    for _ in 0..4 {
        let survey = tick(&mut cell).unwrap();
        assert_eq!(survey.plan().inflight, 0, "{:?}", survey.plan());
        assert!(protected(&survey, 2) && survey.plan().steps.is_empty());
    }
    open(&mut cell);
    let survey = tick(&mut cell).unwrap();
    assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    assert!(survey.plan().steps.iter().any(requests_of(standby)));
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// Shard 2's start, kept from enrolling past its own bound, gives its unit away in its turn: the survey that
/// counts no unit is followed by the attach's opening, and the waiting slot takes the free unit on that survey.
#[test]
fn a_returned_slot_takes_the_unit_of_a_start_that_returned_its_own() {
    let (mut cell, standby, _) = reserved_standby(1, true);
    close(&mut cell, standby);
    gives_its_unit_to_the_other_start(&mut cell);
    let mut returned = false;
    for _ in 0..2 * STUCK_TICKS {
        stall_other(&mut cell);
        returned = tick(&mut cell).unwrap().plan().inflight == 0;
        if returned {
            break;
        }
    }
    assert!(returned, "shard 2's start gives its unit away at its bound");
    open(&mut cell);
    stall_other(&mut cell);
    let survey = tick(&mut cell).unwrap();
    assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    assert!(survey.plan().steps.iter().any(requests_of(standby)));
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// Under a limit of 2 the slot that gave its unit away finds one free beside shard 2's start and takes it on
/// the survey that reads its attach open.
#[test]
fn a_returned_slot_takes_its_unit_back_under_a_limit_of_two() {
    let (mut cell, standby, _) = reserved_standby(2, true);
    close(&mut cell, standby);
    let under_two = |cell: &mut Held| {
        if slot_host(cell, 2).is_some() {
            stall_other(cell);
        }
        let survey = cell.survey();
        assert_eq!(cell.round(&survey, 2), None, "{:?}", survey.plan());
        survey
    };
    under_two(&mut cell);
    for _ in 0..3 {
        assert_eq!(under_two(&mut cell).plan().inflight, 1);
    }
    open(&mut cell);
    let survey = under_two(&mut cell);
    assert_eq!(survey.plan().inflight, 2, "{:?}", survey.plan());
    assert!(survey.plan().steps.iter().any(requests_of(standby)));
}

/// The one exception to "a slot with a step holds a unit": a named standby whose first attach request is
/// `attach_stuck_us` old gives its unit to shard 2's start and keeps its attach step. Its requests go on beside
/// that start at a count of one, its attach lands once the requests do, and it enrolls while shard 2's start is
/// still in flight.
#[test]
fn a_named_standby_past_its_bound_beside_another_start() {
    let (mut cell, standby, _) = reserved_standby(1, true);
    let faults = &mut cell.fixture.world.faults.attach;
    faults.extend([AttachFault::Unlanded; 8 * STUCK_TICKS]);
    for _ in 0..=STUCK_TICKS {
        tick(&mut cell).unwrap();
    }
    assert!(slot_host(&cell, 2).is_some());
    let mut requested = 0;
    for at in 0..12 {
        if at == 3 {
            cell.fixture.world.faults.attach.clear();
        }
        stall_other(&mut cell);
        let survey = tick(&mut cell).unwrap();
        if protected(&survey, 1) {
            break;
        }
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        requested += usize::from(survey.plan().steps.iter().any(requests_of(standby)));
    }
    assert!(requested >= 2, "{requested}");
    assert!(cell.volume(1).enrolled(standby).is_some());
    let other = slot_host(&cell, 2).unwrap();
    assert!(cell.volume(2).enrolled(other).is_none());
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// A fresh need meets no returned slot: shard 2's owner and standby are lost while shard 1 stays `Protected`,
/// and the first survey that reads shard 2's need counts no unit and reserves a host for it.
#[test]
fn a_fresh_need_is_admitted_on_the_first_survey_with_a_unit_free_and_no_returned_slot_asking() {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Held::of(Cell::with(6, 2, true, config.validate().unwrap()));
    cell.run_until(80, Cell::designated);
    let fresh = cell.shard(2);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    for _ in 0..60 {
        let survey = tick(&mut cell).unwrap();
        let ShardState::Enrolling { need, .. } = survey.plan().shards[1].state else {
            continue;
        };
        assert_eq!(need, Need::Fresh);
        assert_eq!(survey.plan().inflight, 0, "{:?}", survey.plan());
        let started: Vec<_> = (survey.plan().steps.iter())
            .filter(|step| reserves(step))
            .map(Step::shard)
            .collect();
        assert_eq!(started, [shard(2)], "{:?}", survey.plan());
        return;
    }
    panic!("shard 2 reads no need");
}

/// A slot that gave its unit away is asked ahead of a fresh need. The standby's attach reads `Closed` and a
/// refusal of every host for recovery headroom stops each start while shard 2's owner and standby are lost.
/// The attach opens and the refusal clears ahead of one survey, which reads the slot whole and shard 2's fresh
/// need with a candidate: the one free unit goes to the slot, and the plan reserves no host for the fresh need
/// until the standby has enrolled.
#[test]
fn a_returned_slot_is_asked_ahead_of_a_fresh_need() {
    let (mut cell, standby, _) = reserved_standby(1, false);
    close(&mut cell, standby);
    let fresh = cell.shard(2);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    let roomy = cell.fixture.headroom;
    cell.fixture.headroom.recovery = Gauge::known(2, 2);
    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    let mut waited = false;
    for _ in 0..60 {
        let survey = tick(&mut cell).unwrap();
        assert_eq!(survey.plan().inflight, 0, "{:?}", survey.plan());
        let held = survey.plan().shards[1];
        waited = (held.state, held.blocker) == refused;
        if waited {
            break;
        }
    }
    assert!(waited, "shard 2's need meets the refusal");
    cell.fixture.headroom = roomy;
    open(&mut cell);
    let mut asked = 0;
    for _ in 0..40 {
        let survey = tick(&mut cell).unwrap();
        if protected(&survey, 1) {
            break;
        }
        let need = Need::Fresh;
        let unreserved = EnrollPhase::Unreserved;
        assert!(
            matches!(survey.plan().shards[1].state, ShardState::Enrolling { need: held, phase, .. }
                if held == need && phase == unreserved),
            "{:?}",
            survey.plan().shards
        );
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        assert!(
            !survey.plan().steps.iter().any(reserves),
            "{:?}",
            survey.plan()
        );
        asked += 1;
    }
    assert!(asked > 0 && cell.volume(1).enrolled(standby).is_some());
}

/// A slot that gave its unit away is asked ahead of the tick's new starts: the survey that reads the standby's
/// attach open is also the first to read shard 2's need, and the one free unit goes to the standby's slot, so
/// the plan reserves no host for shard 2 until the standby has enrolled.
#[test]
fn a_returned_slot_is_asked_ahead_of_the_ticks_new_starts() {
    let (mut cell, standby, _) = reserved_standby(1, false);
    close(&mut cell, standby);
    let survey = tick(&mut cell).unwrap();
    assert_eq!(survey.plan().inflight, 0, "{:?}", survey.plan());
    let other = cell.shard(2).standby.unwrap();
    release_named(&mut cell, 2, other);
    open(&mut cell);
    for _ in 0..40 {
        let survey = tick(&mut cell).unwrap();
        if protected(&survey, 1) {
            break;
        }
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        assert!(
            !survey.plan().steps.iter().any(reserves),
            "{:?}",
            survey.plan()
        );
        assert_eq!(slot_host(&cell, 2), None);
    }
    assert!(cell.volume(1).enrolled(standby).is_some());
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The wait with no bound. Shard 2's start is reserved and its slot host reports a device-failure hold, which
/// withholds its attach record and stops no clock: the reserved slot keeps the unit for as long as the hold
/// stands. Shard 1's slot, whole again behind the listing's omission, waits behind it with no step, and no rule
/// of the plan ends that wait. The status does: the waiting shard reads `enrolling` on every tick, so once it
/// has read so for longer than `attach_stuck_us` the part counts it in `enrolling_past`, the signal of the
/// `enrolling-past-stuck-bound` alarm. The hold then lifts and both shards end `Protected`.
#[test]
fn a_returned_slot_behind_a_start_under_a_device_hold_waits_and_counts_as_enrolling_past_the_bound()
{
    use crate::failover::report::Phase as OwnerPhase;

    let (mut cell, standby) = aged_and_reserved();
    let own = instance(standby.get()).as_str().to_owned();
    cell.unenrolled.push(standby.get());
    row_of(&mut cell).push(own.clone());
    gives_its_unit_to_the_other_start(&mut cell);
    row_of(&mut cell).retain(|id| *id != own);

    let mut serving = super::observe::entry("vol-0a", 2, cell.shard(2).generation.get(), 1);
    serving.volume = volume(2);
    serving.phase = Some(OwnerPhase::Serving);
    let mut hold = serving;
    hold.phase = Some(OwnerPhase::Held);
    let (owner, holder) = (
        cell.shard(2).owner.get(),
        slot_host(&cell, 2).unwrap().get(),
    );
    let mut past = 0;
    for at in 0..2 * STUCK_TICKS {
        for number in 1..=cell.fixture.hosts {
            let entries = match number {
                number if number == holder => vec![hold],
                number if number == owner => vec![serving],
                _ => Vec::new(),
            };
            cell.fixture.publish(number, &entries);
        }
        let directory = Ok(cell.fixture.directory());
        let now_us = cell.now_us;
        let inner = &mut cell.cell;
        let round = (inner.zone).tick(directory, &mut inner.fixture.world, now_us);
        let survey = &round.survey;
        assert_eq!(cell.round(survey, 1), None, "{:?}", survey.plan());
        assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
        assert!(survey.plan().steps.is_empty(), "{:?}", survey.plan().steps);
        let (waiting, held) = (survey.plan().shards[0], survey.plan().shards[1]);
        assert!(
            matches!(waiting.state, ShardState::Enrolling { host, .. } if host == standby),
            "{waiting:?}"
        );
        assert_eq!(held.blocker, Some(Blocker::DeviceFailureHold), "{held:?}");
        assert_eq!((waiting.unit, held.unit), (Unit::Waiting, Unit::Held));
        let rows = &survey.status().shards;
        let limits = (rows[0].limit, rows[1].limit);
        assert_eq!(limits, (Some(Limit::EnrollInflightMax), None), "{rows:?}");
        let unit = (shard(2), Host::new(holder).unwrap());
        assert_eq!(survey.status().holders, Some(vec![unit]));
        past = round.part.enrolling_past;
        assert_eq!(past > 0, at > STUCK_TICKS, "{at}: {:?}", round.part);
    }
    assert_eq!(past, 2);
    takes_its_unit_behind_the_other_start(&mut cell);
}

/// The control of the check itself. On the scene of the waiting slot a survey as the plan made it breaks
/// nothing. The same survey breaks U1 with a second unit counted, and with a second slot marked beside a count
/// of one; U2 with the waiting slot's host given its attach request; and U3 with the mark moved from shard 2's
/// slot, which held the unit behind the last survey, to shard 1's, so that shard 2's slot waits.
#[test]
fn a_survey_that_counts_a_second_unit_or_steps_a_waiting_slot_breaks_the_property() {
    let (mut cell, standby) = waiting_standby();
    stall_other(&mut cell);
    let survey = cell.survey();
    let last = cell.last.clone();
    assert_eq!(last, BTreeSet::from([2]));
    assert_eq!(cell.breaks(&survey, 1), None);
    let broken = |cell: &mut Held, change: &dyn Fn(&mut Survey)| {
        let mut changed = survey.clone();
        change(&mut changed);
        cell.last.clone_from(&last);
        cell.breaks(&changed, 1).unwrap_or_default()
    };
    let counted = broken(&mut cell, &|survey| survey.edit().plan.inflight = 2);
    assert!(
        counted.starts_with("U1: 2 units at a limit of 1"),
        "{counted}"
    );
    let marked = broken(&mut cell, &|survey| {
        survey.edit().plan.shards[0].unit = Unit::Held
    });
    assert!(
        marked.starts_with("U1: 1 units at a limit of 1"),
        "{marked}"
    );
    let attach = Step::Attach {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    };
    let stepped = broken(&mut cell, &|survey| survey.edit().plan.steps.push(attach));
    assert!(
        stepped.starts_with("U2: attach steps of shards [1]"),
        "{stepped}"
    );
    let robbed = broken(&mut cell, &|survey| {
        survey.edit().plan.steps.clear();
        survey.edit().plan.shards[0].unit = Unit::Held;
        survey.edit().plan.shards[1].unit = Unit::Waiting;
    });
    assert!(
        robbed.starts_with("U3: the slots of shards [2]"),
        "{robbed}"
    );
}

/// HOLD-UNDER-NAMED-SHARD in the plan (UNITS). Two shards each need a standby under `enroll_inflight_max = 1` and
/// one store write a tick, with no census entry. With no name on shard 1's volume record, as a shard's first
/// volume has it, and with the shard's own, shard 1's start takes the unit and the write, and shard 2 waits. Where
/// the record names another shard, the plan holds no step for shard 1 and names its `Reserve` among the refused
/// lines: the tick reports that line `Wait(Moved)` and writes shard 1 no reservation, and the one unit and the one
/// write reserve shard 2's host. A slot of shard 1 that was reserved before the name landed claims no unit
/// either: the next survey marks no unit for it, names its step among the refused lines and starts shard 2.
#[test]
fn a_start_over_a_volume_whose_record_names_another_shard_leaves_its_unit_and_its_write_to_the_next_start()
 {
    use crate::failover::report::alarm_tests::controls::slot;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    use crate::failover::zone_loop::actuate::Reason;
    let reserving = |steps: &[Step]| -> Vec<_> {
        let reserved = steps.iter().filter(|step| reserves(step));
        reserved.map(Step::shard).collect()
    };
    for (named, started) in [(None, 1), (Some(shard(1)), 1), (Some(shard(3)), 2)] {
        let mut config = config_of(8);
        config.enroll_inflight_max = 1;
        config.writes_per_tick = 1;
        let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
        plant_volume(&cell, 1, |held| held.shard = named);
        let refused = match started {
            1 => vec![],
            _ => vec![shard(1)],
        };
        let mut starts = None;
        for _ in 0..40 {
            let survey = cell.survey();
            let plan = survey.plan();
            if reserving(&plan.steps).is_empty() && reserving(&plan.refused).is_empty() {
                cell.actuate(&survey);
                cell.after_actuate();
                continue;
            }
            starts = Some(survey);
            break;
        }
        let survey = starts.expect("a survey that reads both needs");
        let plan = survey.plan();
        assert_eq!(
            (
                reserving(&plan.steps),
                reserving(&plan.refused),
                plan.inflight
            ),
            (vec![shard(started)], refused.clone(), 0),
            "naming {named:?}: {plan:?}"
        );
        let mut errors = cell.zone.telemetry.events.errors;
        let outcomes = cell.actuate(&survey);
        errors[slot(STEP_ERRORS, StepError::Conflict)] += refused.len() as u32;
        assert_eq!(
            cell.zone.telemetry.events.errors, errors,
            "naming {named:?}: the refused line counts under the conflict label"
        );
        let line = |number: u32| {
            (outcomes.iter())
                .find(|outcome| reserves(&outcome.step) && outcome.step.shard() == shard(number))
        };
        let verdict = |number: u32| line(number).map(|outcome| outcome.verdict);
        assert_eq!(verdict(started), Some(Verdict::Advance), "naming {named:?}");
        if started == 2 {
            assert_eq!(
                verdict(1),
                Some(Verdict::Wait(Reason::Moved)),
                "naming {named:?}: the refused line reads the conflict"
            );
            let refused = line(1).unwrap();
            assert_eq!(refused.reply, None, "no attach request went out");
            assert_eq!(refused.replaced, None, "no replacement step ran");
        }
        let census = census_of(cell.store()).unwrap();
        assert_eq!(
            (census.len(), census.slot(shard(started)).is_some()),
            (1, true),
            "naming {named:?}: the one reservation"
        );
        if named.is_some() {
            continue;
        }
        // Shard 1 holds the reservation and the unit; another shard's name then lands on its volume record.
        cell.after_actuate();
        plant_volume(&cell, 1, |held| held.shard = Some(shard(3)));
        let survey = cell.survey();
        let plan = survey.plan();
        assert_eq!(
            (plan.shards[0].unit, plan.inflight, reserving(&plan.steps)),
            (Unit::Absent, 0, vec![shard(2)]),
            "a slot behind the name: {plan:?}"
        );
        let held_back: Vec<_> = plan.refused.iter().map(Step::shard).collect();
        assert_eq!(held_back, [shard(1)], "{plan:?}");
    }
}

#[test]
fn a_waiting_slot_whose_attach_the_operator_s_hold_stops_names_no_limit() {
    let (mut cell, _) = waiting_standby();
    stall_other(&mut cell);
    let survey = cell.survey();
    let limit = Some(Limit::EnrollInflightMax);
    assert_eq!(survey.status().shards[0].limit, limit);
    let mut held = cell.fixture.listing.clone().unwrap();
    held.version += 1;
    held.zone_hold = true;
    cell.fixture.listing = Some(held);
    let under = cell.survey();
    assert!(under.plan().holds.operator);
    assert_eq!(under.plan().shards[0].unit, Unit::Waiting);
    assert_eq!(under.status().shards[0].limit, None);
}

#[test]
fn a_slot_host_with_no_entry_waits_under_a_listing_that_cannot_tell_and_holds_its_unit_again_behind_it()
 {
    let mut scene = Scene::new();
    for event in [Event::Shows, Event::Closes, Event::Ages] {
        scene.apply(event).unwrap();
    }
    assert!(scene.cell.last.contains(&1));
    let host = slot_host(&scene.cell, 1).unwrap();
    assert_ne!(host, scene.standby);
    assert!(scene.cell.volume(1).live(host).is_none());
    row_of(&mut scene.cell).push("i-unreadable".to_owned());
    let blocked = scene.tick().unwrap();
    assert_eq!(slot_host(&scene.cell, 1), Some(host));
    assert!(scene.cell.volume(1).live(host).is_none());
    let row = blocked.plan().shards[0];
    assert!(
        matches!(row.state, ShardState::Enrolling { host: of, .. } if of == host),
        "{row:?}"
    );
    assert_ne!(row.unit, Unit::Held);
    row_of(&mut scene.cell).retain(|id| id != "i-unreadable");
    let listed = scene.tick().unwrap();
    assert_eq!(slot_host(&scene.cell, 1), Some(host));
    assert_eq!(listed.plan().shards[0].unit, Unit::Held);
}
