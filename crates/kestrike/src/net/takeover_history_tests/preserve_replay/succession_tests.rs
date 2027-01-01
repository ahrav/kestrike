//! The replay's steps of loss, takeover, fence, recovery, repeated landing and damage: the takeover histories' world
//! over the store and the media that the first tenure leaves, and each successor's takeover and warm load on it.

use std::collections::BTreeSet;

use super::super::deposed_commands::Windowed;
use super::super::{
    Answer, BODY, Event, METADATA, Serving, Source, World, content, fence_ahead, first, serve,
};
use super::{Driver, Filled, KEYS, Replay, State, budget, holds};
use crate::failover::evidence::Pair;
use crate::failover::records::Host;
use crate::failover::restart::{Failed, LocalSource, Restarted};
use crate::failover::takeover::Check;
use crate::failover::takeover::tests::takeover_of;
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::owner_fixture::reserve_at;
use crate::storage::page_coverage::Fencing;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Store, Version};
use crate::storage::store_tests::{page, shard, stored};
use crate::storage::warm_sim::{TenureA, block_unit, checkpoint_entries, layout, object_key};
use crate::storage::{FillReserveError, HeldCause, MetadataOutcome};

use super::tenure_tests::Tenure;

/// What a run holds between two steps.
pub(super) struct Scene<'s, 'a> {
    /// The first tenure, until its loss.
    pub(super) tenure: Option<Tenure<'s, 'a>>,
    /// The world over the first tenure's store and media, from the first step that needs one on.
    pub(super) world: Option<World>,
    /// What a successor's takeover returned, until its loss or its attach.
    taken: Option<Restarted>,
    /// The pair of the last successor that was stopped ahead of its preempt, which stays registered.
    stopped: Option<Pair>,
    /// Another driver fenced the coverage pages, so the world takes them as they stand.
    paged: bool,
}

impl<'s, 'a> Scene<'s, 'a> {
    pub(super) fn new(tenure: Tenure<'s, 'a>, paged: bool) -> Self {
        Self {
            tenure: Some(tenure),
            world: None,
            taken: None,
            stopped: None,
            paged,
        }
    }

    /// The first tenure, ahead of its loss.
    pub(super) fn first(&mut self) -> Result<&mut Tenure<'s, 'a>, String> {
        (self.tenure.as_mut()).ok_or_else(|| "a step of the lost first tenure".into())
    }

    /// The model's phase by who stands: a tenure over its volume, a successor whose takeover ended and which attached no
    /// volume, or neither.
    pub(super) fn stands(&self) -> &'static str {
        match (&self.tenure, &self.taken) {
            (Some(_), _) => "serving",
            (None, Some(_)) => "fenced",
            (None, None) => "lost",
        }
    }

    /// The world, which the first call builds: the checkpoint the store names is its seeded cut, and the writes the
    /// first tenure's device executed are the ones it lands again.
    fn world(&mut self) -> Result<&mut World, String> {
        if self.world.is_none() {
            let tenure = self.first()?;
            let named = stored(&tenure.records).1.checkpoint;
            let named = named.ok_or("the store names no checkpoint to build a world on")?;
            let media = tenure.dev.control.shared_media();
            let entries = checkpoint_entries(tenure.storage, &media, (shard(), named));
            let a = TenureA {
                media,
                entries,
                named,
                attempts: tenure.dev.control.attempts(),
                // No history of a world reads the capturing tenure's own counts.
                writer: (0, 0),
                absent: 0,
            };
            let records = tenure.records.clone();
            let world = match self.paged {
                true => World::over_fenced(a, records, false, |_| None),
                false => World::over(a, records, false, |_| None),
            };
            self.world = Some(world);
        }
        self.world.as_mut().ok_or_else(|| "no world".into())
    }

    /// The fencing that a successor's takeover returned, until its loss or its attach.
    pub(super) fn fencing(&self) -> Option<&Fencing> {
        self.taken.as_ref().map(Restarted::fencing)
    }

    /// Drops the first tenure with its volume and its device, or the successor that ended its takeover.
    pub(super) fn lose(&mut self) -> Result<(), String> {
        if self.tenure.is_some() {
            self.world()?;
            self.tenure = None;
            return Ok(());
        }
        holds("loss of no tenure", self.taken.take().is_some())
    }
}

/// The pair of `host`'s local record.
fn pair_of(world: &World, host: Host) -> Option<Pair> {
    world.host(host).1.local().ok().map(|local| local.pair())
}

