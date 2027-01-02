//! The list of a volume's attachments that an owner of this program reads: the provider's own where the
//! owner's configuration names a region, through the tree's one client of that list
//! (`kestrike_aws::ec2::Volumes`), and the configured listing where it names none.
//!
//! Invariants this file keeps:
//!
//! - FILE-CHOOSES: the configuration alone chooses the list ([`Chosen::of`]), and each list a run builds comes
//!   from that choice: the sequences' list ([`told`]), the serving owner's list and the lists of each owner of
//!   a range ([`plane`]). No reading changes the choice. A provider that gives no answer gives no list
//!   (`Unlisted`), and the configured listing stands in for it at no time, so a takeover behind such a read
//!   goes on by the fence's marks alone and a serving owner's poll observes no list.
//! - FILE-DEADLINE: each call of the provider's client ends at the file's `listing_deadline_us`, the time the
//!   configuration's periods were admitted with (`Periods::new`), its credential refresh included. The
//!   client reads its credentials from the instance role through IMDSv2 (`Role::instance`), as the
//!   reconciler's clients do, and the configuration holds none.
//! - ONE-CUTOFF: the provider's reader (`Provided`) accepts a list under one cutoff. It reads its monotonic
//!   clock at its entry, asks the client, and reads the clock again once the client's answer is whole: the
//!   client parses the reply and holds it to the volume and to one page inside its call, behind the send
//!   that FILE-DEADLINE bounds. A list that is whole more than the file's `listing_deadline_us` behind the
//!   entry is `Unlisted`, as a provider that gave no answer is. So a fresh start, a resumed first start and
//!   the settling of a first bump, which ask no age of the list they read, act on no list that took longer
//!   than the file's deadline. The cutoff bounds what this reader accepts and not how long the client
//!   parses a body under its cap. It stands in this reader alone: the takeover's rule on a late list, the
//!   serving owner's adoption and the zone service's reader keep their own.
//! - NO-CALL-AT-BUILD: building a list sends no request. The client fetches its credentials at its first
//!   call.
//! - ONE-IDENTITY: under a region no list of the file's is read, so no listing's check holds the file's
//!   `attachment` to the host's verified instance, while the owner's supervisor reads its key by the file's
//!   value (`supervise`) and seals no report where the assignment names another. A start under a region
//!   therefore compares the file's instance with the instance of the verified assignment
//!   ([`identified`]) ahead of its first write of the failover store, and a difference ends it there with
//!   words that name both. Without a region nothing is compared here: the configured listing names the
//!   file's instance, and the listing's check compares it where the listing is read.
//! - TAKEOVER-TOLD: a takeover's read of its list offers two lines to the handoff in front of standard
//!   error, each with the shard, the attempt of the tenure the takeover would take and the instant, in
//!   microseconds of UTC since 1970: `takeover-begun` ahead of the call, with the host of the owner the
//!   records name, and `takeover-list` behind it, with the time since the ask on a monotonic clock and what
//!   the list held (`Named`) or, where no list was read, that none was: the reader gives no cause, and
//!   the line guesses none. The takeover asks for its list directly ahead of its
//!   compare-and-swap and directly behind the vetting of the record that write conditions on, which is where
//!   the lines take the shard, the attempt and the host from ([`Begun::of`]). The lines report the call and
//!   decide nothing: the takeover's own rule reads the list (`listing_refuses` of `failover::takeover`), and
//!   a list that returned later than that rule's bound counts there as none. That rule measures the whole
//!   read, so both offers stand inside its time: each is one formatting of a line inside the handoff's bound
//!   and one offer without a wait. They can only make a list count as late there that returned in time, and
//!   then the takeover goes on by the marks; they never make a late list count as in time. The time since
//!   the ask that the second line states is read directly behind the call, ahead of that line's own work,
//!   so it counts the call and neither offer. A read that unwinds leaves the first line alone. A read
//!   of any other sequence offers no line. Each line is offered once and without a wait (LINES-NEVER-WAIT of
//!   `tenure`); an offer is no delivery, and a line that is absent shows nothing.

