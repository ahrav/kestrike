//! Shard 2 closes the last host that shard 1's takeover fence waits for, on a volume whose record names shard 1 and
//! that both shard records name active.

use super::super::actuate::{plant_shard as plant_shard_at, reconciler_client};
use super::super::first_binding::slot;
use super::super::observe::ZONE;
use super::super::world::Event;
use super::*;
use crate::failover::records::ERA;
use crate::failover::standbys::Census;
use crate::failover::standbys::tests::rehosted;

const LATER: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Nothing,
    MarkedInSurvey,
    MarkedInStep,
    MarkedInLast,
    StrayInSurvey,
}

/// Who holds the roles beside the entry that shard 2 releases.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Roles {
    /// Shard 1's standby is shard 2's owner.
    Shared,
    /// Shard 2 keeps its own owner, which holds a live attach of the volume whose row is listed, and shard 1's
    /// steps on that host stay out of the plan.
    Apart,
    /// As `Apart`, and shard 1's record names no standby, as ahead of a designation: the host that it named
    /// keeps its live, enrolled attach, and the plan holds no designation of shard 1.
    Unnamed,
    /// Shard 1's owner keeps its live attach and is nominated by nobody, so shard 1's fence waits for no host.
    /// Shard 2's own owner holds no entry of the volume, and shard 2's record names shard 1's standby as its
    /// own.
    Own,
    /// As `Apart`, and the live attach of shard 1's standby holds no pair, so that host is none that a
    /// designation can name: it is awaited as the standby that shard 1's record names, and by no other wait.
    Unpaired,
}

struct Crossed {
    cell: Cell,
    /// Shard 1's owner, which stands marked under every role but `Roles::Own`.
    marked: Host,
    standby: Host,
    last: Host,
    roles: Roles,
    /// Shard 2's owner where it holds a live attach of the volume and is another host than shard 1's standby.
    apart: Option<Host>,
    /// The shard whose release of `last` the ticks play: shard 2, or shard 1 for its own release. The other
    /// shard's release of that entry stays out of the plan.
    asking: u32,
}

impl Crossed {
    fn due() -> Self {
        Self::stood(Roles::Shared)
    }

    /// The scene of `due` under `roles`.
    fn stood(roles: Roles) -> Self {
        Self::stood_for(roles, LATER)
    }

