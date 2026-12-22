//! A bind refused in the next-hop resolution.
//!
//! A refusal before the record is written writes no driver attribute; one in or after the next-hop resolution
//! can leave the ENI's neighbor entries refreshed.
//!
//! The first test binds the fixture's ENI alone through `Binder::bind` over the fixture host and its fake kernel.
//! The ENI's neighbor table holds a reachable on-link peer and a `STALE` gateway that answers no solicitation,
//! so the next hop of the off-link peer never confirms and the bind is refused in the next-hop resolution. The
//! reference for "writes no driver attribute" is the fake kernel's write log, the seam every driver write of the
//! binder goes through. The control runs the same bind with the gateway answering, where the bind succeeds and
//! moves the ENI. A third test refuses before the resolution, which changes no neighbor entry either.

use std::net::Ipv4Addr;

use super::binder::{BindError, BindRequest, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, bind_eni, neighbors_untouched, new_binder, observed, stale_gateway,
};
use super::eni::EniError;
use super::fixture::{ENI, ENI_BDF, FakeMetadata, Fixture};

/// The gateway of the fixture ENI's subnet, the next hop of the off-link peer.
const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 1);
/// The flush of the gateway's stale entry on the ENI's network device, as the fake kernel logs it.
const FLUSH: &str = "ip -4 neigh flush to 10.0.1.1 dev ens6";
/// One solicitation of the gateway on the ENI's network device, as the fake kernel logs it.
const SOLICIT: &str = "10.0.1.1 dev ens6";

/// What one bind left behind, as plain values.
#[derive(Debug)]
struct Left {
    /// The bind's answer: `Ok(())` or the refusal's debug text.
    answer: Result<(), String>,
    /// Whether the refusal is `BindError::Eni(EniError::NextHop(..))`.
    next_hop: bool,
    /// The ENI's driver and driver override before the bind and after it.
    eni: [(Option<String>, Option<String>); 2],
    /// Every driver write the fake kernel logged, as `(path, value)`.
    writes: Vec<(String, String)>,
    /// Every neighbor flush the kernel ran and every solicitation it saw, in order.
    flushes: Vec<String>,
    solicits: Vec<String>,
    /// Whether the mappings file exists.
    recorded: bool,
}

#[unit_fixture]
/// Binds the fixture's ENI alone over a neighbor table with a stale gateway, which answers the solicitations
/// when `gateway_answers`.
fn bind_over_a_stale_gateway(gateway_answers: bool) -> Left {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    if gateway_answers {
        binder
            .kernel
            .answers
            .borrow_mut()
            .insert(GATEWAY, "0a:00:00:00:01:01");
    }
    let before = observed(&fixture, ENI_BDF);
    let answer = bind_eni(&binder, None, &FakeMetadata::new());
    let next_hop = matches!(answer, Err(BindError::Eni(EniError::NextHop(_))));
    Left {
        answer: answer.map(drop).map_err(|refusal| format!("{refusal:?}")),
        next_hop,
        eni: [before, observed(&fixture, ENI_BDF)],
        writes: binder.kernel.writes.borrow().clone(),
        flushes: binder
            .kernel
            .runs
            .borrow()
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .cloned()
            .collect(),
        solicits: binder.kernel.solicits.borrow().clone(),
        recorded: mappings_path(&fixture.state_dir()).exists(),
    }
}

/// The gateway never confirms: the bind is refused in the next-hop resolution, which ran (the kernel saw the
/// one flush of the gateway's entry and one solicitation of the gateway a round, each on the ENI's network
/// device), and the refusal wrote no driver attribute, left the ENI on `ena` with its
/// override as before, and left no record. A bind that answered this refusal with the rollback of a moved
/// device would write the ENI's `driver_override`, and the write log would hold it.
#[test]
fn a_bind_refused_in_the_next_hop_resolution_writes_no_driver_attribute() {
    let left = bind_over_a_stale_gateway(false);
    assert!(
        left.next_hop,
        "the next hop refuses the bind: {:?}",
        left.answer
    );
    assert_eq!(
        left.flushes,
        [FLUSH],
        "the resolution flushed the gateway's entry on the ENI's network device, and no other"
    );
    assert_eq!(
        left.solicits, [SOLICIT; 5],
        "each of the five rounds solicited the gateway on the ENI's network device, and no other hop"
    );
    assert_eq!(
        left.writes,
        [] as [(String, String); 0],
        "a refusal before the record is written writes no driver attribute"
    );
    assert_eq!(
        left.eni[0].0.as_deref(),
        Some("ena"),
        "the ENI starts on ena"
    );
    assert_eq!(
        left.eni[1], left.eni[0],
        "the ENI's driver and override are as before the bind"
    );
    assert!(!left.recorded, "the refused bind leaves no record");
}

/// The control: the same bind with the gateway answering its solicitation succeeds, writes driver attributes,
/// moves the ENI to `vfio-pci` and leaves its record.
#[test]
fn the_same_bind_with_the_gateway_answering_moves_the_eni() {
    let left = bind_over_a_stale_gateway(true);
    assert_eq!(left.answer, Ok(()), "the bind succeeds");
    assert_eq!(
        left.flushes,
        [FLUSH],
        "the resolution flushed the gateway's entry on the ENI's network device, and no other"
    );
    assert_eq!(
        left.solicits,
        [SOLICIT],
        "the one round solicited the gateway on the ENI's network device, and no other hop"
    );
    assert!(!left.writes.is_empty(), "the bind wrote driver attributes");
    assert_eq!(
        left.eni[1].0.as_deref(),
        Some("vfio-pci"),
        "the ENI moved to vfio-pci"
    );
    assert!(left.recorded, "the bind left its record");
}

/// Refusals before the resolution, a request whose ENI names no peers and an ENI enslaved to a master, write
/// no driver attribute, leave no record and leave the neighbor entries as they were.
#[test]
fn a_bind_refused_before_the_resolution_changes_no_neighbor_entry() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let without_peers = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &[],
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    });
    let request_refused = matches!(without_peers, Err(BindError::Request));
    std::os::unix::fs::symlink(
        fixture.root.join("sys/class/net/ens5"),
        fixture.root.join("sys/class/net/ens6/master"),
    )
    .expect("the master link");
    let enslaved = bind_eni(&binder, None, &metadata);
    let enslaved_refused = matches!(
        enslaved,
        Err(BindError::Eni(EniError::Unverifiable("master")))
    );
    let writes = binder.kernel.writes.borrow().clone();
    let neighbors = neighbors_untouched(&binder);
    let recorded = mappings_path(&fixture.state_dir()).exists();
    let eni = observed(&fixture, ENI_BDF);
    assert!(request_refused, "an ENI without peers refuses the request");
    assert!(enslaved_refused, "an enslaved ENI refuses the bind");
    assert_eq!(
        writes,
        [] as [(String, String); 0],
        "a refusal before the record is written writes no driver attribute"
    );
    assert!(
        neighbors,
        "a refusal before the resolution changes no neighbor entry"
    );
    assert!(!recorded, "the refused binds leave no record");
    assert_eq!(eni.0.as_deref(), Some("ena"), "the ENI stays on ena");
}