use std::cell::Cell;
use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use kestrike::failover::records::{Host, ShardRecord, VolumeId};
use kestrike::host::config::Config;
use kestrike::host::lane::Plane;
use kestrike::host::recover::Role;
use kestrike::native::Handoff;
use kestrike::net::ownership::Shard;
use kestrike_aws::ec2::Volumes;
use kestrike_aws::{Client, EC2, Https, Role as Credentials, Service, SystemClock};

use super::lines::{LINE_BYTES, said};

/// Which list a configuration names (FILE-CHOOSES).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chosen<'c> {
    /// The file names no `region`: the configured listing, one record of the file's own `attachment`.
    Configured(&'c Config),
    /// The file names `region`: the provider's list of that region, each call under `deadline_us`.
    Provider { region: &'c str, deadline_us: u64 },
}

impl<'c> Chosen<'c> {
    pub(crate) fn of(config: &'c Config) -> Self {
        match &config.region {
            None => Self::Configured(config),
            Some(region) => Self::Provider {
                region,
                deadline_us: config.periods.listing_deadline_us(),
            },
        }
    }

    /// The deadline of one call of the provider's client, `None` for the configured listing, which makes no
    /// call.
    fn deadline_us(self) -> Option<u64> {
        match self {
            Self::Configured(_) => None,
            Self::Provider { deadline_us, .. } => Some(deadline_us),
        }
    }
}

/// The one line a start says of its list, which it offers ahead of its first write of the failover store.
/// Under the configured listing it says that the run is no evidence of what a provider reports.
impl fmt::Display for Chosen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configured(config) => write!(
                f,
                "the list of the volume's attachments is the configured one, the file's own attachment {}, \
                 and no provider is asked: this run is no evidence of what a provider reports",
                config.attachment.as_str()
            ),
            Self::Provider {
                region,
                deadline_us,
            } => match service(region, *deadline_us) {
                Some(service) => write!(
                    f,
                    "the list of the volume's attachments is the provider's, asked of {} with each call \
                     under listing_deadline_us={deadline_us}",
                    service.host()
                ),
                None => write!(
                    f,
                    "the list of the volume's attachments is the provider's, whose client takes no region \
                     {region:?} under listing_deadline_us={deadline_us}: every read gives no list"
                ),
            },
        }
    }
}

/// The client's settings for the provider's list of `region`: EC2's signing name and body cap with
/// `deadline_us` as each call's deadline (FILE-DEADLINE). `None` where the client's own rule refuses the
/// region's name or the deadline, which no loaded configuration holds: the loader holds a region to the
/// client's form and the periods hold the deadline above zero and at most one second.
pub(crate) fn service(region: &str, deadline_us: u64) -> Option<kestrike_aws::Config> {
    let service = Service {
        deadline: Duration::from_micros(deadline_us),
        ..EC2
    };
    kestrike_aws::Config::new(service, region)
}

/// The provider's list through one reader, accepted under the read's one cutoff (ONE-CUTOFF). It holds no
/// reader where the client's own rule built none, and each read is then `Unlisted` (FILE-CHOOSES).
struct Provided<P, N> {
    list: Option<P>,
    /// The file's `listing_deadline_us`: how far behind the read's entry its cutoff stands.
    deadline: Duration,
    /// The monotonic clock the cutoff is taken on at the entry and read on once the list is whole.
    now: N,
}

impl<P: ControlPlane, N: FnMut() -> Instant> ControlPlane for Provided<P, N> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let entered = (self.now)();
        let listed = self.list.as_mut().ok_or(Unlisted)?.attachments(volume)?;
        // The list is whole here: the reader parsed its reply and held it to the volume inside its call.
        let whole = (self.now)();
        (whole.saturating_duration_since(entered) <= self.deadline)
            .then_some(listed)
            .ok_or(Unlisted)
    }
}

