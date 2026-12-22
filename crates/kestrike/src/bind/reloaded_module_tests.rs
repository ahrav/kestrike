//! The loaded modules' check repeated before the ENI's move.
//!
//! An ENI-only bind over the fixture host and its fake kernel. The loaded
//! modules' check runs once beside the ENI's first check and again right
//! before the ENI's move, so a `vfio_pci` module reloaded with another
//! `srcversion` between the two refuses `Wc(Loaded("vfio_pci"))` before any
//! driver write.
//!
//! The reload comes at the next-hop settle (`between_checks`): the settle
//! runs on the binder's thread after both first checks returned and before
//! the second check, so only the repeat before the move can read it.
//!
//! Each test computes what the bind left into plain values, lets the
//! fixture go, and asserts last.

use std::cell::Cell;
use std::fs;
use std::rc::Rc;

use super::binder::{BindError, BindRequest, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, between_checks, new_binder, observed, untouched};
use super::fixture::{ENI, ENI_BDF, FakeMetadata, Fixture, SRCVERSION};
use super::wc::WcError;

const RELOADED: &str = "RELOADED";

/// How an ENI-only bind ended and what it left on the fixture host.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The loaded module's `srcversion` when the settle between the checks ran, before any edit there;
    /// `None` when the bind never reached that settle.
    at_settle: Option<String>,
    /// `Ok(())`, or the refusal's debug text.
    bound: Result<(), String>,
    /// The refusal is `Wc(Loaded("vfio_pci"))`.
    refused_as_loaded: bool,
    /// The bind wrote no driver attribute.
    untouched: bool,
    /// The ENI's driver and its driver override.
    eni: (Option<String>, Option<String>),
    /// The state directory holds a mappings file.
    recorded: bool,
}

#[unit_fixture]
/// Binds the fixture's ENI alone. At the settle between the ENI's two checks it reads the loaded
/// `vfio_pci` module's `srcversion` and, when `reload` is set, replaces it with another one.
fn bind_eni_with_settle(reload: bool) -> Seen {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let srcversion = fixture.host.sys.join("module/vfio_pci/srcversion");
    let at_settle = Rc::new(Cell::new(None));
    let noted = Rc::clone(&at_settle);
    between_checks(&fixture, &binder, move || {
        noted.set(fs::read_to_string(&srcversion).ok());
        if reload {
            let _ = fs::write(&srcversion, format!("{RELOADED}\n"));
        }
    });
    let metadata = FakeMetadata::new();
    let manifest = Fixture::manifest_of(&binder.host);
    let bound = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    });
    let refused_as_loaded = matches!(
        &bound,
        Err(BindError::Wc(WcError::Loaded(name))) if name == "vfio_pci"
    );
    let seen = Seen {
        at_settle: at_settle.take(),
        bound: bound.map(drop).map_err(|error| format!("{error:?}")),
        refused_as_loaded,
        untouched: untouched(&binder),
        eni: observed(&fixture, ENI_BDF),
        recorded: mappings_path(&fixture.state_dir()).exists(),
    };
    drop(binder);
    drop(fixture);
    seen
}

/// A `vfio_pci` module reloaded with another `srcversion` after the bind's first checks returned and
/// before the ENI's move refuses `Wc(Loaded("vfio_pci"))`: no driver attribute is written, the ENI stays
/// on `ena` with no override, and no mappings file is left.
#[test]
fn a_module_reloaded_after_the_first_checks_refuses_before_the_eni_s_move() {
    let seen = bind_eni_with_settle(true);
    assert_eq!(
        seen.at_settle,
        Some(format!("{SRCVERSION}\n")),
        "premise: the settle between the checks ran while the approved module was still loaded"
    );
    assert!(
        seen.refused_as_loaded,
        "the repeat before the move refuses the reloaded module: {:?}",
        seen.bound
    );
    assert!(seen.untouched, "a refused bind writes no driver attribute");
    assert_eq!(
        seen.eni,
        (Some("ena".into()), None),
        "the ENI stays on its kernel driver with no override"
    );
    assert!(!seen.recorded, "a refused bind leaves no mappings file");
}

/// The same bind, with the same settle and no reload, moves the ENI to `vfio-pci` and records it.
#[test]
fn the_same_bind_with_no_reload_moves_the_eni() {
    let seen = bind_eni_with_settle(false);
    assert_eq!(
        seen.at_settle,
        Some(format!("{SRCVERSION}\n")),
        "premise: the settle between the checks ran while the approved module was loaded"
    );
    assert_eq!(seen.bound, Ok(()), "an unchanged module binds");
    assert!(!seen.untouched, "the move writes driver attributes");
    assert_eq!(
        seen.eni,
        (Some("vfio-pci".into()), Some("vfio-pci".into())),
        "the ENI is on vfio-pci under its override"
    );
    assert!(seen.recorded, "the bind leaves its mappings file");
}
