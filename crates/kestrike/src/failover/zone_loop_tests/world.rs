use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, ListedLayout, Provider, SettleError};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::records::{
    AttachmentEvent, EventKind, Host, Layout, LayoutRefusal, Namespace, Record, ShardRecord,
    VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::MAX_LEN;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::evidence::{Instance, VolumeCondition};
use crate::failover::zone_loop::sources::{
    AttachRefusal, AttachReply, Attacher, Delivery, DetachReply, Elapsed, InstanceSource,
    ListedVolume, ReportSource, RequestSink, Unreachable, VolumeSource, Witness,
};
use crate::storage::store::sim::Shared;
use crate::storage::store::{AT_ONCE, Item, Key, Outcome, Store, Unavailable, Write};

/// Each `Event` represents one request to `World` or a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Report(Host),
    Instances,
    Volumes,
    Attachments(VolumeId),
    Attach(VolumeId, InstanceId),
    Detach(VolumeId, InstanceId),
    Read(Key),
    Write(Key),
}

/// `Log` records `World` and store requests in arrival order.
pub(crate) type Log = Rc<RefCell<Vec<Event>>>;

/// A host's enrollment check of one zone double: its attachment listings reach the double, which logs each in
/// [`World::enrollments`] under the check's host.
pub(crate) struct EnrollmentCheck<'a> {
    world: &'a mut World,
    host: Host,
}

impl ControlPlane for EnrollmentCheck<'_> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let at = self.world.log.borrow().len();
        self.world.enrollments.push((at, self.host, *volume));
        self.world.listing(*volume)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Faults {
    pub(crate) reports: BTreeSet<Host>,
    pub(crate) instances: bool,
    pub(crate) volumes: bool,
    pub(crate) attachments: bool,
    pub(crate) unlisted: BTreeSet<VolumeId>,
    /// The replies of the next attach requests, in order; a request past the list attaches and is accepted.
    pub(crate) attach: VecDeque<AttachFault>,
    /// The replies of the next detach requests, in order; a request past the list detaches and is accepted.
    pub(crate) detach: VecDeque<DetachFault>,
    /// Listings return `Err(Unlisted)` when `attachments` is true or `unlisted` contains the volume. Otherwise, each
    /// listing consumes the volume's next queued reply or looks up the row if the queue is empty.
    pub(crate) listings: BTreeMap<VolumeId, VecDeque<Vec<String>>>,
    /// When the volume's `answers` queue is nonempty, an attachment listing consumes its oldest entry before checking
    /// other attachment faults.
    pub(crate) answers: BTreeMap<VolumeId, VecDeque<Result<Vec<String>, Unlisted>>>,
    /// When `volumes` is false and `surveys` is nonempty, a zone volume listing consumes the oldest `surveys` entry and
    /// returns it in place of `World::volumes`.
    pub(crate) surveys: VecDeque<Vec<ListedVolume>>,
    /// A callback the double runs once, behind its next attachment listing of the hook's volume.
    pub(crate) listed: Option<ListingHook>,
    pub(crate) detached: Option<ListingHook>,
    /// The sightings `VolumeSource::sighted` takes behind a volume listing that `volumes` refuses.
    pub(crate) sightings: Vec<(VolumeId, Vec<String>)>,
    /// `InstanceSource::late` returns the first flag; `VolumeSource::late` returns the second.
    pub(crate) late: (bool, bool),
    pub(crate) reshaped: Option<fn(&mut Answers)>,
}

pub(crate) type Answers = Vec<Result<Option<Vec<u8>>, Unreachable>>;

/// A volume and the callback [`Faults::listed`] runs behind that volume's next attachment listing.
pub(crate) struct ListingHook(pub(crate) VolumeId, pub(crate) Box<dyn FnOnce()>);

impl std::fmt::Debug for ListingHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ListingHook").field(&self.0).finish()
    }
}

/// A scripted detach reply: an unknown reply after a detach that `detached` says landed or did not, or an accepted
/// detach whose instance the listing keeps showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetachFault {
    Unknown { detached: bool },
    Lingers,
}

/// A scripted attach reply. `Refuse` preserves attachment state and returns `Refused(AttachRefusal::Other)`. For
/// `Unknown`, `attached` specifies whether the attach takes effect. `Unlanded` preserves attachment state and returns
/// `Accepted`. `Listed` attaches and returns `AlreadyListed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachFault {
    Refuse,
    Unknown { attached: bool },
    Unlanded,
    Listed,
}

