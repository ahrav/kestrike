//! A bind resolves its next hops only after the ENI's recheck, under the ENI's device lock.
//!
//! Resolving the next hops can remove and refresh neighbor entries, a change to the ENI's network state, so it
//! runs once the ownership check passed, under the ENI's device lock, while the ENI is still on `ena` and its
//! network device still names its function.
//!
//! Over the fixture host and its fake kernel: an ENI-only bind through `Binder::bind` whose gateway entry is
//! `STALE`, so a resolution of the next hops flushes that entry and solicits the gateway. The bind's ownership
//! check reads another owner's state directory, which holds a valid record of another device as a regular file.
//! An act registered at the bind's step `consultRecords` runs once on the bind's thread, ahead of that check: it
//! tries the ENI's device lock and changes the host, so the change lands after the ENI's first check and before
//! next-hop resolution. In the first test the
//! change removes the ENI's `driver` link; in the second it renames the ENI's network device. Each bind must
//! return `BindError::Changed` with no neighbor flush, no solicitation, no driver write and no mappings file.
//! The third test is the control: the same steps with no change resolve the next hops, under the ENI's device
//! lock, and move the ENI to `vfio-pci`.
//!
//! The other owner's record names another device than the ENI. Each refusal runs with two such records: the
//! record of an ENI-only bind on a second fixture, with the ENI's address replaced, and the record of a bind of
//! the volume alone on a second fixture, which names the controller. The bind under test names no volume: a
//! bind that names the volume walks the host's processes. The last two tests are the controls of
//! `names_another_device`, the premise each run forms on its record.
//!
//! Saving observations as plain values lets fixture cleanup finish before an assertion can panic. Each test
//! checks its premises before its bind outcome.

use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::rc::Rc;

use super::binder::{BindError, BindRequest, EniRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, new_binder, observed, stale_gateway, untouched};
use super::fixture::{BDF, ENI, ENI_BDF, ENI_NETDEV, FakeMetadata, Fixture, VOLUME};
use super::host::Host;
use super::kind::DeviceRequest;
use super::lock::DeviceLock;
use super::mappings::{MAPPINGS_BYTES, Mappings};
use super::replay_control;

/// The address the other owner's record names in the place of the ENI's.
const OTHER_BDF: &str = "0000:00:09.0";
/// The next hop of the peer outside the ENI's subnet.
const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 1);
const GATEWAY_MAC: &str = "0a:00:00:00:01:01";

/// The `consultRecords` act changes the host once under the ENI's device lock.
#[derive(Clone, Copy, Debug)]
enum Change {
    Nothing,
    DriverLinkRemoved,
    NetdevRenamed,
}

impl Change {
    #[unit_fixture]
    /// Makes the change and answers whether the host took it.
    fn make(self, host: &Host) -> bool {
        match self {
            Self::Nothing => true,
            Self::DriverLinkRemoved => fs::remove_file(host.pci(ENI_BDF).join("driver")).is_ok(),
            Self::NetdevRenamed => {
                let net = host.sys.join("class/net");
                fs::rename(net.join(ENI_NETDEV), net.join("ens9")).is_ok()
            }
        }
    }
}

/// How the bind ended, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Bound,
    Changed,
    Mappings,
    Other(String),
}

/// The record the other owner's state directory holds while the ownership check reads it.
#[derive(Clone, Copy, Debug)]
enum OtherRecord {
    /// An ENI's record, which names `OTHER_BDF`.
    Eni,
    /// A controller's record, which names the fixture's controller.
    Controller,
}

impl OtherRecord {
    #[unit_fixture]
    /// The line of the record that names its device.
    fn device_line(self) -> String {
        match self {
            Self::Eni => format!("eni.bdf={OTHER_BDF}"),
            Self::Controller => format!("nvme.bdf={BDF}"),
        }
    }

    /// A valid record of a device other than the fixture's ENI, from a bind on a fixture of its own: an
    /// ENI-only bind's record with the ENI's address replaced by `OTHER_BDF`, or the record of a bind of
    /// the volume alone.
    fn record(self) -> Result<String, String> {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let manifest = Fixture::manifest_of(&fixture.host);
        let metadata = FakeMetadata::new();
        let (volume, eni) = match self {
            Self::Eni => (
                None,
                Some(EniRequest {
                    id: ENI,
                    peers: &PEERS,
                    metadata: &metadata,
                }),
            ),
            Self::Controller => (Some(VOLUME), None),
        };
        let bound = binder
            .bind(&BindRequest {
                device: volume.map(DeviceRequest::ebs),
                eni,
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &[],
            })
            .map(drop)
            .map_err(|error| format!("{error:?}"));
        let text = bound.and_then(|()| {
            Mappings::read_bytes(&mappings_path(&fixture.state_dir()), MAPPINGS_BYTES, |_| {
                true
            })
            .map_err(|error| error.to_string())
            .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string()))
        });
        drop(binder);
        drop(fixture);
        Ok(match self {
            Self::Eni => text?.replace(ENI_BDF, OTHER_BDF),
            Self::Controller => text?,
        })
    }
}