    /// The scene of `due` under `roles`, with the release of the shard `asking` due.
    fn stood_for(roles: Roles, asking: u32) -> Self {
        let mut cell = Cell::with(6, LATER, true, super::super::config::bounds());
        cell.fixture.waiting = true;
        cell.run_until(80, |cell| {
            let named = cell.shard(1).standby;
            let enrolled = named.and_then(|named| cell.volume(1).enrolled(named));
            enrolled.is_some() && slot(cell, LATER).is_some()
        });
        let named = cell.shard(1);
        let (marked, standby) = (named.owner, named.standby.unwrap());
        let own = cell.shard(LATER).owner;
        let last = free_host(&cell, &[own]);
        let parted = [Roles::Apart, Roles::Unnamed, Roles::Unpaired];
        let apart = parted.contains(&roles).then_some(own);
        let deposed = roles != Roles::Own;
        let mut census = reconciler_client(cell.store());
        let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
        let moved = rehosted(read.value(), shard(LATER), last).unwrap();
        census.replace(&read, moved).unwrap();
        cell.drops = false;
        cell.fixture.owners_serve = false;
        plant_volume(&cell, 1, |held| {
            if deposed {
                let entry = held.events.iter_mut().rfind(|entry| entry.host == marked);
                entry.unwrap().kind = EventKind::Ended;
                held.push(EventKind::Detach, marked, ERA).unwrap();
            }
            held.push(EventKind::Attach, last, ERA).unwrap();
            let entry = held.events.last_mut().unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(last.get())));
            if let Some(owner) = apart {
                held.push(EventKind::Attach, owner, ERA).unwrap();
                held.events.last_mut().unwrap().instance = Some(instance(owner.get()));
            }
            held.shard = Some(shard(1));
        });
        plant_shard_at(&cell, LATER, |record| {
            let owner = if roles == Roles::Shared { standby } else { own };
            (record.active, record.owner) = (volume(1), owner);
            record.standby = (roles == Roles::Own).then_some(standby);
        });
        if roles == Roles::Unnamed {
            plant_shard_at(&cell, 1, |record| record.standby = None);
        }
        if roles == Roles::Unpaired {
            cell.unenrolled.push(standby.get());
            plant_volume(&cell, 1, |held| {
                held.pairs.retain(|pair| pair.host != standby)
            });
        }
        if deposed {
            unlist(&mut cell, marked);
        }
        if let Some(owner) = apart {
            list(&mut cell, owner);
        }
        let mut crossed = Self {
            cell,
            marked,
            standby,
            last,
            roles,
            apart,
            asking,
        };
        assert!(crossed.cell.volume(1).live(standby).is_some());
        let seq = crossed.cell.volume(1).latest_entry(last).unwrap().0;
        let kept = (shard(asking), volume(1), seq);
        crossed.until(|cell| cell.zone.clean.contains_key(&kept));
        let config = crossed.cell.bounds.config();
        let due = crossed.cell.now_us + config.detach_settle_us;
        while crossed.cell.now_us < due {
            crossed.tick();
        }
        assert!(!crossed.complete(), "a write ahead of the settle time");
        crossed
    }

    fn complete(&self) -> bool {
        self.cell.volume(1).fenced_beside(self.standby).is_ok()
    }

    /// `surveyed` leaves the release of the shard `asking` the one step of the plan that can close `last`, holds
    /// no step of shard 1 on shard 2's owner where that host stands apart, and holds no designation of shard 1
    /// where its record is to name no standby. Shard 1's standby reports its nomination under every role but
    /// `Roles::Own`.
    fn surveyed(&mut self) -> Survey {
        let nominated = self.roles != Roles::Own;
        let entries = nominating(&self.cell, self.standby);
        let entries = |number| {
            if nominated {
                entries(number)
            } else {
                Vec::new()
            }
        };
        let mut survey = self.cell.survey_of(entries);
        let other = Step::ReleaseAttach {
            shard: shard(if self.asking == 1 { LATER } else { 1 }),
            host: self.last,
        };
        let (apart, unnamed) = (self.apart, self.roles == Roles::Unnamed);
        let held_back = |step: &Step| {
            let displaced = match *step {
                Step::End { host, .. } | Step::Detach { host, .. } => Some(host) == apart,
                Step::Designate { .. } => unnamed,
                _ => false,
            };
            step.shard() == shard(1) && displaced
        };
        (survey.edit().plan.steps).retain(|step| *step != other && !held_back(step));
        survey
    }

    fn tick(&mut self) -> (u64, Verdict) {
        let survey = self.surveyed();
        let (at, outcomes) = self.actuated(&survey);
        (at, self.released(&outcomes))
    }

    fn actuated(&mut self, survey: &Survey) -> (u64, Vec<Outcome>) {
        let at = self.cell.now_us;
        let outcomes = self.cell.actuate(survey);
        self.cell.after_actuate();
        (at, outcomes)
    }

    fn released(&self, outcomes: &[Outcome]) -> Verdict {
        let own = Step::ReleaseAttach {
            shard: shard(self.asking),
            host: self.last,
        };
        let ran = outcomes.iter().find(|of| of.step == own);
        ran.unwrap_or_else(|| panic!("no release: {outcomes:?}"))
            .verdict
    }

    fn until(&mut self, done: impl Fn(&Cell) -> bool) -> Vec<(u64, Verdict)> {
        let mut seen = Vec::new();
        for _ in 0..TICKS {
            seen.push(self.tick());
            if done(&self.cell) {
                return seen;
            }
        }
        panic!("no end within {TICKS} ticks: {seen:?}");
    }

    fn sights(&mut self, shown: Shown) -> (u64, Vec<Outcome>) {
        let stray = crate::failover::sim::host(9);
        match shown {
            Shown::MarkedInSurvey => list(&mut self.cell, self.marked),
            Shown::StrayInSurvey => list(&mut self.cell, stray),
            Shown::Nothing | Shown::MarkedInStep | Shown::MarkedInLast => {}
        }
        let survey = self.surveyed();
        match shown {
            Shown::MarkedInStep => list(&mut self.cell, self.marked),
            Shown::MarkedInLast => {
                let clean = attachments(&mut self.cell).clone();
                let mut rows = clean.clone();
                rows.push(row(self.marked));
                let answers = &mut self.cell.fixture.world.faults.answers;
                answers.insert(volume(1), [Ok(clean), Ok(rows)].into());
            }
            Shown::Nothing | Shown::MarkedInSurvey | Shown::StrayInSurvey => {}
        }
        let ran = self.actuated(&survey);
        for host in [self.marked, stray] {
            unlist(&mut self.cell, host);
        }
        ran
    }
}