/// The capacity a listing of the double gives a volume unless the test sets another: 16 TiB in units of
/// `storage::IO_UNIT` bytes, which holds a prefix of up to `UNITS - storage::PAYLOAD_UNIT_MIN` units.
pub(crate) const UNITS: u64 = 1 << 32;

/// `World` shares zone state across host reports, instance listings, volume listings, and per-volume attachment
/// listings.
pub(crate) struct World {
    pub(crate) zone: Zone,
    pub(crate) instances: Vec<Instance>,
    pub(crate) volumes: Vec<ListedVolume>,
    pub(crate) reports: BTreeMap<Host, Vec<u8>>,
    pub(crate) faults: Faults,
    pub(crate) log: Log,
    /// Each attachment listing that reached the double through [`World::enrollment_check`], in arrival order: the
    /// request's position in `log`, the check's host and the listed volume.
    pub(crate) enrollments: Vec<(usize, Host, VolumeId)>,
    /// The store the order checks `check_entered`, `check_dropped` and `check_issued` read, when the test sets one.
    pub(crate) store: Option<Shared>,
    /// Each request whose order check fails, whether or not the request lands: an attach [`World::check_entered`]
    /// refuses, a detach [`World::check_dropped`] refuses and a create [`World::check_issued`] refuses.
    pub(crate) breaks: Vec<String>,
    /// The volume provider. A volume it creates lists available with no attachment.
    pub(crate) provider: Provisioner,
    /// Each planned request handed to the sink, with its host.
    pub(crate) requests: Vec<(Host, [u8; REQUEST_LEN])>,
    /// The replies of the next deliveries, oldest first; a delivery past the queue reads `Delivered`.
    pub(crate) deliveries: std::collections::VecDeque<Delivery>,
    pub(crate) clock: Rc<std::cell::Cell<Option<u64>>>,
    pub(crate) cost_us: Rc<std::cell::Cell<u64>>,
    pub(crate) report_us: u64,
}

pub(crate) struct Standing(pub(crate) u64, pub(crate) Rc<std::cell::Cell<Option<u64>>>);

impl Elapsed for Standing {
    fn elapsed_us(&mut self) -> Option<u64> {
        self.1.get().map(|stood| self.0.saturating_add(stood))
    }
}

impl RequestSink for World {
    fn deliver(&mut self, host: Host, request: &[u8; REQUEST_LEN]) -> Delivery {
        self.requests.push((host, *request));
        self.deliveries.pop_front().unwrap_or(Delivery::Delivered)
    }
}

impl World {
    pub(crate) fn new(zone: Zone) -> Self {
        Self {
            zone,
            instances: Vec::new(),
            volumes: Vec::new(),
            reports: BTreeMap::new(),
            faults: Faults::default(),
            log: Log::default(),
            enrollments: Vec::new(),
            store: None,
            breaks: Vec::new(),
            provider: Provisioner::default(),
            requests: Vec::new(),
            deliveries: std::collections::VecDeque::new(),
            clock: Rc::new(std::cell::Cell::new(Some(0))),
            cost_us: Rc::default(),
            report_us: 0,
        }
    }

    pub(crate) fn events(&self) -> Vec<Event> {
        self.log.borrow().clone()
    }

    fn record(&self, event: Event) {
        self.log.borrow_mut().push(event);
    }

