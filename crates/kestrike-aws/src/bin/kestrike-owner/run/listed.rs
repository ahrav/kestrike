//! The list of a volume's attachments that an owner of this program reads: the provider's own where the
//! owner's configuration names a region, through the tree's one client of that list
//! (`kestrike_aws::ec2::Volumes`), and the configured listing where it names none.
//!
//! Invariants this file keeps:
//!
//! - FILE-CHOOSES: the configuration alone chooses the list ([`Chosen::of`]), and each list a run builds comes
//!   from that choice: the sequences' list, the serving owner's list and the lists of each owner of
//!   a range ([`plane`]). No reading changes the choice. A provider that gives no answer gives no list
//!   (`Unlisted`), and the configured listing stands in for it at no time, so a takeover behind such a read
//!   goes on by the fence's marks alone and a serving owner's poll observes no list.
//! - FILE-DEADLINE: each call of the provider's client ends at the file's `listing_deadline_us`, the time the
//!   configuration's periods were admitted with (`Periods::new`), its credential refresh included. The
//!   client reads its credentials from the instance role through IMDSv2 (`Role::instance`), as the
//!   reconciler's clients do, and the configuration holds none.
//! - NO-CALL-AT-BUILD: building a list sends no request. The client fetches its credentials at its first
//!   call.

use std::fmt;
use std::time::Duration;

use kestrike::failover::attachments::{ControlPlane, Unlisted};
use kestrike::failover::records::VolumeId;
use kestrike::host::config::Config;
use kestrike::host::lane::Plane;
use kestrike_aws::ec2::Volumes;
use kestrike_aws::{Client, EC2, Https, Role as Credentials, Service, SystemClock};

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