#[test]
fn a_gone_write_of_another_shard_than_the_volume_names_waits_for_a_clean_last_listing() {
    let each = [
        (Shown::MarkedInSurvey, Verdict::Wait(Reason::Moved)),
        (Shown::MarkedInStep, Verdict::Wait(Reason::Moved)),
        (Shown::MarkedInLast, Verdict::Wait(Reason::Moved)),
        (Shown::StrayInSurvey, Verdict::Alarm(Reason::Foreign)),
    ];
    for (shown, refusal) in each {
        let mut crossed = Crossed::due();
        let config = crossed.cell.bounds.config();
        let settled = config.tick_us + config.detach_settle_us;
        let (from, outcomes) = crossed.sights(shown);
        assert!(!crossed.complete(), "{shown:?}: the last write went out");
        assert_eq!(crossed.released(&outcomes), refusal, "{shown:?}");
        let fence = alarmed(crossed.marked, Reason::Fence);
        let named = |of: &&Outcome| of.step.shard() == shard(1) && fence(of);
        let alarms = usize::from(shown != Shown::StrayInSurvey);
        assert_eq!(outcomes.iter().filter(named).count(), alarms, "{shown:?}");
        let last = crossed.last;
        let mut seen = crossed.until(|cell| cell.volume(1).fenced(last));
        let landed = seen.pop().unwrap();
        assert_eq!(landed, (from + settled, Verdict::Advance), "{shown:?}");
        let settles = |(_, verdict): &(u64, Verdict)| *verdict == Verdict::Wait(Reason::Settling);
        assert!(seen.iter().all(settles), "{shown:?}: {seen:?}");
        assert!(crossed.complete(), "{shown:?}");
        crossed.cell.clean();
    }
}

#[test]
fn a_gone_write_of_another_shard_than_the_volume_names_lands_behind_its_last_listing_when_due() {
    let mut crossed = Crossed::due();
    let before = crossed.cell.fixture.world.events().len();
    let (_, outcomes) = crossed.sights(Shown::Nothing);
    assert_eq!(crossed.released(&outcomes), Verdict::Advance);
    assert!(crossed.complete());
    let events = crossed.cell.fixture.world.events().split_off(before);
    let key = Key::Volume(volume(1));
    let wrote = events.iter().position(|event| *event == Event::Write(key));
    let ahead = &events[..wrote.expect("the gone write")];
    let last = [Event::Read(key), Event::Attachments(volume(1))].map(|wanted| {
        let at = ahead.iter().rposition(|event| *event == wanted);
        at.unwrap_or_else(|| panic!("no {wanted:?}: {ahead:?}"))
    });
    assert!(last[0] < last[1], "{ahead:?}");
    crossed.cell.clean();
}