    /// A handle through which host `host`'s enrollment check lists attachments, each listing logged as its call.
    pub(crate) fn enrollment_check(&mut self, host: Host) -> EnrollmentCheck<'_> {
        EnrollmentCheck { world: self, host }
    }

    /// The enrollment-check listings of `log`'s positions `from..to`, as the listing host and volume.
    pub(crate) fn enrollment_checks(
        &self,
        from: usize,
        to: Option<usize>,
    ) -> Vec<(Host, VolumeId)> {
        let to = to.unwrap_or(self.log.borrow().len());
        let inside = |(at, _, _): &&(usize, Host, VolumeId)| (from..to).contains(at);
        let checks = self.enrollments.iter().filter(inside);
        checks.map(|(_, host, volume)| (*host, *volume)).collect()
    }

    /// One attachment listing of `volume`, logged at the end of `log`.
    fn listing(&mut self, volume: VolumeId) -> Result<Vec<String>, Unlisted> {
        let listed = self.listed_now(volume);
        let due = matches!(&self.faults.listed, Some(ListingHook(at, _)) if *at == volume);
        if let Some(ListingHook(_, then)) = self.faults.listed.take_if(|_| due) {
            then();
        }
        listed
    }

    fn listed_now(&mut self, volume: VolumeId) -> Result<Vec<String>, Unlisted> {
        self.record(Event::Attachments(volume));
        let queued = self.faults.answers.get_mut(&volume);
        if let Some(answer) = queued.and_then(VecDeque::pop_front) {
            return answer;
        }
        let answer = self.next_listing(volume);
        if answer.is_ok()
            && let Some(scripted) = self.faults.listings.get_mut(&volume)
        {
            scripted.pop_front();
        }
        answer
    }

    /// `next_listing` previews the result of `listing(volume)`, preserving the event log and the scripted reply
    /// queue.
    pub(crate) fn next_listing(&self, volume: VolumeId) -> Result<Vec<String>, Unlisted> {
        let queued = self.faults.answers.get(&volume).and_then(VecDeque::front);
        if let Some(answer) = queued {
            return answer.clone();
        }
        if self.faults.attachments || self.faults.unlisted.contains(&volume) {
            return Err(Unlisted);
        }
        let scripted = self.faults.listings.get(&volume).and_then(VecDeque::front);
        if let Some(scripted) = scripted {
            return Ok(scripted.clone());
        }
        let listed = self.volumes.iter().find(|listed| listed.volume == volume);
        let in_use = |listed: &ListedVolume| {
            use crate::failover::zone_loop::evidence::ListedVolumeState::InUse;
            listed.condition.state == InUse
        };
        // As the EC2 adapter lists it, a row `in-use` with no attachment record holds one unreadable entry.
        listed
            .map(
                |listed| match listed.attachments.is_empty() && in_use(listed) {
                    true => vec![String::new()],
                    false => listed.attachments.clone(),
                },
            )
            .ok_or(Unlisted)
    }

    /// New listings start with an empty attachment list; condition updates preserve existing attachments.
    pub(crate) fn volume(&mut self, volume: VolumeId, condition: VolumeCondition) {
        match self
            .volumes
            .iter_mut()
            .find(|listed| listed.volume == volume)
        {
            Some(listed) => {
                listed.condition = condition;
                follow(listed);
            }
            None => {
                self.volumes.push(ListedVolume {
                    volume,
                    condition,
                    attachments: Vec::new(),
                    units: UNITS,
                    layout: None,
                });
                follow(self.listed(volume));
            }
        }
    }

    /// Lists `volume` with a capacity of `units` and the layout tag `layout`, as a resized or retagged volume lists.
    pub(crate) fn shape(&mut self, volume: VolumeId, units: u64, layout: Option<Layout>) {
        let listed = self.listed(volume);
        (listed.units, listed.layout) = (units, layout);
    }

    fn listed(&mut self, volume: VolumeId) -> &mut ListedVolume {
        let found = self
            .volumes
            .iter_mut()
            .find(|listed| listed.volume == volume);
        found.unwrap_or_else(|| panic!("{volume:?} is not listed"))
    }

    pub(crate) fn attach(&mut self, volume: VolumeId, instance: InstanceId) {
        let listed = self.listed(volume);
        listed.attachments.push(instance.as_str().to_owned());
        follow(listed);
    }

    pub(crate) fn detach(&mut self, volume: VolumeId, instance: InstanceId) {
        let listed = self.listed(volume);
        listed
            .attachments
            .retain(|attached| attached != instance.as_str());
        follow(listed);
    }

    pub(crate) fn omitting(&self, volume: VolumeId) -> Vec<ListedVolume> {
        let rows = self.volumes.iter().filter(|listed| listed.volume != volume);
        rows.cloned().collect()
    }

    /// Another zone's listing holds one available, unattached volume per row of this zone.
    pub(crate) fn elsewhere(&self) -> Vec<ListedVolume> {
        use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
        let row = |(at, listed): (usize, &ListedVolume)| ListedVolume {
            volume: VolumeId::new(&format!("vol-e{at:03x}")).unwrap(),
            condition: VolumeCondition {
                state: ListedVolumeState::Available,
                status: VolumeStatus::Ok,
            },
            attachments: Vec::new(),
            ..listed.clone()
        };
        self.volumes.iter().enumerate().map(row).collect()
    }
}

/// `follow` derives `Available` or `InUse` from the attachment list only for volumes already in one of those states.
fn follow(listed: &mut ListedVolume) {
    use crate::failover::zone_loop::evidence::ListedVolumeState::{Available, InUse};
    listed.condition.state = match (listed.condition.state, listed.attachments.is_empty()) {
        (Available, false) => InUse,
        (InUse, true) => Available,
        (state, _) => state,
    };
}

