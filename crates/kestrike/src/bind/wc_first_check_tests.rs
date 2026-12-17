//! A bind's first write-combining check gates everything after it.
//!
//! Each case binds the fixture's ENI alone, over two fixture hosts. On the plain host a bind that passed the
//! check would write its record, write to the fake kernel and leave the ENI on `vfio-pci`. On the host whose
//! neighbor table holds a stale gateway, a bind that passed the check would flush and solicit the gateway
//! while it resolves its next hops. `Host::check_wc` is made to refuse at each of its parts: the manifest's
//! kernel release, the manifest's configuration digest, a kernel configuration that builds iommufd, an
//! approved module whose file digest differs, and a loaded module whose `srcversion` differs. On both hosts
//! each bind returns that `BindError::Wc` with the fake kernel's write log empty, no neighbor change, no
//! mappings file and the ENI on `ena`.
//!
//! A mappings file that is absent once the bind returned may have been written and removed again, so each
//! bind runs under a [`Script`] that scripts no outcome and keeps every step of the record's write and
//! removal the bind's thread reached. A refused bind reaches none.
//!
//! The siblings are the same binds with the approved manifest. On the plain host the bind succeeds, the
//! mappings file it left reads back with the manifest, its thread reached the record's rename and the ENI is
//! on `vfio-pci`; on the stale-gateway host it reaches its next hops, so the neighbor observation the
//! refusals rest on is one a passing check changes.
//!
//! Each test computes what the bind did into a plain value inside `bound`, which lets the binder and the
//! fixture go before it returns, and asserts last.

use super::binder::{BindError, BindRequest, EniRequest, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, PEERS, neighbors_untouched, new_binder, observed, stale_gateway, untouched,
};
use super::fixture::{CONFIG, ENI, ENI_BDF, FakeMetadata, Fixture, RELEASE};
use super::mappings::Mappings;
use super::record_step::{RecordStep, SCRIPT, Script};
use super::wc::{KernelMismatch, WcError, WcManifest};

/// How a bind ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// It succeeded; whether the mappings file it left reads back with the approved manifest.
    Bound { records_manifest: bool },
    /// The write-combining check refused it.
    Wc(WcError),
    /// Another refusal, printed.
    Other(String),
}

/// What one bind did and left behind.
#[derive(Debug)]
struct Seen {
    ended: Ended,
    /// The fake kernel's write log is empty.
    untouched: bool,
    /// The fake kernel saw no neighbor flush and no solicitation.
    neighbors_untouched: bool,
    /// The state directory holds a mappings file.
    recorded: bool,
    /// The steps of the record's write and removal the bind's thread reached, in order.
    record_steps: Vec<RecordStep>,
    /// The ENI's driver and driver override.
    eni: (Option<String>, Option<String>),
}

/// The neighbor table of a case's fixture host.
#[derive(Debug, Clone, Copy)]
enum Neighbors {
    /// The fixture's own: every next hop resolves.
    Plain,
    /// A reachable peer and a stale gateway, which a bind that reached its next hops flushes and solicits.
    StaleGateway,
}

const HOSTS: [Neighbors; 2] = [Neighbors::Plain, Neighbors::StaleGateway];

/// Binds the fixture's ENI alone over a host with `neighbors`, after `host` edits the fixture's host tree
/// and `manifest` edits the manifest that approves the edited tree.
fn bound(
    neighbors: Neighbors,
    host: impl FnOnce(&Fixture),
    manifest: impl FnOnce(&mut WcManifest),
) -> Seen {
    let fixture = Fixture::new(4096);
    if matches!(neighbors, Neighbors::StaleGateway) {
        stale_gateway(&fixture);
    }
    host(&fixture);
    let binder = new_binder(&fixture);
    let approved = Fixture::manifest_of(&fixture.host);
    let mut wc = approved.clone();
    manifest(&mut wc);
    let metadata = FakeMetadata::new();
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let bind = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &wc,
        others: &[],
    });
    let record_steps = SCRIPT
        .take()
        .unwrap()
        .reached
        .into_iter()
        .map(|(step, _)| step)
        .collect();
    let ended = match bind {
        Ok(_) => Ended::Bound {
            records_manifest: Mappings::read(&mappings_path(&fixture.state_dir()))
                .is_ok_and(|record| record.wc == approved),
        },
        Err(BindError::Wc(error)) => Ended::Wc(error),
        Err(other) => Ended::Other(format!("{other:?}")),
    };
    let seen = Seen {
        ended,
        untouched: untouched(&binder),
        neighbors_untouched: neighbors_untouched(&binder),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        record_steps,
        eni: observed(&fixture, ENI_BDF),
    };
    drop(binder);
    drop(fixture);
    seen
}