/// The fence that shard 2's gone write can complete is shard 1's, so the write waits for the row of shard 1's
/// standby, which reads live here, where a listing omits that row alone: the survey's, or else the one that
/// `Reconciler::release_attach` takes last. The write lands once the row is listed again, which the loop's own
/// attach request brings about behind the survey. Under `Roles::Apart`, shard 2's owner is another host than
/// that standby and its row stands in every listing, so the listing that omits the standby's row is not empty,
/// and a wait that asks for the row of shard 2's owner in the standby's place finds it and writes. Under
/// `Roles::Unnamed`, shard 1's record names no standby either, and the write waits all the same for the row of
/// the host whose live attach holds its enrolled pair, the one that shard 1 can name: a wait that takes the
/// standby from shard 1's record, or asks shard 2's owner, writes. Under `Roles::Own`, shard 1's fence waits
/// for nobody, and the write waits by shard 2's own test, as on a volume that names no other shard: its owner
/// holds no live attach of the volume, and its record names the standby whose row the listing omits. A wait
/// that asks shard 1's owner and standby in the place of shard 2's writes. Under `Roles::Unpaired`, the live
/// attach of shard 1's standby holds no pair, so that host is awaited as the standby that shard 1's record names
/// alone: a wait that asks the hosts whose live entry holds its enrolled pair, and not the named standby,
/// writes.
///
/// With `asking` 1 the release is shard 1's own, on the volume that names shard 1, and it waits for the same
/// rows. Under `Roles::Unnamed` the host is one that a designation can name and that no record names: a wait
/// that asks the standby of shard 1's record alone writes under either listing.
///
/// Where the last listing omits the row, the release has taken both scripted answers, the step's point answer
/// and its own last listing, and the tick that lands the mark reads `Advance`.
fn waits_for_the_named_shard_s_standby_row(
    asking: u32,
    surveyed: bool,
    roles: Roles,
    refusal: Verdict,
) {
    use crate::failover::zone_loop::evidence::HostEvidence;
    let mut crossed = Crossed::stood_for(roles, asking);
    let standby = crossed.standby;
    let clean = attachments(&mut crossed.cell).clone();
    // The rows that every listing of the case shows: those of the hosts other than the standby that hold a
    // live attach of the volume.
    let other = match roles {
        Roles::Own => Some(crossed.marked),
        Roles::Shared | Roles::Apart | Roles::Unnamed | Roles::Unpaired => crossed.apart,
    };
    let beside: Vec<String> = other.into_iter().map(row).collect();
    let not_standby = |id: &&String| **id != row(standby);
    let listed: Vec<String> = clean.iter().filter(not_standby).cloned().collect();
    assert_eq!(listed, beside, "{roles:?}: the rows beside the standby's");
    assert!(
        clean.contains(&row(standby)),
        "{roles:?}: the standby's row"
    );
    if surveyed {
        let attached = instance(standby.get());
        crossed.cell.fixture.world.detach(volume(1), attached);
    }
    let survey = crossed.surveyed();
    let view = survey.observation().zone.as_ref().unwrap();
    let read = view.hosts.iter().find(|host| host.entry.host == standby);
    assert_eq!(read.unwrap().verdict, HostEvidence::Live, "the standby");
    let shown = if surveyed { &beside } else { &clean };
    assert_eq!(view.listing(volume(1)).unwrap(), shown, "the survey's rows");
    if !surveyed {
        let answers = &mut crossed.cell.fixture.world.faults.answers;
        answers.insert(volume(1), [Ok(clean), Ok(beside)].into());
    }
    let key = Key::Volume(volume(1));
    let commits = |cell: &Cell| cell.store().0.borrow().commit_count(&key);
    let before = commits(&crossed.cell);
    let (_, outcomes) = crossed.actuated(&survey);
    let wrote = commits(&crossed.cell) - before;
    assert_eq!(wrote, 0, "{roles:?}: a write of the record");
    assert!(!crossed.complete(), "{roles:?}: the fence reads complete");
    assert_eq!(crossed.released(&outcomes), refusal, "{roles:?}");
    if !surveyed {
        let answers = &crossed.cell.fixture.world.faults.answers;
        let left = answers.get(&volume(1)).map_or(0, |queued| queued.len());
        assert_eq!(
            left, 0,
            "{roles:?}: the scripted answers that the tick left"
        );
    }
    // The loop sends an attach request for a standby that a record names. Under `Roles::Unnamed` no record
    // names the host, so the case brings its row back.
    if surveyed && roles == Roles::Unnamed {
        list(&mut crossed.cell, standby);
    }
    let last = crossed.last;
    let seen = crossed.until(|cell| cell.volume(1).fenced(last));
    let landed = seen.last().map(|(_, verdict)| *verdict);
    assert_eq!(landed, Some(Verdict::Advance), "{roles:?}: the retry");
    let shared = roles == Roles::Shared;
    assert_eq!(
        crossed.complete(),
        shared,
        "{roles:?}: the fence behind the row"
    );
    crossed.cell.clean();
}