impl ReportSource for World {
    fn latest(&mut self, hosts: &[Host]) -> Answers {
        let groups = hosts.len().div_ceil(AT_ONCE) as u64;
        let past = |stood: u64| stood.saturating_add(self.report_us.saturating_mul(groups));
        self.clock.set(self.clock.get().map(past));
        let mut answer = |host: &Host| {
            self.record(Event::Report(*host));
            if self.faults.reports.contains(host) {
                return Err(Unreachable);
            }
            let bytes = self.reports.get(host);
            Ok(bytes.map(|bytes| bytes[..bytes.len().min(MAX_LEN + 1)].to_vec()))
        };
        let mut answers: Answers = hosts.iter().map(&mut answer).collect();
        if let Some(reshape) = self.faults.reshaped {
            reshape(&mut answers);
        }
        answers
    }
}

impl InstanceSource for World {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        self.record(Event::Instances);
        assert_eq!(zone, self.zone);
        match self.faults.instances {
            true => Err(Unlisted),
            false => Ok(self.instances.clone()),
        }
    }

    fn late(&mut self) -> bool {
        self.faults.late.0
    }
}

impl VolumeSource for World {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.record(Event::Volumes);
        assert_eq!(zone, self.zone);
        match self.faults.volumes {
            true => Err(Unlisted),
            false => Ok((self.faults.surveys.pop_front()).unwrap_or_else(|| self.volumes.clone())),
        }
    }

    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        match self.faults.volumes {
            true => std::mem::take(&mut self.faults.sightings),
            false => Vec::new(),
        }
    }

    fn late(&mut self) -> bool {
        self.faults.late.1
    }
}

impl ControlPlane for World {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.listing(*volume)
    }
}

impl World {
    pub(crate) fn check_entered(&mut self, volume: VolumeId, instance: InstanceId) {
        if let Some(store) = &self.store {
            let item = store.0.borrow().current(&Key::Volume(volume)).cloned();
            let held = item.and_then(|item| VolumeRecord::decode(&item.value).ok());
            let standbys: Vec<Host> = {
                let held = store.0.borrow();
                let census = held.current(&Key::Standbys(self.zone));
                let census = census.and_then(|item| {
                    crate::failover::standbys::Census::decode_owned(item.value.clone()).ok()
                });
                let slot = |record: &ShardRecord| census.as_ref()?.slot(record.shard);
                let shards = held.keys().filter(|key| matches!(key, Key::Shard(_)));
                let records =
                    shards.filter_map(|key| ShardRecord::decode(&held.current(key)?.value).ok());
                let naming = records.filter(|record| record.active == volume);
                let hosts = naming.flat_map(|record| {
                    let entry = slot(&record).map(|slot| slot.host);
                    record.standby.into_iter().chain(entry)
                });
                hosts.collect()
            };
            let recorded = held.is_some_and(|held| {
                let replacement = held.pairs.is_empty()
                    && matches!(held.events.as_slice(), [event] if event.kind == EventKind::Attach
                        && crate::failover::reconcile::unused(&held, event.host)
                        && named(event.host, &instance));
                replacement
                    || held.live_hosts().any(|host| {
                        let entry = held.live(host).and_then(|seq| held.event(seq));
                        entry.is_some_and(|entry| {
                            entry.kind == EventKind::Attach
                                && entry.instance == Some(instance)
                                && (held.enrolled(host).is_none() || standbys.contains(&host))
                        })
                    })
            });
            if !recorded {
                self.breaks.push(format!(
                    "attach of {} to {volume:?} before its entry",
                    instance.as_str()
                ));
            }
        }
    }

    /// Records a break unless `volume`'s stored record holds `instance`'s entry as its host's latest, either ended
    /// with no recorded pair (DETACH-AFTER-DROP), or gone with no attach or ended entry bound to the instance
    /// (DETACH-RELISTED): the state a detach request for that pair follows.
    pub(crate) fn check_dropped(&mut self, volume: VolumeId, instance: InstanceId) {
        if let Some(store) = &self.store {
            let item = store.0.borrow().current(&Key::Volume(volume)).cloned();
            let held = item.and_then(|item| VolumeRecord::decode(&item.value).ok());
            let dropped = held.is_some_and(|held| {
                let bound = held.events.iter().any(|event| {
                    event.instance == Some(instance)
                        && matches!(event.kind, EventKind::Attach | EventKind::Ended)
                });
                held.events.iter().any(|event| {
                    let latest = held
                        .latest_entry(event.host)
                        .is_some_and(|(seq, _)| seq == event.seq);
                    let ended = event.kind == EventKind::Ended
                        && held.pinned(event.host, event.seq).is_none();
                    let relisted = event.kind == EventKind::Gone && !bound;
                    event.instance == Some(instance) && latest && (ended || relisted)
                })
            });
            if !dropped {
                self.breaks.push(format!(
                    "detach of {} from {volume:?} before its pair's drop",
                    instance.as_str()
                ));
            }
        }
    }