/// The tree's one client of the provider's list under `service`, with the credentials of the host's instance
/// role. Building it sends no request (NO-CALL-AT-BUILD): each of the four constructors stores its parts.
fn client(service: kestrike_aws::Config) -> Option<Volumes<Https, SystemClock>> {
    let client = Client::new(service, Https::new(), Credentials::instance(), SystemClock);
    Volumes::new(client)
}

/// The list of `volume` that `config` names, for one reader (FILE-CHOOSES, NO-CALL-AT-BUILD).
pub(crate) fn plane(config: &Config, volume: VolumeId) -> Plane {
    plane_over(config, volume, client, Instant::now)
}

/// [`plane`] over its two parts of the provider's reader: `made`, which builds the reader from the client's
/// settings and which the configured listing never calls, and `now`, the monotonic clock of the reader's
/// cutoff (ONE-CUTOFF).
pub(super) fn plane_over<P, N>(
    config: &Config,
    volume: VolumeId,
    made: impl FnOnce(kestrike_aws::Config) -> Option<P>,
    now: N,
) -> Plane
where
    P: ControlPlane + Send + 'static,
    N: FnMut() -> Instant + Send + 'static,
{
    match Chosen::of(config) {
        Chosen::Configured(config) => Plane(Box::new(config.listing(volume))),
        Chosen::Provider {
            region,
            deadline_us,
        } => Plane(Box::new(Provided {
            list: service(region, deadline_us).and_then(made),
            deadline: Duration::from_micros(deadline_us),
            now,
        })),
    }
}

/// ONE-IDENTITY: whether a start under `config` may go on to its first write of the failover store for the
/// host whose verified assignment names `verified`.
///
/// # Errors
///
/// Under a region, for a file whose `attachment` is another instance than `verified`: the refusal's words,
/// which name the two instances and the region.
pub(crate) fn identified(config: &Config, verified: InstanceId) -> Result<(), String> {
    match &config.region {
        Some(region) if config.attachment != verified => Err(format!(
            "the file's attachment {} is not the instance {} of the verified assignment; under region \
             {region} no list of the file's is read that would be held to that instance, so the start \
             ends ahead of its first write of the failover store",
            config.attachment.as_str(),
            verified.as_str()
        )),
        _ => Ok(()),
    }
}

/// What a takeover's lines name of the record its compare-and-swap conditions on (TAKEOVER-TOLD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Begun {
    shard: Shard,
    /// The host the record names owner, which the takeover would depose.
    owner: Host,
    /// The attempt of the tenure the takeover would take: the record's, raised by one.
    attempt: u32,
}

impl Begun {
    /// What the vetting of `shard` under `role` shows of a takeover: `Some` for a standby's vetting, which
    /// the takeover runs directly ahead of its list, and `None` for every other role, whose sequences' reads
    /// offer no line.
    pub(crate) fn of(role: Role, shard: &ShardRecord) -> Option<Self> {
        matches!(role, Role::Standby { .. }).then(|| Self {
            shard: shard.shard,
            owner: shard.owner,
            attempt: shard.attempts.saturating_add(1),
        })
    }
}

/// The sequences' list: the list the configuration names, which offers a takeover's two lines around the
/// takeover's read of it (TAKEOVER-TOLD).
pub(crate) struct Told<'t> {
    pub(super) plane: Plane,
    /// The deadline of one call of the provider's client, `None` under the configured listing.
    pub(super) deadline_us: Option<u64>,
    /// What the last vetting showed of a takeover.
    pub(super) begun: &'t Cell<Option<Begun>>,
    pub(super) err: &'t Handoff,
    /// The instant a line states, in microseconds of UTC since 1970.
    pub(super) utc_us: fn() -> u64,
    /// The monotonic clock the time since the ask is read on.
    pub(super) now: fn() -> Instant,
}

/// The sequences' list of `volume` under `config`, whose takeover lines name what `begun` holds at the read
/// and go to `err`.
pub(crate) fn told<'t>(
    config: &Config,
    volume: VolumeId,
    begun: &'t Cell<Option<Begun>>,
    err: &'t Handoff,
) -> Told<'t> {
    Told {
        plane: plane(config, volume),
        deadline_us: Chosen::of(config).deadline_us(),
        begun,
        err,
        utc_us,
        now: Instant::now,
    }
}