const CROSSED: [Roles; 5] = [
    Roles::Shared,
    Roles::Apart,
    Roles::Unnamed,
    Roles::Own,
    Roles::Unpaired,
];

#[test]
fn another_shard_s_gone_write_waits_on_a_survey_that_omits_the_named_shard_s_standby() {
    for roles in CROSSED {
        let unlisted = Verdict::Wait(Reason::Unlisted);
        waits_for_the_named_shard_s_standby_row(LATER, true, roles, unlisted);
    }
}

#[test]
fn another_shard_s_gone_write_is_refused_on_a_last_listing_that_omits_the_named_shard_s_standby() {
    for roles in CROSSED {
        let moved = Verdict::Wait(Reason::Moved);
        waits_for_the_named_shard_s_standby_row(LATER, false, roles, moved);
    }
}

#[test]
fn the_named_shard_s_own_gone_write_waits_on_a_survey_that_omits_a_host_that_a_designation_can_name()
 {
    let unlisted = Verdict::Wait(Reason::Unlisted);
    waits_for_the_named_shard_s_standby_row(1, true, Roles::Unnamed, unlisted);
}

#[test]
fn the_named_shard_s_own_gone_write_is_refused_on_a_last_listing_that_omits_a_host_that_a_designation_can_name()
 {
    let moved = Verdict::Wait(Reason::Moved);
    waits_for_the_named_shard_s_standby_row(1, false, Roles::Unnamed, moved);
}