    /// `list_created` preserves the condition of an existing listing; `Available` and `Ok` are the defaults for
    /// a new listing. A new listing holds the capacity the provider creates, `Provisioner::volume_units` or
    /// [`UNITS`], and `layout` as its layout tag; an existing listing keeps its capacity and tag.
    fn list_created(&mut self, volume: VolumeId, layout: Layout) {
        if self.volumes.iter().all(|listed| listed.volume != volume) {
            let available = VolumeCondition {
                state: crate::failover::zone_loop::evidence::ListedVolumeState::Available,
                status: crate::failover::zone_loop::evidence::VolumeStatus::Ok,
            };
            self.volume(volume, available);
            let units = self.provider.volume_units.unwrap_or(UNITS);
            self.shape(volume, units, Some(layout));
        }
    }

    /// Records a break when no committed version of a replacement receipt in `store` shows `token` issued
    /// (CREATE-AFTER-ISSUE).
    pub(crate) fn check_issued(&mut self, token: &str) {
        if let Some(store) = &self.store {
            let store = store.0.borrow();
            let replacements = store
                .keys()
                .filter(|key| matches!(key, Key::Replacement(_)));
            let issued = replacements
                .flat_map(|key| store.versions(key))
                .any(|item| {
                    let receipt = crate::failover::loss::Receipt::decode(&item.value);
                    receipt.is_ok_and(|receipt| {
                        receipt.phase == crate::failover::loss::Phase::Issued
                            && receipt.token() == token
                    })
                });
            if !issued {
                drop(store);
                self.breaks
                    .push(format!("create of {token} before its issue write"));
            }
        }
    }

    /// A detach request of `instance` from `volume`, checked by `check_dropped`.
    pub(crate) fn detached(&mut self, volume: VolumeId, instance: InstanceId) -> DetachReply {
        self.record(Event::Detach(volume, instance));
        self.check_dropped(volume, instance);
        self.detach_reply(volume, instance)
    }

    pub(crate) fn detached_fenced(
        &mut self,
        volume: VolumeId,
        instance: InstanceId,
    ) -> DetachReply {
        self.record(Event::Detach(volume, instance));
        self.check_deposed(volume, instance);
        self.detach_reply(volume, instance)
    }

    /// A `Displaced` witness marks a detach at a loss flip's fence, and a `Deposed` one a detach at a takeover's.
    /// The witness states that it asks for the loss fence's detach (`Witness::loss_fence`) for a `Displaced`
    /// one alone: each detach a loop of these cells sends holds that reading to its kind.
    pub(crate) fn check_detach(&mut self, witness: Witness<'_>) {
        match witness {
            Witness::Displaced(_) => {
                assert!(
                    witness.loss_fence(),
                    "a displaced instance's detach is the loss fence's"
                );
                self.check_fenced(witness.volume(), witness.instance());
            }
            Witness::Deposed(_) => {
                assert!(
                    !witness.loss_fence(),
                    "a takeover's detach is no loss fence's"
                );
                self.check_deposed(witness.volume(), witness.instance());
            }
            Witness::Leftover(_) => {
                assert!(
                    !witness.loss_fence(),
                    "a leftover's detach is no loss fence's"
                );
                self.check_leftover(witness.volume(), witness.instance());
            }
            Witness::Ended(_) | Witness::Relisted(_) => {
                assert!(
                    !witness.loss_fence(),
                    "an ended or relisted entry's detach is no loss fence's"
                );
                self.check_dropped(witness.volume(), witness.instance());
            }
        }
    }

