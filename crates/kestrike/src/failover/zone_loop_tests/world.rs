use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::loss::{CreateError, Provider, SettleError};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::records::{
    EventKind, Host, Layout, LayoutRefusal, Namespace, Record, VolumeId, VolumeRecord,
};
use crate::failover::report::MAX_LEN;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::evidence::{Instance, VolumeCondition};
use crate::failover::zone_loop::sources::{
    AttachRefusal, AttachReply, Attacher, Delivery, DetachReply, InstanceSource, ListedVolume,
    ReportSource, RequestSink, Unreachable, VolumeSource, Witness,
};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};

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

#[derive(Debug, Default, Clone)]
pub(crate) struct Faults {
    pub(crate) reports: BTreeSet<Host>,
    pub(crate) instances: bool,
    pub(crate) volumes: bool,
    pub(crate) attachments: bool,
    /// The replies of the next attach requests, in order; a request past the list attaches and is accepted.
    pub(crate) attach: VecDeque<AttachFault>,
    /// The replies of the next detach requests, in order; a request past the list detaches and is accepted.
    pub(crate) detach: VecDeque<DetachFault>,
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
}

/// What a [`World`] holds by value at one instant, its request log's events included. The zone and the store's handle
/// stay with the world: no call changes the zone, and the store's holder saves what the store holds.
pub(crate) struct Saved {
    instances: Vec<Instance>,
    volumes: Vec<ListedVolume>,
    reports: BTreeMap<Host, Vec<u8>>,
    faults: Faults,
    log: Vec<Event>,
    enrollments: Vec<(usize, Host, VolumeId)>,
    breaks: Vec<String>,
    provider: Provisioner,
    requests: Vec<(Host, [u8; REQUEST_LEN])>,
    deliveries: VecDeque<Delivery>,
}

impl World {
    /// The world as it stands, for [`World::restore`]. Both name every field, so a field added to the world does not
    /// compile until each says what it does with it.
    pub(crate) fn save(&self) -> Saved {
        let Self {
            zone: _,
            instances,
            volumes,
            reports,
            faults,
            log,
            enrollments,
            store: _,
            breaks,
            provider,
            requests,
            deliveries,
        } = self;
        Saved {
            instances: instances.clone(),
            volumes: volumes.clone(),
            reports: reports.clone(),
            faults: faults.clone(),
            log: log.borrow().clone(),
            enrollments: enrollments.clone(),
            breaks: breaks.clone(),
            provider: provider.clone(),
            requests: requests.clone(),
            deliveries: deliveries.clone(),
        }
    }

    /// Puts back what [`World::save`] took. The log keeps its handle, which every loop's store shares, and takes
    /// the saved events.
    pub(crate) fn restore(&mut self, saved: &Saved) {
        let Self {
            zone: _,
            instances,
            volumes,
            reports,
            faults,
            log,
            enrollments,
            store: _,
            breaks,
            provider,
            requests,
            deliveries,
        } = self;
        instances.clone_from(&saved.instances);
        volumes.clone_from(&saved.volumes);
        reports.clone_from(&saved.reports);
        faults.clone_from(&saved.faults);
        log.borrow_mut().clone_from(&saved.log);
        enrollments.clone_from(&saved.enrollments);
        breaks.clone_from(&saved.breaks);
        provider.clone_from(&saved.provider);
        requests.clone_from(&saved.requests);
        deliveries.clone_from(&saved.deliveries);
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
        self.record(Event::Attachments(volume));
        if self.faults.attachments {
            return Err(Unlisted);
        }
        let listed = self.volumes.iter().find(|listed| listed.volume == volume);
        listed
            .map(|listed| listed.attachments.clone())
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
    fn latest(&mut self, host: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        self.record(Event::Report(host));
        if self.faults.reports.contains(&host) {
            return Err(Unreachable);
        }
        let bytes = self.reports.get(&host);
        Ok(bytes.map(|bytes| bytes[..bytes.len().min(MAX_LEN + 1)].to_vec()))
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
}

impl VolumeSource for World {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        self.record(Event::Volumes);
        assert_eq!(zone, self.zone);
        match self.faults.volumes {
            true => Err(Unlisted),
            false => Ok(self.volumes.clone()),
        }
    }
}

impl ControlPlane for World {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.listing(*volume)
    }
}

impl World {
    /// Records a break when `volume`'s stored record holds no live, unenrolled attach entry bound to `instance`, the
    /// entry an attach request for that pair follows, and the volume is no fresh replacement whose one entry is an
    /// attach.
    pub(crate) fn check_entered(&mut self, volume: VolumeId, instance: InstanceId) {
        if let Some(store) = &self.store {
            let item = store.0.borrow().current(&Key::Volume(volume)).cloned();
            let held = item.and_then(|item| VolumeRecord::decode(&item.value).ok());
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
                                && held.enrolled(host).is_none()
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
                        .latest(event.host)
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
}

/// Whether `instance` is the instance the tests give `host`: the zone tests' eight-digit name
/// (`failover::sim::instance`) or the fleet's seventeen-digit one (`failover::sim::instance_of_host`).
fn named(host: Host, instance: &InstanceId) -> bool {
    *instance == crate::failover::sim::instance(host.get())
        || *instance == crate::failover::sim::instance_of_host(host)
}

impl Attacher for World {
    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        self.detached(witness.volume(), witness.instance())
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
#[derive(Default, Clone)]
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
}

/// A store that logs every request's key before it forwards the request.
#[derive(Clone)]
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
}
