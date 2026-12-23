//! The service's AWS clients, each signing with the instance role's credentials read through IMDSv2
//! (`kestrike_aws::Role::instance`), the one credential source. The clients of one command sign with clones of
//! one [`role`], so they share its credentials and its refresh spacing. Each zone listing names the first failure of its
//! latest read in the words of `kestrike_aws::ec2::Refusal` ([`Refused`]).

use kestrike_aws::ec2::{Instances, Volumes, ZoneListing};
use kestrike_aws::{Client, Config, Https, Role, SystemClock, Table};

use crate::config::Service;
use crate::sources::Refused;

/// The zone's instance listing.
pub type ZoneInstances = Instances<Https, SystemClock>;
/// The zone's volume listing.
pub type ZoneVolumes = Volumes<Https, SystemClock, ZoneListing>;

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

/// The instance role the clients of one command share. It sends no request; a client fetches credentials at its
/// first call.
pub fn role() -> Role {
    Role::instance()
}

fn client(config: &Config, role: &Role) -> Client<Https, SystemClock> {
    Client::new(config.clone(), Https::new(), role.clone(), SystemClock)
}

/// The zone listings of `service`'s zone over its EC2 endpoint, signing with `role`, `None` when the zone's name does not extend the
/// region's name in the shape of an AWS zone name. Building them sends no request: a client fetches credentials at
/// its first call.
pub fn listings(service: &Service, role: &Role) -> Option<(ZoneInstances, ZoneVolumes)> {
    let listing = ZoneListing::new(&service.bounds, service.pages);
    let volumes = Volumes::new(client(&service.ec2, role))?.for_zone(listing.clone())?;
    let instances = Instances::new(client(&service.ec2, role), listing)?;
    Some((instances, volumes))
}

/// The store table `service` names, opened by one `DescribeTable` call signed with `role`.
///
/// # Errors
///
/// The text of `Table::open`'s error, naming the table.
pub fn table(service: &Service, role: &Role) -> Result<Table<Https, SystemClock>, String> {
    Table::open(client(&service.dynamodb, role), &service.table)
        .map_err(|error| format!("store table {:?}: {error}", service.table))
}