    pub(crate) fn check_leftover(&mut self, volume: VolumeId, instance: InstanceId) {
        use crate::failover::records::ShardRecord;
        let Some(store) = &self.store else {
            return;
        };
        let held = store.0.borrow();
        let current = |key: &Key| held.current(key).map(|item| item.value.clone());
        let record = current(&Key::Volume(volume)).and_then(|v| VolumeRecord::decode(&v).ok());
        let retired = record.filter(|record| {
            let bound = record
                .events
                .iter()
                .any(|entry| entry.instance == Some(instance));
            record.state >= VolumeState::Retired && bound
        });
        let names = |shard| {
            let current = current(&Key::Shard(shard)).and_then(|v| ShardRecord::decode(&v).ok());
            current.is_none_or(|record| {
                let spare = record.spare.is_some_and(|(spare, _)| spare == volume);
                record.active == volume || spare
            })
        };
        let shards: Vec<_> = (held.keys())
            .filter_map(|key| match key {
                Key::Shard(shard) => Some(*shard),
                _ => None,
            })
            .collect();
        let named = retired
            .and_then(|record| record.shard)
            .is_none_or(|shard| names(shard) || shards.iter().any(|&other| names(other)));
        drop(held);
        if named {
            self.breaks.push(format!(
                "leftover detach of {} from {volume:?} outside a retired volume no shard names",
                instance.as_str()
            ));
        }
    }

    /// With a store configured, `check_deposed` records a break if the stored state violates the takeover fence
    /// invariant: some shard record names `volume` as active and names a standby, and a host other than that standby
    /// has an `Ended` entry for `instance` as its latest entry on `volume`'s record. The record must hold a pin for
    /// that host and the entry's sequence number (END-RECORDED-FIRST).
    pub(crate) fn check_deposed(&mut self, volume: VolumeId, instance: InstanceId) {
        use crate::failover::records::ShardRecord;
        let Some(store) = &self.store else {
            return;
        };
        let held = store.0.borrow();
        let current = |key: &Key| held.current(key).map(|item| item.value.clone());
        let record = current(&Key::Volume(volume)).and_then(|v| VolumeRecord::decode(&v).ok());
        let shards = (held.keys()).filter_map(|key| match key {
            Key::Shard(shard) => Some(*shard),
            _ => None,
        });
        let deposed = shards.into_iter().any(|shard| {
            let named = current(&Key::Shard(shard)).and_then(|v| ShardRecord::decode(&v).ok());
            let (Some(named), Some(record)) = (named, &record) else {
                return false;
            };
            let ended = |host: Host| {
                let latest = record.latest_entry(host);
                latest.is_some_and(|(seq, entry)| {
                    entry.kind == EventKind::Ended
                        && entry.instance == Some(instance)
                        && record.pinned(host, seq).is_some()
                })
            };
            let mut hosts = record.events.iter().map(|event| event.host);
            let ended = hosts.any(|host| Some(host) != named.standby && ended(host));
            named.active == volume && named.standby.is_some() && ended
        });
        drop(held);
        if !deposed {
            self.breaks.push(format!(
                "fence detach of {} from {volume:?} outside a takeover's fence",
                instance.as_str()
            ));
        }
    }

    /// With a store configured, `check_fenced` records a break if the stored state violates the loss-flip fence
    /// invariant: a shard record names `volume` active and its receipt's created volume spare, under that receipt
    /// unheld at the next generation, and an entry of `volume`'s record binds `instance`.
    pub(crate) fn check_fenced(&mut self, volume: VolumeId, instance: InstanceId) {
        use crate::failover::loss::{Phase, Receipt};
        use crate::failover::records::ShardRecord;
        let Some(store) = &self.store else {
            return;
        };
        let held = store.0.borrow();
        let current = |key: &Key| held.current(key).map(|item| item.value.clone());
        let shards = (held.keys()).filter_map(|key| match key {
            Key::Shard(shard) => Some(*shard),
            _ => None,
        });
        let fenced = shards.into_iter().any(|shard| {
            let record = current(&Key::Shard(shard)).and_then(|v| ShardRecord::decode(&v).ok());
            let receipt = current(&Key::Replacement(shard)).and_then(|v| Receipt::decode(&v).ok());
            let (Some(record), Some(receipt)) = (record, receipt) else {
                return false;
            };
            let next = receipt.request.generation.get() == record.generation.get() + 1;
            let named =
                (record.spare).is_some_and(|(spare, _)| receipt.phase == Phase::Created(spare));
            record.active == volume && next && named && !receipt.held
        });
        let binds = |event: &AttachmentEvent| match event.instance {
            Some(bound) => bound == instance,
            None => {
                let unbound = matches!(event.kind, EventKind::Attach | EventKind::Ended);
                unbound && named(event.host, &instance)
            }
        };
        let bound = current(&Key::Volume(volume))
            .and_then(|value| VolumeRecord::decode(&value).ok())
            .is_some_and(|held| held.events.iter().any(binds));
        drop(held);
        if !(fenced && bound) {
            self.breaks.push(format!(
                "fence detach of {} from {volume:?} outside a loss flip's fence",
                instance.as_str()
            ));
        }
    }