/// The end at a lost host is that host's alone. Shard 1's record names no standby, and two hosts hold a live
/// attach with its enrolled pair: the one that the record named, which reads lost behind some ticks and whose
/// row is gone, and shard 2's owner, which reads live. Shard 1's own release of the last host waits `Unlisted`
/// while the first host still reads live. On the tick that reads that host lost the mark is written under a
/// last listing that omits its row and shows the second host's, and where the tick's own listings omit the
/// second host's row as well the call refuses and the entry is not marked. A wait that asks the standby of
/// shard 1's record alone writes on the first tick, and one that a lost host ends for every host writes beside
/// the second host.
///
/// Shard 2's release under `Roles::Own` plays the same on the volume that names shard 1: shard 1's owner keeps
/// its live attach, so shard 1's fence waits for nobody and shard 2's own fence alone waits. The lost host is
/// the standby that both records name, and the second host is shard 1's owner.
fn leaves_out_a_lost_host_and_waits_for_a_second_one(roles: Roles, asking: u32) {
    use crate::failover::zone_loop::evidence::HostEvidence;
    for omitted in [false, true] {
        let mut crossed = Crossed::stood_for(roles, asking);
        let (marked, first, last) = (crossed.marked, crossed.standby, crossed.last);
        let second = crossed.apart.unwrap_or(marked);
        let held = crossed.cell.volume(1);
        let named = |host: Host| held.enrolled(host).is_some() && held.live(host).is_some();
        assert!(
            named(first) && named(second),
            "the hosts a designation can name"
        );
        let attached = instance(first.get());
        crossed.cell.fixture.world.detach(volume(1), attached);
        crossed.cell.lose(first.get());
        let kept = [marked, first, last, second];
        let hosts = (1..=6).filter_map(Host::new);
        for other in hosts.filter(|host| !kept.contains(host)) {
            crossed.cell.drain(other);
        }
        let config = crossed.cell.bounds.config();
        let rounds = 2 * config.detach_settle_us / config.tick_us;
        let mut seen = Vec::new();
        for _ in 0..rounds {
            let survey = crossed.surveyed();
            if omitted {
                let mut rows = attachments(&mut crossed.cell).clone();
                rows.retain(|id| *id != row(second));
                let answers = &mut crossed.cell.fixture.world.faults.answers;
                answers.insert(volume(1), vec![Ok(rows); 2].into());
            }
            let view = survey.observation().zone.as_ref().unwrap();
            let read = view.hosts.iter().find(|host| host.entry.host == first);
            let lost = read.unwrap().verdict == HostEvidence::Lost;
            let (_, outcomes) = crossed.actuated(&survey);
            seen.push((lost, crossed.released(&outcomes)));
            if lost {
                break;
            }
        }
        let waits = |(_, verdict): &(bool, Verdict)| *verdict == Verdict::Wait(Reason::Unlisted);
        let (end, ahead) = seen.split_last().unwrap();
        assert!(ahead.iter().all(waits), "omitted {omitted}: {seen:?}");
        let landed = crossed.cell.volume(1).fenced(last);
        let wanted = match omitted {
            true => (Verdict::Wait(Reason::Moved), false),
            false => (Verdict::Advance, true),
        };
        assert_eq!((*end, landed), ((true, wanted.0), wanted.1), "{seen:?}");
        let named = (roles == Roles::Own).then_some(first);
        assert_eq!(crossed.cell.shard(1).standby, named);
        crossed.cell.clean();
    }
}

#[test]
fn the_named_shard_s_own_gone_write_leaves_out_a_lost_host_and_waits_for_a_second_one() {
    leaves_out_a_lost_host_and_waits_for_a_second_one(Roles::Unnamed, 1);
}

#[test]
fn another_shard_s_gone_write_leaves_out_a_lost_host_while_the_named_shard_s_fence_waits_for_nobody()
 {
    leaves_out_a_lost_host_and_waits_for_a_second_one(Roles::Own, LATER);
}

/// A lost standby of the named shard ends no wait under the asking shard. Shard 1's standby reads lost, its row
/// is gone, and every other host drains, so the loop names no other standby. With the whole plan, shard 2's
/// release of the last host waits `Unlisted` on every tick, and shard 1's own release of the same entry, which
/// keeps the end at a lost standby, writes the mark while shard 1's record still names that standby.
#[test]
fn a_lost_standby_of_the_named_shard_holds_another_shard_s_gone_write_and_its_own_release_lands() {
    use crate::failover::zone_loop::evidence::HostEvidence;
    let mut crossed = Crossed::due();
    let (marked, standby, last) = (crossed.marked, crossed.standby, crossed.last);
    let attached = instance(standby.get());
    crossed.cell.fixture.world.detach(volume(1), attached);
    crossed.cell.lose(standby.get());
    let roles = [marked, standby, last];
    let hosts = (1..=6).filter_map(Host::new);
    for other in hosts.filter(|host| !roles.contains(host)) {
        crossed.cell.drain(other);
    }
    let config = crossed.cell.bounds.config();
    let rounds = 2 * config.detach_settle_us / config.tick_us;
    let own = |number: u32| Step::ReleaseAttach {
        shard: shard(number),
        host: last,
    };
    let mut landed = None;
    for tick in 0..rounds {
        let entries = nominating(&crossed.cell, standby);
        let survey = crossed.cell.survey_of(entries);
        let view = survey.observation().zone.as_ref().unwrap();
        let read = view.hosts.iter().find(|host| host.entry.host == standby);
        let lost = read.unwrap().verdict == HostEvidence::Lost;
        let (_, outcomes) = crossed.actuated(&survey);
        let ran = |step: Step| outcomes.iter().find(|of| of.step == step);
        let asking = ran(own(LATER)).map(|of| of.verdict);
        let waits = Some(Verdict::Wait(Reason::Unlisted));
        assert_eq!(asking, waits, "tick {tick}, lost {lost}: {outcomes:?}");
        if crossed.cell.volume(1).fenced(last) {
            landed = Some((lost, ran(own(1)).map(|of| of.verdict)));
            break;
        }
    }
    let by_the_named_shard = Some((true, Some(Verdict::Advance)));
    assert_eq!(landed, by_the_named_shard, "the mark and its writer");
    assert_eq!(crossed.cell.shard(1).standby, Some(standby));
    crossed.cell.clean();
}

