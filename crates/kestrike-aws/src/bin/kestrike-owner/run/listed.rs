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
//! - NO-CALL-AT-BUILD: building a list sends no request. The client fetches its credentials at its first
//!   call.
//! - TAKEOVER-TOLD: a takeover's read of its list offers two lines to the handoff in front of standard
//!   error, each with the shard, the attempt of the tenure the takeover would take and the instant, in
//!   microseconds of UTC since 1970: `takeover-begun` ahead of the call, with the host of the owner the
//!   records name, and `takeover-list` behind it, with the instances the list holds or, where no list was
//!   read, the reason this file can tell. The takeover asks for its list directly ahead of its
//!   compare-and-swap and directly behind the vetting of the record that write conditions on, which is where
//!   the lines take the shard, the attempt and the host from ([`Begun::of`]). The lines report the call and
//!   decide nothing: the takeover's own rule reads the list (`listing_refuses` of `failover::takeover`), and
//!   a list that returned later than that rule's bound counts there as none. A read of any other sequence
//!   offers no line. Each line is offered once and without a wait (LINES-NEVER-WAIT of `tenure`).

use std::cell::Cell;
use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kestrike::failover::attachments::{ControlPlane, Unlisted};
use kestrike::failover::records::{Host, ShardRecord, VolumeId};
use kestrike::host::config::Config;
use kestrike::host::lane::Plane;
use kestrike::host::recover::Role;
use kestrike::native::Handoff;
use kestrike::net::ownership::Shard;
use kestrike_aws::ec2::Volumes;
use kestrike_aws::{Client, EC2, Https, Role as Credentials, Service, SystemClock};

use super::lines::said;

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

/// The one line a start says of its list, ahead of its first write of a record. Under the configured listing
/// it says that the run is no evidence of what a provider reports.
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

/// The provider's list through the tree's one client. It holds no client where the client's own rule built
/// none, and each read is then `Unlisted` (FILE-CHOOSES).
struct Provided(Option<Volumes<Https, SystemClock>>);

impl ControlPlane for Provided {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0.as_mut().ok_or(Unlisted)?.attachments(volume)
    }
}

/// The list of `volume` that `config` names, for one reader (FILE-CHOOSES, NO-CALL-AT-BUILD).
pub(crate) fn plane(config: &Config, volume: VolumeId) -> Plane {
    match Chosen::of(config) {
        Chosen::Configured(config) => Plane(Box::new(config.listing(volume))),
        Chosen::Provider {
            region,
            deadline_us,
        } => {
            let client = service(region, deadline_us).map(|service| {
                Client::new(service, Https::new(), Credentials::instance(), SystemClock)
            });
            Plane(Box::new(Provided(client.and_then(Volumes::new))))
        }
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
    }
}

/// The host's realtime clock in microseconds since 1970, and zero for a clock that reads ahead of 1970.
fn utc_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
    })
}

/// The instances of `listed` as a line names them: each record's ID, `unread` for a record whose ID the client
/// could not read, and `none` for a list of no record.
fn named(listed: &[String]) -> String {
    let ids = listed.iter().map(|id| match id.is_empty() {
        true => "unread",
        false => id.as_str(),
    });
    match listed.is_empty() {
        true => "none".to_owned(),
        false => ids.collect::<Vec<&str>>().join(","),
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
        let asked = Instant::now();
        let listed = self.plane.attachments(volume);
        let head = format!(
            "takeover-list shard={shard} attempt={attempt} at_us={}",
            (self.utc_us)()
        );
        match (&listed, self.deadline_us) {
            (Ok(listed), Some(_)) => said(
                self.err,
                format_args!("{head} listed={}: the provider's list", named(listed)),
            ),
            (Ok(listed), None) => said(
                self.err,
                format_args!(
                    "{head} listed={}: the configured list, and no provider was asked",
                    named(listed)
                ),
            ),
            (Err(Unlisted), Some(deadline_us))
                if asked.elapsed() >= Duration::from_micros(deadline_us) =>
            {
                said(
                    self.err,
                    format_args!(
                        "{head} unlisted=deadline: no list was read, since the provider gave no answer \
                         inside listing_deadline_us={deadline_us}; the takeover goes on by the fence's marks"
                    ),
                );
            }
            (Err(Unlisted), Some(_)) => said(
                self.err,
                format_args!(
                    "{head} unlisted=answer: no list was read, since the call ended inside its deadline \
                     with a fault or with a reply that is no whole list of the volume; the takeover goes on \
                     by the fence's marks"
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
