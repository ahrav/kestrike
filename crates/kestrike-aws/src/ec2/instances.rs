//! `Instances` reads the zone's instances through one paged
//! `DescribeInstanceStatus` listing with `IncludeAllInstances`, so the view
//! holds instances in every state, filtered to the zone and paged by
//! `ZoneListing` under one deadline, the client's `Service::deadline` after
//! the read starts, with no retry.
//!
//! The view holds each instance in reply order with its state and its
//! system and instance status checks as the reply gives them;
//! `zone_loop::evidence::host_evidence` turns them into verdicts. A check
//! whose text is outside the documented values, one in another letter case
//! or with a space at its edge included, reads `insufficient-data`, the
//! value of a check with no result yet: the listing keeps the row and every
//! other row, since that value makes no host live and none lost. An
//! instance row repeated with the same state and the same text in each
//! check lists again in reply order. Two rows of one instance are compared
//! by the texts of their checks, so two that differ refuse the listing also
//! where neither text is a documented value. An instance ID that
//! `InstanceId` refuses, a state outside
//! the documented values, a check that is absent or blank, two differing
//! rows for one instance of any workload in the zone, and any page failure
//! make the view `Unlisted`, never a view with instances
//! missing, so under LOST-NEEDS-TWO-CLASSES every host the directory has
//! not retired reads `Unknown`. A zone other than the listing's is
//! `Unlisted` before any request. When a read returns `Unlisted`, the
//! adapter holds its first failure as a `Refusal` (`Instances::refused`).
//!
//! A row that names another availability zone makes the view `Unlisted`:
//! a row that holds an `availabilityZone` field whose text is not exactly
//! the listing's name (`ZoneListing::check_row`). The adapter holds the
//! row as `Refusal::Row`, with the action, the row's place in reply order
//! and the instance ID the row holds, as it holds any row it refuses. Each
//! request is filtered by the zone's name, so such a row is the one sign a
//! reply gives that it is not
//! the zone's listing. The zone loop counts a host's instance absent from
//! a whole listing that omits it, once a numbered tick
//! (`zone_loop::evidence`), and a reply that holds another zone's rows
//! where the zone's own should stand would read as such a listing; as
//! `Unlisted` it is no answer, and the loop counts no absence from it. A
//! row with no `availabilityZone` field passes the check: an omitted field
//! shows nothing against the filter. For as long as a reply holds a row
//! that names another zone the zone has no instance listing, as when the
//! control plane is unavailable. The check reads the rows a reply holds: a
//! reply that omits an instance and holds no row of another zone passes
//! it.
//!
use std::collections::BTreeMap;

use kestrike::failover::attachments::{InstanceId, Unlisted};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use kestrike::failover::zone_loop::sources::InstanceSource;

use crate::client::Client;
use crate::clock::{Clock, SystemClock};
use crate::ec2::pages::{Describe, Refusal, ZoneListing};
use crate::ec2::xml::Element;
use crate::wire::Wire;

/// `DescribeInstanceStatus` returns at most 1,000 instances a page.
const ZONE_INSTANCES: Describe = Describe {
    action: "DescribeInstanceStatus",
    set: "instanceStatusSet",
    id: "instanceId",
    params: &[("IncludeAllInstances", "true")],
    per_page: "1000",
};

/// The EC2 instance read of one zone for `InstanceSource::instances`,
/// complete or `Unlisted`.
///
/// The listing covers the directory's hosts when they are instances the
/// account launches itself. EC2 omits from list calls the instances an AWS
/// service manages for the account while the account hides managed
/// resources, so such an instance is outside the view.
pub struct Instances<W, C = SystemClock> {
    client: Client<W, C>,
    listing: ZoneListing,
    /// When a read returns `Unlisted`, `refused` holds its first failure until the next read starts.
    refused: Option<Refusal>,
}

impl<W: Wire, C: Clock> Instances<W, C> {
    /// `None` unless `client` signs for EC2 and `listing`'s zone name
    /// extends the client's region name in the shape of an AWS zone name.
    /// The check reads names only; it does not show that the account has
    /// the zone.
    pub fn new(client: Client<W, C>, listing: ZoneListing) -> Option<Self> {
        listing.served_by(&client).then_some(Self {
            client,
            listing,
            refused: None,
        })
    }

    /// `refused()` returns the first failure from the last `InstanceSource::instances` call if that call returned
    /// `Unlisted`, and `None` otherwise.
    pub fn refused(&self) -> Option<&Refusal> {
        self.refused.as_ref()
    }

    fn zone_listing(&mut self, zone: Zone) -> Result<Vec<Instance>, Refusal> {
        self.listing.check(zone)?;
        let deadline = self.client.deadline_from_now();
        let mut listed = Vec::new();
        let mut rows = BTreeMap::new();
        self.listing
            .read(&mut self.client, &ZONE_INSTANCES, deadline, |item| {
                self.listing.check_row(item)?;
                let (instance, texts) = instance(item).ok_or(Unlisted)?;
                let row = (instance, texts.map(str::to_owned));
                if (rows.get(&instance.instance)).is_some_and(|prior| *prior != row) {
                    return Err(Unlisted);
                }
                rows.insert(instance.instance, row);
                listed.push(instance);
                Ok(())
            })?;
        Ok(listed)
    }
}

impl<W: Wire, C: Clock> InstanceSource for Instances<W, C> {
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        self.refused = None;
        self.zone_listing(zone).map_err(|refusal| {
            self.refused = Some(refusal);
            Unlisted
        })
    }
}

/// The instance a row states, with the texts of its system and its
/// instance status check.
fn instance(item: &Element) -> Option<(Instance, [&str; 2])> {
    let text = |check: &str| item.child(check)?.text_of("status");
    let texts = [text("systemStatus")?, text("instanceStatus")?];
    let instance = Instance {
        instance: InstanceId::new(item.text_of("instanceId")?)?,
        state: instance_state(item.child("instanceState")?.text_of("name")?)?,
        system_check: status_check(texts[0])?,
        instance_check: status_check(texts[1])?,
    };
    Some((instance, texts))
}

fn instance_state(text: &str) -> Option<InstanceState> {
    Some(match text {
        "pending" => InstanceState::Pending,
        "running" => InstanceState::Running,
        "stopping" => InstanceState::Stopping,
        "stopped" => InstanceState::Stopped,
        "shutting-down" => InstanceState::ShuttingDown,
        "terminated" => InstanceState::Terminated,
        _ => return None,
    })
}

/// The check `text` states, `None` for a blank text. `insufficient-data`
/// and every text outside the other documented words read as no value.
fn status_check(text: &str) -> Option<StatusCheck> {
    Some(match text {
        "ok" => StatusCheck::Ok,
        "impaired" => StatusCheck::Impaired,
        "initializing" => StatusCheck::Initializing,
        "not-applicable" => StatusCheck::NotApplicable,
        blank if blank.trim().is_empty() => return None,
        _ => StatusCheck::InsufficientData,
    })
}

#[cfg(test)]
#[path = "instances_tests.rs"]
mod tests;
