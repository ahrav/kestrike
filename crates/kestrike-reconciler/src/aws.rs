//! The service's AWS clients, each signing with the instance role's credentials read through IMDSv2
//! (`kestrike_aws::Role::instance`), the one credential source. Each zone listing names the first failure of its
//! latest read in the words of `kestrike_aws::ec2::Refusal` ([`Refused`]).

use kestrike::storage::store::dynamo::Fault;
use kestrike_aws::ec2::{Instances, Volumes, ZoneListing};
use kestrike_aws::{Client, Config, Faults, Https, Keys, Role, SystemClock, Table};

use crate::builds::Keyed;
use crate::config::Service;
use crate::sources::Refused;

/// The zone's instance listing.
pub type ZoneInstances = Instances<Https, SystemClock>;
/// The zone's volume listing.
pub type ZoneVolumes = Volumes<Https, SystemClock, ZoneListing>;
pub type StoreTable = Table<Https, SystemClock>;

impl Refused for ZoneInstances {
    fn refused(&self) -> Option<String> {
        self.refused().map(ToString::to_string)
    }
}

impl Refused for ZoneVolumes {
    fn refused(&self) -> Option<String> {
        self.refused().map(ToString::to_string)
    }
}

impl Keyed for StoreTable {
    fn keys(&mut self, behind: Option<&str>) -> Result<Keys, Fault> {
        Table::keys(self, behind)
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

pub fn table(service: &Service) -> Result<(StoreTable, Faults), String> {
    let table = Table::open(client(&service.dynamodb), &service.table)
        .map_err(|error| error.to_string())?;
    let faults = table.faults();
    Ok((table, faults))
}

#[cfg(test)]
#[path = "aws_tests.rs"]
mod tests;
