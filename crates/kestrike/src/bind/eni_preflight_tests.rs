//! ENI-only binds over network state that release cannot restore.
//!
//! Each bind goes through `Binder::bind` on the fake kernel and plants one
//! entry of `network_tests::ATTRIBUTES`, an attribute that release cannot
//! restore, before the first capture, through the full output of one or two
//! `ip` commands or one more line of the IPv6 address table. Every bind
//! starts with the gateway's neighbor entry stale, so a bind that reaches
//! next-hop resolution removes that entry and solicits the gateway. A bind
//! over a planted attribute must refuse naming it with an empty driver write
//! log, no neighbor command and no record file: it stopped before next-hop
//! resolution, so before its record and its second capture. The control bind
//! runs the same steps with nothing planted and must succeed, refresh the
//! gateway, write to a driver and leave a record, so each of the three
//! observations is seen both ways.

use std::net::Ipv4Addr;
use std::path::Path;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{bind_eni, neighbors_untouched, new_binder, stale_gateway, untouched};
use super::eni::EniError;
use super::fixture::{FakeMetadata, Fixture};
use super::network_tests::{ATTRIBUTES, Attribute, LINK_LOCAL};

/// What one ENI-only bind left behind, read while its fixture lived.
struct Outcome {
    /// The refusal's detail, `Ok("bound")` for a bind that succeeded, or
    /// the debug text of any other error.
    result: Result<&'static str, String>,
    /// The fake kernel's driver write log is empty.
    untouched: bool,
    /// No neighbor was solicited and no neighbor flush ran.
    neighbors_untouched: bool,
    /// The state directory holds a record file.
    recorded: bool,
}

/// Binds the fixture's ENI alone with `attribute` planted before the first
/// capture, or with nothing planted, and returns what the bind left. The
/// gateway's neighbor entry is stale and the fake kernel answers its
/// solicitation, so next-hop resolution shows as a neighbor command. The
/// fixture and the binder end before this returns, so the caller asserts
/// over plain values.
fn bind_with(attribute: Option<&Attribute>) -> Outcome {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(Ipv4Addr::new(10, 0, 1, 1), "0a:00:00:00:01:01");
    let planted = attribute.map_or_else(Vec::new, Attribute::planted);
    for (command, output) in planted {
        binder
            .kernel
            .outputs
            .borrow_mut()
            .insert(command, Some(output));
    }
    // The other forms of a printed IPv4 route listing an attribute plants.
    super::fake_routes4::list(&binder.kernel);
    let line = attribute
        .and_then(|attribute| attribute.inet6)
        .unwrap_or_default();
    fixture.file(
        "proc/thread-self/net/if_inet6",
        &format!("{LINK_LOCAL}{line}"),
    );
    let result = match bind_eni(&binder, None, &FakeMetadata::new()) {
        Ok(_) => Ok("bound"),
        Err(BindError::Eni(EniError::Unverifiable(detail))) => Err(detail.to_owned()),
        Err(other) => Err(format!("{other:?}")),
    };
    let outcome = Outcome {
        result,
        untouched: untouched(&binder),
        neighbors_untouched: neighbors_untouched(&binder),
        recorded: record_exists(&fixture.state_dir()),
    };
    drop(binder);
    drop(fixture);
    outcome
}

fn record_exists(state_dir: &Path) -> bool {
    mappings_path(state_dir).exists()
}

/// Every attribute release cannot restore, present at the first capture of
/// an ENI-only bind, refuses with the detail that names it before any
/// driver write, neighbor change or record.
#[test]
fn each_unrestorable_attribute_refuses_an_eni_only_bind_before_any_write() {
    let outcomes: Vec<(&Attribute, Outcome)> = ATTRIBUTES
        .iter()
        .map(|attribute| (attribute, bind_with(Some(attribute))))
        .collect();
    let mut failures = Vec::new();
    for (attribute, outcome) in &outcomes {
        if outcome.result != Err(attribute.detail.to_owned()) {
            failures.push(format!(
                "{}: expected Unverifiable({:?}), got {:?}",
                attribute.name, attribute.detail, outcome.result
            ));
        }
        if !outcome.untouched {
            failures.push(format!("{}: a driver write ran", attribute.name));
        }
        if !outcome.neighbors_untouched {
            failures.push(format!("{}: a neighbor command ran", attribute.name));
        }
        if outcome.recorded {
            failures.push(format!("{}: a record file exists", attribute.name));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The same ENI-only bind with nothing planted succeeds, refreshes the
/// stale gateway, moves the ENI and records it: the refusals above come from
/// the planted attribute alone, and the neighbor commands, the write log and
/// the record path show a bind that went on.
#[test]
fn the_same_eni_only_bind_with_nothing_planted_succeeds() {
    let outcome = bind_with(None);
    assert_eq!(outcome.result, Ok("bound"));
    assert!(
        !outcome.neighbors_untouched,
        "a successful ENI bind resolves its next hops through the stale gateway"
    );
    assert!(
        !outcome.untouched,
        "a successful ENI bind writes to a driver"
    );
    assert!(outcome.recorded, "a successful ENI bind leaves its record");
}