#[unit_fixture]
/// Whether the record `text` names another device than the fixture's ENI: it holds `device_line`, and it
/// holds the ENI's address nowhere.
fn names_another_device(text: &str, device_line: &str) -> bool {
    text.lines().any(|line| line == device_line) && !text.contains(ENI_BDF)
}

/// The premises of one run: what must hold for the run to say anything about the property.
#[derive(Debug, PartialEq, Eq)]
struct Premises {
    /// The other owner's record names the device of its kind and not the ENI.
    record_names_another_device: bool,
    /// The ENI's driver and the function its network device names, before the bind.
    before: (Option<String>, Option<String>),
    /// The other owner's record stands as a regular file before the bind.
    planted: bool,
    /// The act tries to acquire the ENI's device lock before the ownership check.
    lock_ahead_of_ownership_check: Result<(), ErrorKind>,
    changed: bool,
    act_runs: usize,
    rewritten: Option<bool>,
}

#[unit_fixture]
fn premises_formed() -> Premises {
    Premises {
        record_names_another_device: true,
        before: (Some("ena".to_owned()), Some(ENI_BDF.to_owned())),
        planted: true,
        lock_ahead_of_ownership_check: Err(ErrorKind::WouldBlock),
        changed: true,
        act_runs: 1,
        rewritten: None,
    }
}

/// What the bind did, read from the fake kernel's logs and the host after the bind returned.
#[derive(Debug, PartialEq, Eq)]
struct Judged {
    ended: Ended,
    /// Runs of `ip` whose input flushes a neighbor entry.
    flushes: usize,
    /// Each solicitation, as `<hop> dev <netdev>`.
    solicits: Vec<String>,
    /// A try of the ENI's device lock at the first settle of the bind, which a resolution that solicits
    /// reaches; `None` when the bind never settled.
    lock_at_resolution: Option<Result<(), ErrorKind>>,
    /// Whether the kernel saw no driver write.
    no_driver_write: bool,
    /// Whether the bind's state directory holds a mappings file.
    recorded: bool,
    /// The ENI's driver after the bind.
    driver: Option<String>,
}

#[unit_fixture]
/// The helper runs one ENI-only bind. At `consultRecords`, the act tries to acquire the ENI's device lock and
/// applies `change` before the ownership check reads the record `other_record`.
fn bind_while(change: Change, other_record: OtherRecord) -> (Premises, Judged) {
    let record = other_record.record();
    let line = record.is_ok().then(|| other_record.device_line());
    bind_over(
        change,
        &record.unwrap_or_default(),
        line.as_deref(),
        Hold::AheadOfTheCheck,
    )
}

/// Where the act lands: ahead of the step `consultRecords`, or inside it, at the absent record of an empty
/// owner directory that the check reads ahead of the planted record.
#[derive(Clone, Copy, Debug)]
enum Hold<'a> {
    AheadOfTheCheck,
    InsideTheCheck { starts_as: &'a str },
}