/// A survey that lags behind the provider holds no gone write that the tick's own listings let end. The scene
/// is `Crossed::due` with the whole plan: shard 2's release of the last host under its census slot, on the
/// volume that names shard 1, and shard 1's own release of the same entry. On every tick the survey's listing
/// omits the row of shard 1's standby, which holds its live, enrolled attach and reads live. Where each point
/// answer of the tick shows that row, shard 2's release writes the mark on the first tick, as it does with no
/// wait for the named shard's hosts at all: the waits that stand beside shard 2's own test take the tick's
/// point answer, and `Reconciler::release_attach` takes its own last listing behind it. Shard 1's own test
/// stays on the survey, so shard 1's release writes nothing. Where the point answers omit the row as well,
/// both releases wait on every tick and the entry is not marked. A step that holds the added waits to the
/// survey alone never writes in the first half, and one that drops them writes in the second.
#[test]
fn a_gone_write_under_another_shard_s_name_takes_the_tick_s_point_answer_where_the_survey_lags() {
    for shown in [true, false] {
        let mut crossed = Crossed::due();
        let (standby, last) = (crossed.standby, crossed.last);
        let clean = attachments(&mut crossed.cell).clone();
        assert!(clean.contains(&row(standby)), "the standby's row");
        let own = |number: u32| Step::ReleaseAttach {
            shard: shard(number),
            host: last,
        };
        let config = crossed.cell.bounds.config();
        let rounds = 2 * config.detach_settle_us / config.tick_us;
        let mut seen = Vec::new();
        for _ in 0..rounds {
            let attached = instance(standby.get());
            crossed.cell.fixture.world.detach(volume(1), attached);
            let entries = nominating(&crossed.cell, standby);
            let survey = crossed.cell.survey_of(entries);
            let view = survey.observation().zone.as_ref().unwrap();
            let surveyed = view.listing(volume(1)).unwrap();
            assert!(!surveyed.contains(&row(standby)), "the survey's rows");
            if shown {
                let answers = &mut crossed.cell.fixture.world.faults.answers;
                answers.insert(volume(1), vec![Ok(clean.clone()); 8].into());
            }
            let (_, outcomes) = crossed.actuated(&survey);
            crossed.cell.fixture.world.faults.answers.remove(&volume(1));
            let ran = |step: Step| outcomes.iter().find(|of| of.step == step);
            let verdicts = [LATER, 1].map(|number| ran(own(number)).map(|of| of.verdict));
            seen.push((verdicts[0], verdicts[1]));
            if crossed.cell.volume(1).fenced(last) {
                break;
            }
        }
        let unlisted = Some(Verdict::Wait(Reason::Unlisted));
        let writes =
            |(_, named): &(Option<Verdict>, Option<Verdict>)| *named == Some(Verdict::Advance);
        assert!(!seen.iter().any(writes), "shard 1's own release: {seen:?}");
        let asking: Vec<Option<Verdict>> = seen.iter().map(|(asking, _)| *asking).collect();
        let landed = crossed.cell.volume(1).fenced(last);
        match shown {
            true => assert_eq!((asking, landed), (vec![Some(Verdict::Advance)], true)),
            false => assert_eq!((asking, landed), (vec![unlisted; rounds as usize], false)),
        }
        crossed.cell.clean();
    }
}
