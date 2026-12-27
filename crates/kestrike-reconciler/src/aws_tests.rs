use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::sources::{InstanceSource, VolumeSource};
use kestrike_aws::ec2::Refusal;

use super::listings;
use crate::config::load;
use crate::fixture::Scratch;
use crate::sources::Refused;

#[test]
fn a_listing_read_for_another_zone_names_the_listing_s_own_refusal() {
    let scratch = Scratch::new("refused-listings");
    let service = load(&scratch.config(|_| {})).unwrap();
    let (mut instances, mut volumes) = listings(&service).unwrap();
    assert_eq!(Refused::refused(&instances), None);
    assert_eq!(Refused::refused(&volumes), None);
    let other = Zone(service.bounds.config().zone.0 + 1);
    assert!(instances.instances(other).is_err());
    assert!(volumes.volumes(other).is_err());
    let named = Some(Refusal::Zone.to_string());
    assert_eq!(Refused::refused(&instances), named);
    assert_eq!(Refused::refused(&volumes), named);
}
