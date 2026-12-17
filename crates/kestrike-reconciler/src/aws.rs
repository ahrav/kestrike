//! The service's AWS clients, each signing with the instance role's credentials read through IMDSv2
//! (`kestrike_aws::Role::instance`), the one credential source. A [`Noted`] holds a client beside the run's
//! [`Failures`] and counts each failed call into it with the cause the client kept.

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::Namespace;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{InstanceSource, ListedVolume, VolumeSource};
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};
use kestrike_aws::ec2::{Instances, Volumes, ZoneListing};
use kestrike_aws::{Client, Config, Failed, Https, Role, SystemClock, Table};

use crate::config::Service;
use crate::sources::Failures;

/// The zone's instance listing.
pub type ZoneInstances = Instances<Https, SystemClock>;
/// The zone's volume listing.
pub type ZoneVolumes = Volumes<Https, SystemClock, ZoneListing>;
/// The store table.
pub type StoreTable = Table<Https, SystemClock>;

/// The names `Failures` counts under, the status line's `complete=` words.
const STORE: &str = "store";
const INSTANCES: &str = "instances";
const VOLUMES: &str = "volumes";

/// A client with the tally its failed calls count into.
pub struct Noted<S> {
    client: S,
    failures: Failures,
}

impl<S> Noted<S> {
    /// `client`, with its failed calls counted into `failures`.
    pub fn new(client: S, failures: &Failures) -> Self {
        Self {
            client,
            failures: failures.clone(),
        }
    }

    /// Counts a failed call under `source` with the cause `failed` read from the client after the call.
    fn note<T, E>(&self, source: &'static str, result: &Result<T, E>, failed: Option<&Failed>) {
        if let (Err(_), Some(failed)) = (result, failed) {
            self.failures.note(source, failed);
        }
    }
}

impl Exchange for Noted<StoreTable> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let item = self.client.get(key);
        self.note(STORE, &item, self.client.failed());
        item
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        let version = self.client.write(key, write);
        self.note(STORE, &version, self.client.failed());
        version
    }

    fn namespace(&self) -> Namespace {
        self.client.namespace()
    }
}

impl InstanceSource for Noted<ZoneInstances> {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        let listed = self.client.instances(zone);
        self.note(INSTANCES, &listed, self.client.failed());
        listed
    }
}

impl VolumeSource for Noted<ZoneVolumes> {
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let listed = self.client.volumes(zone);
        self.note(VOLUMES, &listed, self.client.failed());
        listed
    }
}

fn client(config: &Config) -> Client<Https, SystemClock> {
    Client::new(config.clone(), Https::new(), Role::instance(), SystemClock)
}

/// The zone listings of `service`'s zone over its EC2 endpoint, `None` when the zone's name does not extend the
/// region's name in the shape of an AWS zone name. Building them sends no request: a client fetches credentials at
/// its first call.
pub fn listings(service: &Service) -> Option<(ZoneInstances, ZoneVolumes)> {
    let listing = ZoneListing::new(&service.bounds, service.pages);
    let volumes = Volumes::new(client(&service.ec2))?.for_zone(listing.clone())?;
    let instances = Instances::new(client(&service.ec2), listing)?;
    Some((instances, volumes))
}

/// The store table `service` names, opened by one `DescribeTable` call.
///
/// # Errors
///
/// The text of `Table::open`'s error, naming the table.
pub fn table(service: &Service) -> Result<StoreTable, String> {
    Table::open(client(&service.dynamodb), &service.table)
        .map_err(|error| format!("store table {:?}: {error}", service.table))
}