/// Ends the registration of `pair` in the shared reservation, as no step of a trace does.
fn unregister(world: &World, pair: Option<Pair>) {
    let mut reservation = world.reservation.borrow_mut();
    (reservation.entries).retain(|entry| Some(entry.pair) != pair);
}

/// The pair that holds the shared reservation, and each registered pair.
fn registrants(world: &World) -> (Option<Pair>, Vec<Pair>) {
    let reservation = world.reservation.borrow();
    let holder = reservation.entries.iter().find(|entry| entry.holder);
    let pairs = reservation.entries.iter().map(|entry| entry.pair).collect();
    (holder.map(|entry| entry.pair), pairs)
}

impl Replay<'_> {
    /// Damages the unit that the last fill of model unit `unit` took.
    pub(super) fn corrupt(&mut self, scene: &mut Scene<'_, '_>, unit: i64) -> Result<(), String> {
        let filled = self.fills.values().rev().find(|filled| filled.unit == unit);
        let filled = filled.ok_or("damage of a unit that no fill took")?;
        let at = filled.fact.device_unit as u32;
        let world = scene.world()?;
        if !self.drops("corrupt") {
            world.corrupt(at);
        }
        Ok(())
    }

    /// Lands model write `w`: a fill's payload write again, or, while the first tenure stands, the one removal record
    /// whose block waits for its first landing, its completion left out.
    pub(super) fn land(&mut self, scene: &mut Scene<'_, '_>, w: i64) -> Result<(), String> {
        if let Some(filled) = self.fills.get(&w) {
            let landed = scene.world()?.land_again(filled.fact.device_unit as u32);
            return holds("land: the unit's one write", landed == 1);
        }
        holds("land of no write", self.removals.contains_key(&w))?;
        scene.first()?.dev.land_waiting()
    }

    /// The takeover of the record's standby, or of the fresh host the reconciler designates where the record names none,
    /// behind the fence of the owner that a standby's takeover waits on, which must write the record. It compares the
    /// model state `after` once the takeover's record write is acknowledged and its preempt not issued. Where `fenced` it
    /// then goes on through its preempt, which must end the holder's registration and no other, and the fence of each
    /// coverage page; otherwise the successor is lost there and must leave the holder and each registration. The takeover
    /// reaches the store that `open` gives over the world's.
    pub(super) fn take_over<S: Store>(
        &mut self,
        scene: &mut Scene<'_, '_>,
        after: &State,
        fenced: bool,
        open: impl FnOnce(&World) -> S,
    ) -> Result<(), String> {
        let stopped = !fenced || self.drops("fence");
        let world = scene.world.as_mut().ok_or("a takeover ahead of a loss")?;
        if stored(&world.records).1.standby.is_none() {
            world.designate_fresh();
        }
        let standby = stored(&world.records).1.standby;
        let host = standby.ok_or("a takeover by no standby")?;
        let ahead = stored(&world.records).0;
        fence_ahead(&world.records, world.shard, host);
        let fence = stored(&world.records).0 > ahead;
        holds("the lost owner's fence writes no record", fence)?;
        let scene_ahead = &*scene;
        let world = scene_ahead.world.as_ref().ok_or("no world")?;
        if self.driver == (Driver::StoppedEnded { inside: false }) {
            unregister(world, scene_ahead.stopped);
        }
        let (card, local) = world.host(host);
        let (holder, mut pairs) = registrants(world);
        let mut differs = None;
        let mut window = || {
            differs = self.agree(scene_ahead, after).err();
            if stopped || differs.is_some() {
                return Err(Failed(None));
            }
            if self.driver == (Driver::StoppedEnded { inside: true }) {
                unregister(world, scene_ahead.stopped);
            }
            Ok(())
        };
        let mut device = Windowed {
            card,
            window: &mut window,
        };
        let path = takeover_of(&world.records, host);
        let mut client = Client::open(open(world), MemLog::default());
        let client = client
            .as_mut()
            .map_err(|error| format!("store client {error:?}"))?;
        let taken = path.run(client, &local, &mut device);
        if let Some(differs) = differs {
            return Err(differs);
        }
        let own = pair_of(world, host);
        let (now, mut left) = registrants(world);
        let taken = match taken {
            Ok(taken) if !stopped => taken,
            Err(refused) if stopped && refused.check == Check::Preempt(Failed(None)) => {
                let kept = pairs.iter().all(|pair| left.contains(pair));
                holds("registrants", now == holder && kept)?;
                scene.stopped = own;
                return Ok(());
            }
            ended => return Err(format!("takeover {:?}", ended.map(drop))),
        };
        let stays = scene.stopped.is_none_or(|pair| left.contains(&pair));
        pairs.retain(|pair| Some(*pair) != holder && Some(*pair) != own);
        left.retain(|pair| Some(*pair) != own);
        holds("registrants", now == own && left == pairs && stays)?;
        let fence = taken.session().get();
        let mut pages = 0..stored(&world.records).1.pages.get();
        let fenced = pages.all(|at| page(&world.records, at).fence == fence);
        holds("page fences", fenced)?;
        scene.taken = Some(taken);
        Ok(())
    }

    /// The successor's open, attach and activation, and a client's read of each key. It compares the model state `after`
    /// while the successor serves, its storage and its load's report as they stand ahead of the first read. It returns what
    /// `behind` returns over the tenure as it serves.
    pub(super) fn recover<T>(
        &mut self,
        scene: &mut Scene<'_, '_>,
        after: &State,
        behind: impl FnOnce(&mut Serving<'_>) -> T,
    ) -> Result<T, String> {
        self.unseen = false;
        let taken = scene.taken.take();
        let taken = taken.ok_or("recover: no session to attach under")?;
        let world = scene.world.as_mut().ok_or("no world")?;
        let (known, session) = (taken.read().version(), taken.session().get());
        let named = taken.read().value().checkpoint;
        let possible = PossiblyNamed::new((shard(), session), layout(), named);
        serve(world, taken, Source::Named, |world, serving, outcome| {
            if outcome != MetadataOutcome::Open {
                return Err(format!("recover {outcome:?}"));
            }
            // The load leaves out an entry that the fenced coverage covers and holds its unit until a Publish of its tenure
            // replaces the checkpoint that names the entry. Apart from that, each warm load holds every fill until its
            // tenure's suffix log opens, which no step here does.
            let omitted = after.covered.difference(&after.recovered);
            let omitted: Option<Vec<&Filled>> = omitted.map(|w| self.fills.get(w)).collect();
            let omitted = omitted.ok_or("recover: an omitted entry of no fill")?;
            self.left = omitted
                .iter()
                .map(|filled| filled.fact.device_unit)
                .collect();
            self.compared += 1;
            if self.driver == Driver::ReplacedEarly {
                serving.owner.replaced();
            }
            self.recovered_agree(world, serving, (&possible, known), after)?;
            if self.names.paged {
                self.held_agrees(serving, after)?;
                let (metadata, body) = (METADATA as usize, BODY as usize);
                for k in KEYS {
                    let (key, version) = (object_key((self.names.object)(k)), self.names.version);
                    let fill = reserve_at(serving.storage, &key, version, metadata, body);
                    let held = matches!(fill, Err(FillReserveError::Bootstrapping));
                    holds("recover: a fill under the hold", held)?;
                    // A later fill of the key waits for the refused one's record.
                    let served = serving.storage.service_fills_of(&key, 8, &mut budget());
                    served.map_err(|error| format!("recover: fill service {error:?}"))?;
                }
                // The reads and the fill service above ended neither hold, so the call below does.
                self.held_agrees(serving, after)?;
                // The driver gives the word that the duties give behind a committed Publish. The successor has made no
                // Publish.
                if self.driver != Driver::ReplacedDropped {
                    serving.owner.replaced();
                }
                holds(
                    "recover: a standing hold",
                    serving.owner.fills_held().is_none(),
                )?;
                let awaits = serving.owner.awaits_publish();
                holds("recover: still awaits a Publish", !awaits)?;
                self.left.clear();
                let returned = self.recovered_agree(world, serving, (&possible, known), after);
                returned.map_err(|error| format!("behind the word of a Publish: {error}"))?;
            }
            Ok(behind(serving))
        })
    }

    /// The holds of a load ahead of the word of a Publish: every fill's, whose cause is the suffix log that has yet to
    /// open, and that of the units of the entries it left out, which waits for the word where the load left one out.
    fn held_agrees(&self, serving: &Serving<'_>, after: &State) -> Result<(), String> {
        let cause = serving.owner.fills_held().map(|held| held.cause);
        holds("recover: the hold on fills", cause == Some(HeldCause::Tail))?;
        let waits = serving.owner.awaits_publish() == !self.left.is_empty();
        holds("recover: the units that wait for a Publish", waits)?;
        self.extents_agree((serving.storage, serving.owner.certified_to()), after)
    }

    /// The successor's loaded state, its reads and the shared store against the model's state behind `recover`.
    fn recovered_agree(
        &mut self,
        world: &mut World,
        serving: &mut Serving<'_>,
        (possible, known): (&PossiblyNamed, Version),
        after: &State,
    ) -> Result<(), String> {
        let loaded = (serving.storage, serving.owner.certified_to());
        let installed = self.tenure_agrees(loaded, possible, after);
        let installed = installed.and_then(|()| self.load_agrees(serving, after));
        self.reads_agree(world, serving, after)?;
        installed?;
        self.kept_agrees(Some(known), after)?;
        self.landed_agree(after)?;
        self.world_agrees(Some(world), "serving", after)
    }

    /// The removal records whose block stands on the media against the model's: its `recover` takes each of them for
    /// durable and leaves none pending.
    fn landed_agree(&self, st: &State) -> Result<(), String> {
        let landed = self.removals.iter();
        let landed = landed.filter(|(_, (_, lsn))| !self.blank(block_unit(*lsn)));
        let landed = landed.map(|(t, _)| t);
        let agrees = st.tombs.iter().eq(landed) && st.pend_tomb.is_empty();
        holds("removal records", agrees)
    }

    /// The keys whose read a client gets whole against the model's recovered entries, and those whose read ends with the
    /// owner's integrity failure and no byte against its lost ones, each entry's key as the model's record of its write
    /// names it. Every other key misses.
    fn reads_agree(
        &self,
        world: &mut World,
        serving: &mut Serving<'_>,
        st: &State,
    ) -> Result<(), String> {
        let (mut served, mut failed) = (BTreeSet::new(), BTreeSet::new());
        for key in KEYS {
            let n = (self.names.object)(key);
            serving.read(world, n, &[first(n)]);
            match world.events.last() {
                Some(Event::Read { answer, .. }) => match answer {
                    Answer::Hit(_, bytes) if *bytes == content(n, first(n)) => {
                        served.insert(key);
                    }
                    Answer::Unreadable(_) => {
                        failed.insert(key);
                    }
                    Answer::Missing => {}
                    _ => return Err(format!("read of key {key}")),
                },
                _ => return Err(format!("no read of key {key}")),
            }
        }
        let keys = |entries: &BTreeSet<i64>| -> Option<BTreeSet<i64>> {
            let key = |w: &i64| {
                let filled = self.fills.get(w)?;
                let write = st.write(*w, ("payload", filled.unit))?;
                (write.key == filled.key).then_some(write.key)
            };
            entries.iter().map(key).collect()
        };
        let recovered = keys(&st.recovered).as_ref() == Some(&served);
        holds(&format!("recovered entries, {served:?} read"), recovered)?;
        let lost = keys(&st.lost).as_ref() == Some(&failed);
        holds(&format!("lost entries, {failed:?} fail"), lost)
    }

    /// The load's own report: it installed the entries the model recovers and the ones it counts lost, and it counts no
    /// failed unit and no damaged suffix, for a damaged payload unit as well.
    fn load_agrees(&self, serving: &Serving<'_>, st: &State) -> Result<(), String> {
        let warm = serving.owner.recovery_report().warm;
        let installed = st.recovered.union(&st.lost).count() as u64;
        let report = (warm.installed, warm.failed_units, warm.suffix_damage);
        holds("load report", report == (installed, 0, 0))?;
        let omitted = st.covered.difference(&st.recovered).count() as u64;
        holds("omitted entries", warm.omitted == omitted)
    }

    /// The model's phase against who `stands`, or `bumped` where the record's owner does not hold the shared
    /// reservation, and the model's damaged units against the world's damage rows with no repair behind them. Ahead of a
    /// world the first tenure serves and nothing is damaged.
    pub(super) fn world_agrees(
        &self,
        world: Option<&World>,
        stands: &str,
        st: &State,
    ) -> Result<(), String> {
        let holds_shard = world.is_none_or(|world| {
            let owner = pair_of(world, stored(&world.records).1.owner);
            owner.is_some() && registrants(world).0 == owner
        });
        let phase = if holds_shard { stands } else { "bumped" };
        holds("phase", st.phase == phase)?;
        let damaged = world.iter().flat_map(|world| {
            let whole = |unit: u32| world.repairs.contains(&(unit, world.damage_rows(unit)));
            world.damaged().filter(move |unit| !whole(*unit))
        });
        let model = |unit: u32| {
            let mut fills = self.fills.values().rev();
            let took = fills.find(|filled| filled.fact.device_unit == u64::from(unit));
            took.map(|filled| filled.unit)
        };
        let damaged: Option<BTreeSet<i64>> = damaged.map(model).collect();
        holds("damage rows", damaged.as_ref() == Some(&st.corrupted))
    }
}