    fn detach_reply(&mut self, volume: VolumeId, instance: InstanceId) -> DetachReply {
        match self.faults.detach.pop_front() {
            None => {
                self.detach(volume, instance);
                DetachReply::Accepted
            }
            Some(DetachFault::Lingers) => DetachReply::Accepted,
            Some(DetachFault::Unknown { detached }) => {
                if detached {
                    self.detach(volume, instance);
                }
                DetachReply::Unknown
            }
        }
    }
}

impl Provider for World {
    /// Creates through `provider`, after `check_issued` of the token.
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        self.check_issued(token);
        let created = self.provider.create(token, layout);
        let made = (self.provider.created.iter())
            .find(|(made, _)| made == token)
            .map(|&(_, volume)| volume);
        if let Some(volume) = made {
            self.list_created(volume, layout);
        }
        created
    }

    fn admits(&self, layout: &Layout) -> Result<(), LayoutRefusal> {
        self.provider.admits(layout)
    }

    /// With a configured `store`, `settle` checks for a committed `Issued` receipt matching `token` before
    /// querying `provider`. The zone's listing gains the volume the read returns.
    fn settle(&mut self, token: &str, layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        self.check_issued(token);
        let settled = self.provider.settle(token, layout);
        if let Ok(Some(volume)) = settled {
            self.list_created(volume, layout);
        }
        settled
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        self.provider.volume_reads += 1;
        if self.provider.unread_volumes > 0 {
            self.provider.unread_volumes -= 1;
            return Err(Unlisted);
        }
        let row = self.volumes.iter().find(|listed| listed.volume == volume);
        let row = row.ok_or(Unlisted)?;
        Ok(ListedLayout {
            units: row.units,
            layout: row.layout,
        })
    }
}

/// Whether `instance` is the instance the tests give `host`: the zone tests' eight-digit name
/// (`failover::sim::instance`) or the fleet's seventeen-digit one (`failover::sim::instance_of_host`).
fn named(host: Host, instance: &InstanceId) -> bool {
    *instance == crate::failover::sim::instance(host.get())
        || *instance == crate::failover::sim::instance_of_host(host)
}

impl Attacher for World {
    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        let (volume, instance) = (witness.volume(), witness.instance());
        self.record(Event::Detach(volume, instance));
        self.check_detach(witness);
        let reply = self.detach_reply(volume, instance);
        let due = matches!(&self.faults.detached, Some(ListingHook(at, _)) if *at == volume);
        if let Some(ListingHook(_, then)) = self.faults.detached.take_if(|_| due) {
            then();
        }
        reply
    }

    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        self.record(Event::Attach(volume, instance));
        self.check_entered(volume, instance);
        let attach = |world: &mut Self| {
            let listed = world.listed(volume);
            if !listed.attachments.iter().any(|id| id == instance.as_str()) {
                listed.attachments.push(instance.as_str().to_owned());
                follow(listed);
            }
        };
        match self.faults.attach.pop_front() {
            None => {
                attach(self);
                AttachReply::Accepted
            }
            Some(AttachFault::Refuse) => AttachReply::Refused(AttachRefusal::Other),
            Some(AttachFault::Unlanded) => AttachReply::Accepted,
            Some(AttachFault::Listed) => {
                attach(self);
                AttachReply::AlreadyListed
            }
            Some(AttachFault::Unknown { attached }) => {
                if attached {
                    attach(self);
                }
                AttachReply::Unknown
            }
        }
    }
}