/// The outcome of a bind the first write-combining check refuses, on each host: the refusal
/// `expected` accepts, and nothing after the check ran.
fn refused_before_everything(
    host: fn(&Fixture),
    manifest: fn(&mut WcManifest),
    expected: fn(&WcError) -> bool,
) {
    let seen = HOSTS.map(|neighbors| (neighbors, bound(neighbors, host, manifest)));
    for (neighbors, seen) in &seen {
        assert!(
            matches!(&seen.ended, Ended::Wc(error) if expected(error)),
            "{neighbors:?}: the bind returns the write-combining refusal: {seen:?}"
        );
        assert!(seen.untouched, "{neighbors:?}: no driver write: {seen:?}");
        assert!(
            seen.neighbors_untouched,
            "{neighbors:?}: no neighbor change: {seen:?}"
        );
        assert!(!seen.recorded, "{neighbors:?}: no mappings file: {seen:?}");
        assert!(
            seen.record_steps.is_empty(),
            "{neighbors:?}: no step of the record's write or removal: {seen:?}"
        );
        assert_eq!(
            seen.eni,
            (Some("ena".to_owned()), None),
            "{neighbors:?}: the ENI stays on ena: {seen:?}"
        );
    }
}

/// The sibling without the fault, on the plain host: the approved manifest binds the ENI and is recorded.
#[test]
fn the_approved_manifest_binds_the_eni_and_is_recorded() {
    let seen = bound(Neighbors::Plain, |_| {}, |_| {});
    assert_eq!(
        seen.ended,
        Ended::Bound {
            records_manifest: true
        },
        "{seen:?}"
    );
    assert!(seen.recorded, "the bind leaves its mappings file: {seen:?}");
    assert!(
        seen.record_steps.contains(&RecordStep::Rename),
        "the bind's thread reached the record's rename: {seen:?}"
    );
    assert!(!seen.untouched, "the bind wrote to the kernel: {seen:?}");
    assert_eq!(
        seen.eni.0.as_deref(),
        Some("vfio-pci"),
        "the ENI moved to vfio-pci: {seen:?}"
    );
}

/// The sibling without the fault, on the stale-gateway host: the approved manifest passes the check and the
/// bind goes on to its next hops, where it changes the neighbor table.
#[test]
fn the_approved_manifest_reaches_the_next_hops_of_a_stale_gateway() {
    let seen = bound(Neighbors::StaleGateway, |_| {}, |_| {});
    assert!(
        !matches!(seen.ended, Ended::Wc(_)),
        "the check passes: {seen:?}"
    );
    assert!(
        !seen.neighbors_untouched,
        "the bind flushed or solicited a neighbor: {seen:?}"
    );
}

/// A manifest that approves another kernel release refuses `Wc(Kernel)` before anything else.
#[test]
fn another_kernel_release_refuses_before_any_write_or_record() {
    refused_before_everything(
        |_| {},
        |wc| wc.kernel = format!("{RELEASE}-other"),
        |error| {
            *error
                == WcError::Kernel(KernelMismatch::Release {
                    running: RELEASE.into(),
                    approved: format!("{RELEASE}-other"),
                })
        },
    );
}

/// A manifest whose configuration digest is not the running kernel's refuses `Wc(Kernel)` before anything
/// else.
#[test]
fn another_configuration_digest_refuses_before_any_write_or_record() {
    refused_before_everything(
        |_| {},
        |wc| wc.config_sha256 = "00".repeat(32),
        |error| {
            *error
                == WcError::Kernel(KernelMismatch::Digest {
                    release: RELEASE.into(),
                    computed: super::wc::sha256(CONFIG.as_bytes()),
                    approved: "00".repeat(32),
                })
        },
    );
}

/// An approved kernel configuration that builds iommufd refuses `Wc(Interface(_))` before anything else.
#[test]
fn a_configuration_with_iommufd_refuses_before_any_write_or_record() {
    refused_before_everything(
        |fixture| {
            fixture.file(
                &format!("boot/config-{RELEASE}"),
                &CONFIG.replace("# CONFIG_IOMMUFD is not set", "CONFIG_IOMMUFD=y"),
            );
        },
        |_| {},
        |error| *error == WcError::Interface("CONFIG_IOMMUFD"),
    );
}

/// An approved module whose file digest is not the manifest's refuses `Wc(Module(_))` before anything
/// else.
#[test]
fn another_module_file_digest_refuses_before_any_write_or_record() {
    refused_before_everything(
        |_| {},
        |wc| wc.modules[0].sha256 = "00".repeat(32),
        |error| matches!(error, WcError::Module(_)),
    );
}

/// A loaded module whose `srcversion` is not the manifest's refuses `Wc(Loaded(_))` before anything else.
#[test]
fn another_loaded_srcversion_refuses_before_any_write_or_record() {
    refused_before_everything(
        |fixture| {
            fixture.file(
                "sys/module/vfio_pci/srcversion",
                "0000000000000000000000A\n",
            )
        },
        |_| {},
        |error| matches!(error, WcError::Loaded(_)),
    );
}