/// The host's realtime clock in microseconds since 1970, and zero for a clock that reads ahead of 1970.
fn utc_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
    })
}

/// The most instances a `takeover-list` line prints. A list that holds more prints its counts alone, so the
/// line stays inside the handoff's bound whatever the provider lists.
pub(super) const PRINTED: usize = 128;

/// The bytes that the fixed words and the numbers of a `takeover-list` line take at most, the run's prefix
/// and the line feed included.
pub(super) const LIST_WORDS: usize = 512;

// A printed instance takes the 19 bytes of its long form and its comma.
const _: () = assert!(LIST_WORDS + PRINTED * 20 <= LINE_BYTES);

/// The records of a list as a `takeover-list` line names them (TAKEOVER-TOLD): the count of the records, the
/// instances in their proper form (`InstanceId::new`) in the list's order, `none` where the list holds no
/// such instance, and the count of every other record, whose text the line does not print: an ID the client
/// could not read, and a text of any other form, a line break in it included. So a list of no record and a
/// list of one record that reads `none` print apart, and a line holds no byte of the provider's outside an
/// instance's form. A list of more than [`PRINTED`] instances prints `unprinted` and their count in their
/// place. The line names the list and changes nothing of it: the takeover gets each record as it came.
struct Named<'l>(&'l [String]);

impl fmt::Display for Named<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let proper = || (self.0.iter()).filter(|record| InstanceId::new(record).is_some());
        let (records, instances) = (self.0.len(), proper().count());
        let unreadable = records - instances;
        write!(f, "records={records} listed=")?;
        if instances > PRINTED {
            return write!(f, "unprinted proper={instances} unreadable={unreadable}");
        }
        if instances == 0 {
            f.write_str("none")?;
        }
        for (at, instance) in proper().enumerate() {
            let comma = if at == 0 { "" } else { "," };
            write!(f, "{comma}{instance}")?;
        }
        write!(f, " unreadable={unreadable}")
    }
}

impl ControlPlane for Told<'_> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let Some(Begun {
            shard,
            owner,
            attempt,
        }) = self.begun.get()
        else {
            return self.plane.attachments(volume);
        };
        let (shard, owner) = (shard.get(), owner.get());
        said(
            self.err,
            format_args!(
                "takeover-begun shard={shard} attempt={attempt} at_us={} lost_owner={owner}: the takeover \
                 asks for its list, ahead of its compare-and-swap",
                (self.utc_us)()
            ),
        );
        let asked = (self.now)();
        let listed = self.plane.attachments(volume);
        // Read directly behind the call: the line's own work counts toward no time it states.
        let since_ask = (self.now)().saturating_duration_since(asked);
        let since_ask_us = u64::try_from(since_ask.as_micros()).unwrap_or(u64::MAX);
        let head = format!(
            "takeover-list shard={shard} attempt={attempt} at_us={} since_ask_us={since_ask_us}",
            (self.utc_us)()
        );
        match (&listed, self.deadline_us) {
            (Ok(listed), Some(_)) => said(
                self.err,
                format_args!("{head} {}: the provider's list", Named(listed)),
            ),
            (Ok(listed), None) => said(
                self.err,
                format_args!(
                    "{head} {}: the configured list, and no provider was asked",
                    Named(listed)
                ),
            ),
            (Err(Unlisted), Some(deadline_us)) => said(
                self.err,
                format_args!(
                    "{head} unlisted=provider: no usable list was read under \
                     listing_deadline_us={deadline_us}, and the reader tells no cause; the takeover goes \
                     on by the fence's marks"
                ),
            ),
            (Err(Unlisted), None) => said(
                self.err,
                format_args!(
                    "{head} unlisted=volume: no list was read, since the configured list names another \
                     volume; the takeover goes on by the fence's marks"
                ),
            ),
        }
        listed
    }
}