#[unit_fixture]
fn bind_over(
    change: Change,
    record: &str,
    device_line: Option<&str>,
    hold: Hold<'_>,
) -> (Premises, Judged) {
    let record_names_another_device =
        device_line.is_some_and(|line| names_another_device(record, line));
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    stale_gateway(&fixture);
    binder
        .kernel
        .answers
        .borrow_mut()
        .insert(GATEWAY, GATEWAY_MAC);
    let lock_at_resolution = Rc::new(Cell::new(None));
    let (seen, locks) = (Rc::clone(&lock_at_resolution), fixture.device_locks());
    binder.kernel.on_settle.borrow_mut().push(Box::new(move || {
        seen.set(Some(
            DeviceLock::acquire(&locks, ENI_BDF)
                .map(drop)
                .map_err(|error| error.kind()),
        ));
    }));
    let before = (
        fixture.host.driver(ENI_BDF),
        fixture.host.netdev_function(ENI_NETDEV),
    );

    let other = fixture.root.join("owner-2");
    let _made = fs::create_dir_all(&other);
    let (first_bytes, rewrite) = match hold {
        Hold::AheadOfTheCheck => (record, None),
        Hold::InsideTheCheck { starts_as } => {
            (starts_as, Some((mappings_path(&other), record.to_owned())))
        }
    };
    let planted = fs::write(mappings_path(&other), first_bytes).is_ok();
    let acted = Rc::new(Cell::new((0_usize, Err(ErrorKind::Other), false, None)));
    let (seen, host, locks) = (
        Rc::clone(&acted),
        fixture.host.clone(),
        fixture.device_locks(),
    );
    let empty = fixture.root.join("owner-1");
    let _made = fs::create_dir_all(&empty);
    let (phase, others) = match hold {
        Hold::AheadOfTheCheck => ("consultRecords", vec![other]),
        Hold::InsideTheCheck { .. } => ("confirmAbsent", vec![empty, other]),
    };
    let ahead = replay_control::ahead_of(phase, move || {
        let lock = DeviceLock::acquire(&locks, ENI_BDF)
            .map(drop)
            .map_err(|error| error.kind());
        let changed = change.make(&host);
        let rewritten = (rewrite.as_ref()).map(|(path, bytes)| fs::write(path, bytes).is_ok());
        let (runs, ..) = seen.get();
        seen.set((runs + 1, lock, changed, rewritten));
    });
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    let result = binder.bind(&BindRequest {
        device: None,
        eni: Some(EniRequest {
            id: ENI,
            peers: &PEERS,
            metadata: &metadata,
        }),
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &others,
    });
    drop(ahead);
    let (act_runs, lock_ahead_of_ownership_check, changed, rewritten) = acted.get();

    let ended = match result {
        Ok(_) => Ended::Bound,
        Err(BindError::Changed) => Ended::Changed,
        Err(BindError::Mappings(_)) => Ended::Mappings,
        Err(other) => Ended::Other(format!("{other:?}")),
    };
    let judged = Judged {
        ended,
        flushes: binder
            .kernel
            .runs
            .borrow()
            .iter()
            .filter(|run| run.contains("neigh flush"))
            .count(),
        solicits: binder.kernel.solicits.borrow().clone(),
        lock_at_resolution: lock_at_resolution.take(),
        no_driver_write: untouched(&binder),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(&fixture, ENI_BDF).0,
    };
    let premises = Premises {
        record_names_another_device,
        before,
        planted,
        lock_ahead_of_ownership_check,
        changed,
        act_runs,
        rewritten,
    };
    drop(binder);
    drop(fixture);
    (premises, judged)
}

#[unit_fixture]
/// A bind that refused at the recheck: `Changed`, no neighbor change, no driver write, no record.
fn refused_before_the_next_hops(driver: Option<&str>) -> Judged {
    Judged {
        ended: Ended::Changed,
        flushes: 0,
        solicits: Vec::new(),
        lock_at_resolution: None,
        no_driver_write: true,
        recorded: false,
        driver: driver.map(str::to_owned),
    }
}

/// The `consultRecords` act removes the ENI's `driver` link under the ENI's device lock before the ownership
/// check reads another owner's record. The ENI is no longer on `ena`, so the bind refuses with `Changed` before it
/// resolves a next hop: no flush of the stale gateway entry, no solicitation, no driver write, no record.
/// The same holds whether the other owner recorded an ENI or a controller.
#[test]
fn an_eni_that_left_ena_before_the_next_hops_refuses_with_no_neighbor_change() {
    for other_record in [OtherRecord::Eni, OtherRecord::Controller] {
        let (premises, judged) = bind_while(Change::DriverLinkRemoved, other_record);
        assert_eq!(
            premises,
            premises_formed(),
            "premise ({other_record:?}): the change lands under the ENI's device lock, between the first check and the next hops"
        );
        assert_eq!(
            judged,
            refused_before_the_next_hops(None),
            "({other_record:?}) the next hops resolve only while the ENI is still on ena; a bind whose ENI left ena refuses with Changed and no neighbor flush, solicitation, driver write or record"
        );
    }
}

/// The `consultRecords` act renames the ENI's network device under the ENI's device lock before the
/// ownership check reads another owner's record. The recorded network device no longer names the ENI's function, so the bind
/// refuses with `Changed` before it resolves a next hop. The same holds whether the other owner recorded
/// an ENI or a controller.
#[test]
fn an_eni_whose_network_device_no_longer_names_it_refuses_with_no_neighbor_change() {
    for other_record in [OtherRecord::Eni, OtherRecord::Controller] {
        let (premises, judged) = bind_while(Change::NetdevRenamed, other_record);
        assert_eq!(
            premises,
            premises_formed(),
            "premise ({other_record:?}): the change lands under the ENI's device lock, between the first check and the next hops"
        );
        assert_eq!(
            judged,
            refused_before_the_next_hops(Some("ena")),
            "({other_record:?}) the next hops resolve only while the ENI's network device still names its function; a bind whose network device was renamed refuses with Changed and no neighbor flush, solicitation, driver write or record"
        );
    }
}