/// `Provisioner` assigns volume IDs in creation order and reuses each token's ID on retries. Tokens in `failed` have
/// outcome `Failed`. For the next `unsent` creates with undecided tokens, `Provisioner` returns `Unknown` before
/// deciding the outcome. Of the creates that reach an outcome, the next `lose` return `Unknown`. `calls` counts the
/// creates, and `layouts` records the token and layout of every create, including those that return `Unknown`.
///
/// When `volume_units` is `Some(units)`, `Layout::check_created_on(units)` determines which layouts the provider
/// admits; the next `refuse_next` calls of `admits` refuse every layout first. `create` returns `Unknown` on admission refusal, after it counts the call in `calls` and logs it in
/// `layouts`. `settles` logs the token and layout of each settling read. The next `unread` settling reads return `Unread`. While `refuses` holds an error, each later settling read returns it. After a readable query, `settle` returns the
/// sole volume in `created` matching the token, `None` for zero matches, or `Ambiguous` for two or more
/// matches. `reads` counts the settling reads.
#[derive(Default)]
pub(crate) struct Provisioner {
    pub(crate) created: Vec<(String, VolumeId)>,
    pub(crate) layouts: Vec<(String, Layout)>,
    pub(crate) failed: Vec<String>,
    pub(crate) unsent: usize,
    pub(crate) lose: usize,
    pub(crate) calls: usize,
    pub(crate) volume_units: Option<u64>,
    pub(crate) refuse_next: std::cell::Cell<usize>,
    pub(crate) unread: usize,
    pub(crate) refuses: Option<SettleError>,
    pub(crate) reads: usize,
    pub(crate) settles: Vec<(String, Layout)>,
    pub(crate) unread_volumes: usize,
    pub(crate) listed: Vec<(VolumeId, ListedLayout)>,
    pub(crate) volume_reads: usize,
}

impl Provider for Provisioner {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        self.calls += 1;
        assert!(
            self.layouts.iter().all(|(t, l)| t != token || *l == layout),
            "token {token} met another layout"
        );
        self.layouts.push((token.to_owned(), layout));
        if self.admits(&layout).is_err() {
            return Err(CreateError::Unknown);
        }
        let kept = self.created.iter().find(|(t, _)| t == token);
        if self.unsent > 0 && kept.is_none() && !self.failed.iter().any(|t| t == token) {
            self.unsent -= 1;
            return Err(CreateError::Unknown);
        }
        let outcome = if self.failed.iter().any(|t| t == token) {
            Err(CreateError::Failed)
        } else {
            Ok(match kept {
                Some(&(_, volume)) => volume,
                None => {
                    let volume = VolumeId::new(&format!("vol-0c{}", self.created.len())).unwrap();
                    self.created.push((token.to_owned(), volume));
                    let units = self.volume_units.unwrap_or(UNITS);
                    let layout = Some(layout);
                    self.listed.push((volume, ListedLayout { units, layout }));
                    volume
                }
            })
        };
        if self.lose > 0 {
            self.lose -= 1;
            return Err(CreateError::Unknown);
        }
        outcome
    }

    fn settle(&mut self, token: &str, layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        self.reads += 1;
        self.settles.push((token.to_owned(), layout));
        if self.unread > 0 {
            self.unread -= 1;
            return Err(SettleError::Unread);
        }
        if let Some(error) = self.refuses {
            return Err(error);
        }
        let mut held = self.created.iter().filter(|(made, _)| made == token);
        match (held.next(), held.next()) {
            (None, _) => Ok(None),
            (Some(&(_, volume)), None) => Ok(Some(volume)),
            (Some(_), Some(_)) => Err(SettleError::Ambiguous),
        }
    }

    fn admits(&self, layout: &Layout) -> Result<(), LayoutRefusal> {
        let left = self.refuse_next.get();
        if left > 0 {
            self.refuse_next.set(left - 1);
            let units = layout.units;
            return Err(LayoutRefusal::TooWide { units, max: 0 });
        }
        self.volume_units
            .map_or(Ok(()), |units| layout.check_created_on(units))
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        self.volume_reads += 1;
        if self.unread_volumes > 0 {
            self.unread_volumes -= 1;
            return Err(Unlisted);
        }
        if let Some(&(_, listed)) = self.listed.iter().find(|(at, _)| *at == volume) {
            return Ok(listed);
        }
        let (token, _) = (self.created.iter())
            .find(|(_, made)| *made == volume)
            .ok_or(Unlisted)?;
        let layout = (self.layouts.iter())
            .chain(&self.settles)
            .find(|(asked, _)| asked == token)
            .map(|&(_, layout)| layout);
        Ok(ListedLayout {
            units: self.volume_units.unwrap_or(UNITS),
            layout,
        })
    }
}

/// A store that logs every request's key before it forwards the request.
pub(crate) struct Recording<S> {
    pub(crate) inner: S,
    pub(crate) log: Log,
}

impl<S: Store> Store for Recording<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.log.borrow_mut().push(Event::Read(*key));
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.log.borrow_mut().push(Event::Write(*key));
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}