/// The control: the same steps with no change to the host. The bind flushes the stale gateway entry and
/// solicits the gateway while the ENI's device lock is held, records the ENI and moves it to `vfio-pci`.
#[test]
fn an_unchanged_eni_resolves_its_next_hops_under_its_lock_and_binds() {
    let (premises, judged) = bind_while(Change::Nothing, OtherRecord::Eni);
    assert_eq!(
        premises,
        premises_formed(),
        "premise: the act runs once under the ENI's device lock, ahead of the ownership check, which reads a regular record of another device"
    );
    assert_eq!(
        judged,
        Judged {
            ended: Ended::Bound,
            flushes: 1,
            solicits: vec![format!("{GATEWAY} dev {ENI_NETDEV}")],
            lock_at_resolution: Some(Err(ErrorKind::WouldBlock)),
            no_driver_write: false,
            recorded: true,
            driver: Some("vfio-pci".to_owned()),
        },
        "with the ENI unchanged, the bind resolves its next hops under the ENI's device lock and moves the ENI to vfio-pci"
    );
}

#[test]
fn the_ownership_check_answers_before_the_recheck_reads_the_change() {
    for (change, driver) in [
        (Change::DriverLinkRemoved, None),
        (Change::NetdevRenamed, Some("ena")),
    ] {
        let (premises, judged) = bind_over(change, "not a record\n", None, Hold::AheadOfTheCheck);
        assert_eq!(
            premises,
            Premises {
                record_names_another_device: false,
                ..premises_formed()
            },
            "premise ({change:?}): the act changes the ENI under its device lock, ahead of the ownership check, which reads a malformed regular record"
        );
        assert_eq!(
            judged,
            Judged {
                ended: Ended::Mappings,
                ..refused_before_the_next_hops(driver)
            },
            "({change:?}) the ownership check refuses the malformed record before the recheck sees the change: Mappings, not Changed, with no neighbor flush, solicitation, driver write or record"
        );
    }
}

#[test]
fn a_change_inside_the_ownership_check_refuses_with_no_neighbor_change() {
    let valid = OtherRecord::Eni.record().unwrap_or_default();
    let line = OtherRecord::Eni.device_line();
    for (change, driver) in [
        (Change::DriverLinkRemoved, None),
        (Change::NetdevRenamed, Some("ena")),
    ] {
        for (record, device_line, starts_as, ended) in [
            (
                valid.as_str(),
                Some(line.as_str()),
                "not a record\n",
                Ended::Changed,
            ),
            ("not a record\n", None, valid.as_str(), Ended::Mappings),
        ] {
            let (premises, judged) = bind_over(
                change,
                record,
                device_line,
                Hold::InsideTheCheck { starts_as },
            );
            assert_eq!(
                premises,
                Premises {
                    record_names_another_device: device_line.is_some(),
                    rewritten: Some(true),
                    ..premises_formed()
                },
                "premise ({change:?}, second owner's record names a device: {}): inside the ownership check the act changes the ENI under its device lock and rewrites the second owner's record, which stood in the opposite state before the bind",
                device_line.is_some()
            );
            assert_eq!(
                judged,
                Judged {
                    ended,
                    ..refused_before_the_next_hops(driver)
                },
                "({change:?}, second owner's record names a device: {}) the check reads the second owner's record as the act rewrote it, behind the ENI's change: rewritten to a malformed one it refuses with Mappings, and rewritten to a record of another device it passes the check and the recheck refuses with Changed; neither leaves a neighbor flush, solicitation, driver write or record",
                device_line.is_some()
            );
        }
    }
}

/// The control for the first clause of `names_another_device`: a record without the device's line names
/// no other device, though it holds the ENI's address nowhere.
#[test]
fn a_record_without_the_device_line_names_no_other_device() {
    for other_record in [OtherRecord::Eni, OtherRecord::Controller] {
        let line = other_record.device_line();
        assert!(names_another_device(&format!("format=4\n{line}\n"), &line));
        assert!(
            !names_another_device("format=4\n", &line),
            "{other_record:?}"
        );
    }
}

/// The control for the second clause of `names_another_device`: a record that holds the device's line and
/// the ENI's address as well does not name another device alone.
#[test]
fn a_record_that_also_holds_the_eni_s_address_names_no_other_device() {
    for other_record in [OtherRecord::Eni, OtherRecord::Controller] {
        let line = other_record.device_line();
        assert!(
            !names_another_device(&format!("{line}\neni.bdf={ENI_BDF}\n"), &line),
            "{other_record:?}"
        );
    }
}
