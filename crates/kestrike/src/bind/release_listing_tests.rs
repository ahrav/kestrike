//! The device a release's first listing takes for the word `if<N>`, and
//! the tool version a bind and a release run under.
//!
//! A release names the ENI to `ip` by the word `if<N>` of its interface
//! index, and `ip` reads that word as a name or an alternative name ahead
//! of reading it as an index. The release's first listing shows whether
//! another device holds the word, and no command runs where it does or
//! where the listing does not show one device at the index.
//!
//! Each case binds the fixture's ENI, alone but for one row that binds
//! the controller beside it, describes the host's links
//! once ([`fake_links::script`]), runs `Binder::release` over the fake
//! kernel and reads what the release did from the kernel's command log
//! and write log. A restore's route read lists the same links again, behind
//! the addresses, and reads them as the first listing does.

use super::binder::{BindError, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni, bind_volume, new_binder, observed};
use super::fake_links::{self, LINKS, Link, VERSION};
use super::fixture::{BDF, ENI_BDF, ENI_MAC, FakeMetadata, Fixture, VOLUME, group_of};
use super::listing::{Refusal, Version};
use super::replay_control::lists;
use super::restore_target_tests::{MTU, Seen, bound, release, targets_only_if6};

/// The MAC of the fixture's other device, `ens5` at the interface index 5.
const OTHER_MAC: &str = "0a:00:00:00:00:01";
/// The version lines of two tools below the floor: iproute2 6.0.0, and
/// 6.1.0, the release ahead of the floor, each as a build with libbpf
/// prints it.
const BELOW: [&str; 2] = [
    "ip utility, iproute2-6.0.0, libbpf 0.8.1\n",
    "ip utility, iproute2-6.1.0, libbpf 1.3.0\n",
];

/// The command lines of `seen` that are no listing: each sets or replaces
/// state.
fn commands(seen: &Seen) -> Vec<&str> {
    (seen.runs.iter())
        .map(String::as_str)
        .filter(|run| !lists(run))
        .collect()
}

/// Whether the release ran a command, its first set the ENI's MTU, and
/// every command names the ENI by its index's word behind `dev`.
fn wrote_the_eni_alone(seen: &Seen) -> bool {
    commands(seen).first() == Some(&MTU) && targets_only_if6(&seen.runs)
}

/// The fixture's two devices, `ens5` at 5 and the ENI at 6, as a link
/// listing shows them, with `other` in the place of `ens5`.
fn links_beside(other: Link) -> Vec<Link> {
    vec![other, Link::ether(6, "ens6", ENI_MAC)]
}

/// Releases the fixture's ENI on a host whose link listings show `links`.
fn released_beside(links: &[Link]) -> Seen {
    let (fixture, binder) = bound();
    fake_links::script(&binder.kernel, links);
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    seen
}

/// Binds the fixture's ENI, with the controller where `volume` names it,
/// and releases the record twice: under a tool that prints `line`, which
/// is below the floor, and then under the fixture's own.
/// The first release reads the tool's version, fails at its `network`
/// step with the record kept, starts and runs no other `ip` process and
/// writes no driver file, so each recorded device stays on `vfio-pci`.
/// The second is the control: the same release restores each recorded
/// device and removes the record.
fn refused_below_then_released(line: &str, volume: Option<&str>) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, volume, &FakeMetadata::new()).expect("premise: the bind succeeds");
    binder.kernel.runs.borrow_mut().clear();
    // The driver of the controller and of the ENI, as the fixture's sysfs shows them.
    let drivers = || [observed(&fixture, BDF).0, observed(&fixture, ENI_BDF).0];
    let vfio = Some("vfio-pci".to_owned());
    let recorded = [
        volume.map_or(Some("nvme".to_owned()), |_| vfio.clone()),
        vfio,
    ];
    assert_eq!(
        drivers(),
        recorded,
        "premise: the bind moved what it records"
    );
    let bind_writes = binder.kernel.writes.borrow().len();
    // The bind's own starts stand in the record ahead of the release's.
    let bind_starts = binder.kernel.starts.borrow().len();
    // One reply for the refused release's read; the control reads the fixture's own line.
    (binder.kernel.queued.borrow_mut()).insert(VERSION.to_owned(), [Some(line.to_owned())].into());
    let below = release(&fixture, &binder);
    let driver_writes = binder.kernel.writes.borrow().len() - bind_writes;
    let started = binder.kernel.starts.borrow()[bind_starts..].to_vec();
    let below_drivers = drivers();
    binder.kernel.runs.borrow_mut().clear();
    let at = release(&fixture, &binder);
    let at_drivers = drivers();
    drop(binder);
    drop(fixture);
    assert_eq!(
        (
            below.ended.as_str(),
            below.record_kept,
            &below.runs[..],
            &started[..],
            driver_writes,
            below_drivers
        ),
        (
            "step:network",
            true,
            &[VERSION.to_owned()][..],
            &[VERSION.to_owned()][..],
            0,
            recorded
        ),
        "(the release's end, the record kept, the command lines, the processes started, the \
         driver writes, the drivers of the controller and the ENI) under {line:?} over a record \
         with the volume {volume:?}"
    );
    assert_eq!(
        (
            at.ended.as_str(),
            at.record_kept,
            wrote_the_eni_alone(&at),
            at_drivers
        ),
        (
            "ok",
            false,
            true,
            [Some("nvme".to_owned()), Some("ena".to_owned())]
        ),
        "the control, under the fixture's own tool, over a record with the volume {volume:?}: \
         {:?}",
        at.runs
    );
}

/// An `ip` below 6.2.0 is refused ahead of a release's first driver write,
/// iproute2 6.0.0 and 6.1.0 alike, over a record of the ENI alone
/// ([`refused_below_then_released`]).
#[test]
fn a_release_under_a_tool_below_the_floor_fails_ahead_of_its_first_driver_write() {
    for line in BELOW {
        refused_below_then_released(line, None);
    }
}

/// An `ip` of iproute2 6.1.0 is refused ahead of a release's first driver
/// write over a record that holds the controller beside the ENI as well
/// ([`refused_below_then_released`]). A release restores the controller
/// ahead of the ENI, so a release that held the tool to the floor behind
/// the controller's restore passes the record of an ENI alone and fails
/// here, at its driver writes and at the controller's driver.
#[test]
fn a_release_below_the_floor_writes_no_driver_file_of_a_recorded_controller() {
    refused_below_then_released(BELOW[1], Some(VOLUME));
}

/// What a bind of the fixture's ENI did on a host whose `ip -V` answers
/// `reply`, `None` for a run that fails: the bind's answer, the command
/// lines it ran, the processes it started, the count of its driver writes
/// and whether it left a record.
fn bound_under(
    reply: Option<&str>,
) -> (Result<(), BindError>, Vec<String>, Vec<String>, usize, bool) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), reply.map(str::to_owned));
    let answer = bind_eni(&binder, None, &FakeMetadata::new()).map(drop);
    let runs = binder.kernel.runs.borrow().clone();
    let starts = binder.kernel.starts.borrow().clone();
    let driver_writes = binder.kernel.writes.borrow().len();
    let record = mappings_path(&fixture.state_dir()).exists();
    drop(binder);
    drop(fixture);
    (answer, runs, starts, driver_writes, record)
}

/// The reader's refusal that a bind's failed read of the tool's version
/// carries, where the bind answered `IpVersion` with one.
fn version_refusal(answer: &Result<(), BindError>) -> Option<&Refusal> {
    match answer {
        Err(BindError::IpVersion(error)) => error.get_ref()?.downcast_ref(),
        _ => None,
    }
}

/// An `ip` below 6.2.0 is refused ahead of a bind's first other `ip`
/// process, iproute2 6.0.0 and 6.1.0 alike:
/// the bind of an ENI answers `IpVersion` with the reader's refusal of that
/// version, which prints as `Eni(Unverifiable("version"))` with the
/// version behind it, starts no `ip`
/// beside the read of the version, fed or unfed, writes no driver file
/// and leaves no record.
#[test]
fn a_bind_under_a_tool_below_the_floor_is_refused_ahead_of_its_first_other_ip_process() {
    let below = [Version(6, 0, 0), Version(6, 1, 0)];
    for (line, version) in BELOW.into_iter().zip(below) {
        let (answer, runs, starts, driver_writes, record) = bound_under(Some(line));
        assert_eq!(
            version_refusal(&answer),
            Some(&Refusal::Below(version)),
            "{line:?}: {answer:?}"
        );
        let printed = answer.expect_err("the bind is refused").to_string();
        let Version(major, minor, patch) = version;
        assert_eq!(
            printed,
            format!(
                "Eni(Unverifiable(\"version\")): the host's `ip` is iproute2 \
                 {major}.{minor}.{patch}, below 6.2.0"
            ),
            "the refusal's line under {line:?}"
        );
        assert_eq!(
            (&runs[..], &starts[..], driver_writes, record),
            (
                &[VERSION.to_owned()][..],
                &[VERSION.to_owned()][..],
                0,
                false
            ),
            "(the command lines, the processes started, the driver writes, a record) of the bind \
             refused under {line:?}"
        );
    }
}

/// A version line outside the one form the binder takes refuses a bind as
/// a version below the floor does: here the line of an `ip` that names its
/// release by a snapshot's date, as older releases of iproute2 printed it,
/// and the
/// fixture's own line with a word behind it. The bind answers `IpVersion`
/// with the reader's refusal of the line, starts no `ip` beside the read
/// of the version, writes no driver file and leaves no record. A bind that
/// admitted a line it cannot read would go on to its capture.
#[test]
fn a_bind_under_a_version_line_outside_the_form_is_refused_ahead_of_its_first_other_ip_process() {
    let outside = [
        "ip utility, iproute2-ss200127\n",
        "ip utility, iproute2-6.10.0, libbpf 1.6.1 patched\n",
    ];
    for line in outside {
        let (answer, runs, starts, driver_writes, record) = bound_under(Some(line));
        assert_eq!(
            version_refusal(&answer),
            Some(&Refusal::VersionLine),
            "{line:?}: {answer:?}"
        );
        assert_eq!(
            (&runs[..], &starts[..], driver_writes, record),
            (
                &[VERSION.to_owned()][..],
                &[VERSION.to_owned()][..],
                0,
                false
            ),
            "(the command lines, the processes started, the driver writes, a record) of the bind \
             refused under {line:?}"
        );
    }
}

/// A bind whose run of `ip -V` fails answers with that run's own error:
/// `IpVersion` carries it, and the refusal prints it behind the name
/// `Eni(Unverifiable("version"))`, so the line an operator reads tells a
/// failed run from an old tool. The bind starts no `ip` beside that run,
/// writes no driver file and leaves no record. A bind that answered every
/// failure of the read with the word `version` alone fails here.
#[test]
fn a_bind_whose_version_read_fails_answers_with_the_run_s_own_error() {
    let (answer, runs, starts, driver_writes, record) = bound_under(None);
    let carried = match &answer {
        Err(BindError::IpVersion(error)) => Some((error.kind(), error.to_string())),
        _ => None,
    };
    assert_eq!(
        carried,
        Some((std::io::ErrorKind::Other, "refused".to_owned())),
        "the error of the fake's failed run, carried through: {answer:?}"
    );
    assert_eq!(
        answer.expect_err("the bind is refused").to_string(),
        "Eni(Unverifiable(\"version\")): refused",
        "the refusal's line"
    );
    assert_eq!(
        (&runs[..], &starts[..], driver_writes, record),
        (
            &[VERSION.to_owned()][..],
            &[VERSION.to_owned()][..],
            0,
            false
        ),
        "(the command lines, the processes started, the driver writes, a record) of the bind"
    );
}

/// A release reads the tool's version behind its checks of the recorded
/// devices and behind its group guards, so a record whose device fails its
/// check, or whose VFIO group another process holds, is refused by that
/// check with no `ip` process started, also on a host whose `ip` is below
/// the floor. The recorded ENI first shows a PCI device ID that is no
/// ENA's and the release answers `NotRecorded`; then its group file is
/// held and the release answers `VfioInUse`; each time it runs no command
/// and keeps the record. With both put back, the control reads the
/// version and fails at its `network` step. A release that read the
/// version ahead of the device checks or of the guards would answer the
/// first two as it answers the control.
#[test]
fn a_release_reads_the_tool_s_version_behind_its_device_checks_and_its_group_guards() {
    let (fixture, binder) = bound();
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), Some(BELOW[1].to_owned()));
    let started = binder.kernel.starts.borrow().len();
    let record = mappings_path(&fixture.state_dir());
    // What a refused release left: its command lines, the processes it started, the record.
    let left = || {
        (
            binder.kernel.runs.borrow().clone(),
            binder.kernel.starts.borrow().len() - started,
            record.exists(),
        )
    };
    let device = format!("sys/bus/pci/devices/{ENI_BDF}/device");
    fixture.file(&device, "0x8061\n");
    let unrecorded = binder.release(&[]);
    assert!(
        matches!(unrecorded, Err(BindError::NotRecorded(_))),
        "a recorded ENI whose PCI device ID is no ENA's: {unrecorded:?}"
    );
    assert_eq!(left(), (vec![], 0, true), "behind the refused device");
    fixture.file(&device, "0xec21\n");
    let group = (fixture.host.dev).join(format!("vfio/noiommu-{}", group_of(ENI_BDF)));
    fixture.hold(&group);
    let held = binder.release(&[]);
    assert!(
        matches!(held, Err(BindError::VfioInUse)),
        "a recorded ENI whose group file another process holds: {held:?}"
    );
    assert_eq!(left(), (vec![], 0, true), "behind the held group");
    fixture.unhold(&group);
    let below = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        (below.ended.as_str(), below.record_kept, &below.runs[..]),
        ("step:network", true, &[VERSION.to_owned()][..]),
        "the control: the same release once the device and its group pass their checks"
    );
}

/// The error a release's `network` step fails with where each of its link
/// listings prints `listing`: the error's kind and the reader's refusal it
/// carries.
fn first_listing_failure(listing: String) -> (std::io::ErrorKind, Option<Refusal>) {
    let (fixture, binder) = bound();
    (binder.kernel.outputs.borrow_mut()).insert(LINKS.to_owned(), Some(listing));
    let answer = binder.release(&[]);
    let commands: Vec<String> = (binder.kernel.runs.borrow().iter())
        .filter(|run| !lists(run))
        .cloned()
        .collect();
    let kept = mappings_path(&fixture.state_dir()).exists();
    drop(binder);
    drop(fixture);
    assert_eq!(
        (commands, kept),
        (Vec::new(), true),
        "(the commands, the record kept) of a release refused at its first listing"
    );
    match answer {
        Err(BindError::Step {
            step: "network",
            error: Some(error),
            ..
        }) => {
            let refusal = (error.get_ref())
                .and_then(|inner| inner.downcast_ref::<Refusal>())
                .cloned();
            (error.kind(), refusal)
        }
        other => panic!("the release ended otherwise than at its network step: {other:?}"),
    }
}

/// A first listing that shows no one device for the release's word fails
/// the `network` step as `NotFound`, with the reader's refusal: no device
/// at the ENI's interface index, two devices at it, and the word `if6` as
/// the name of another device. A conversion of the reader's refusals that
/// gave these the kind of a text outside the form fails here.
#[test]
fn a_first_listing_with_no_one_device_for_the_word_fails_the_network_step_as_not_found() {
    let eni = || Link::ether(6, "ens6", ENI_MAC);
    let rows = [
        (vec![Link::ether(5, "ens5", OTHER_MAC)], Refusal::Absent(6)),
        (
            vec![eni(), Link::ether(6, "ens9", OTHER_MAC)],
            Refusal::Twice(6),
        ),
        (
            vec![Link::ether(5, "if6", OTHER_MAC), eni()],
            Refusal::Held { index: 6, by: 5 },
        ),
    ];
    for (links, refusal) in rows {
        assert_eq!(
            first_listing_failure(fake_links::json(&links)),
            (std::io::ErrorKind::NotFound, Some(refusal.clone())),
            "{refusal:?}"
        );
    }
}

/// A first listing outside the closed form fails the `network` step as
/// `InvalidData`, with the reader's refusal: a space ahead of the array's
/// close, an element that is no object, and a device with no `ifname`. A
/// conversion of the reader's refusals that gave these the kind of a
/// device that is not found fails here.
#[test]
fn a_first_listing_outside_the_form_fails_the_network_step_as_invalid_data() {
    let listed = fake_links::json(&[Link::ether(6, "ens6", ENI_MAC)]);
    let spaced = listed.replace("}]", "} ]");
    assert_ne!(spaced, listed, "premise: the array closes behind an object");
    let nameless = listed.replace("\"ifname\":\"ens6\",", "");
    assert_ne!(nameless, listed, "premise: the listing names the device");
    let invalid = std::io::ErrorKind::InvalidData;
    let form = first_listing_failure(spaced);
    assert!(
        matches!(form, (kind, Some(Refusal::Form { .. })) if kind == invalid),
        "a space ahead of the array's close: {form:?}"
    );
    assert_eq!(
        first_listing_failure("[6]\n".to_owned()),
        (invalid, Some(Refusal::Element)),
        "an element that is no object"
    );
    assert_eq!(
        first_listing_failure(nameless),
        (invalid, Some(Refusal::Member("ifname"))),
        "a device with no `ifname`"
    );
}

/// A first listing outside the closed form fails the release at its
/// `network` step before any command, with the record kept: here the
/// listing is JSON that names the ENI alone at its index, with a space
/// ahead of the array's close.
#[test]
fn a_first_listing_outside_the_closed_form_fails_the_release_before_any_command() {
    let (fixture, binder) = bound();
    let spaced = fake_links::json(&[Link::ether(6, "ens6", ENI_MAC)]).replace("}]", "} ]");
    assert!(spaced.ends_with("} ]\n"), "premise: {spaced:?}");
    (binder.kernel.outputs.borrow_mut()).insert(LINKS.to_owned(), Some(spaced));
    let seen = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        (commands(&seen), seen.ended.as_str(), seen.record_kept),
        (vec![], "step:network", true),
        "(the commands, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// A bind and a release of a volume alone name no ENI: neither reads the
/// tool's version and neither starts an `ip` process, so both run to their
/// end on a host whose `ip` is below the floor.
#[test]
fn a_bind_and_a_release_that_name_no_eni_start_no_ip_and_meet_no_floor() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), Some(BELOW[1].to_owned()));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
    let bind_runs = binder.kernel.runs.borrow().clone();
    let released = binder.release(&[]);
    let runs = binder.kernel.runs.borrow().clone();
    // A process can be started and never fed: the record of starts holds it where the command
    // lines do not.
    let ip_starts: Vec<String> = (binder.kernel.starts.borrow().iter())
        .filter(|start| start.split_whitespace().next() == Some("ip"))
        .cloned()
        .collect();
    drop(binder);
    drop(fixture);
    assert!(bound.is_ok() && released.is_ok(), "{bound:?}, {released:?}");
    assert_eq!(
        (bind_runs, runs, ip_starts),
        (vec![], vec![], vec![]),
        "(the command lines of the bind, those of the bind and the release, the ip processes \
         either started)"
    );
}

/// A link listing that holds numbers of another form in members a release
/// does not read restores as one without them: the `link_netnsid` of `-1`
/// that `ip` prints for a link whose peer's network namespace has no id,
/// and a bridge's timers as fractions, as `ip` prints them where it is
/// asked for `-details`. The first listing reads neither member, finds
/// the ENI alone at its index, and the release restores the ENI and
/// removes the record.
#[test]
fn a_release_beside_a_bridge_and_a_link_of_an_unnamed_namespace_restores_the_eni() {
    let bridge = Link::ether(9, "docker0", "02:42:ac:11:00:01").with(
        ",\"linkinfo\":{\"info_kind\":\"bridge\",\"info_data\":{\"forward_delay\":1500,\
         \"hello_timer\":0.00,\"tcn_timer\":0.00,\"topology_change_timer\":0.00,\"gc_timer\":98.16}}",
    );
    let veth = Link::ether(11, "veth0", "5a:00:00:00:00:0b")
        .with(",\"link_netnsid\":-1,\"linkinfo\":{\"info_kind\":\"veth\"}");
    let mut links = links_beside(Link::ether(5, "ens5", OTHER_MAC));
    links.extend([bridge, veth]);
    let seen = released_beside(&links);
    assert_eq!(
        (
            wrote_the_eni_alone(&seen),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "ok", false),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// A link's alias that holds a newline names no device and holds no word:
/// the first listing and the route read's link listing each read the alias
/// as one string, find the ENI alone at its index and the word `if6` on no
/// other device, and the release restores the ENI and removes the record.
#[test]
fn an_alias_that_holds_a_newline_leaves_the_first_listing_the_eni() {
    let seen = released_beside(&links_beside(
        Link::ether(5, "ens5", OTHER_MAC).alias("uplink\nof rack 4"),
    ));
    assert_eq!(
        (
            wrote_the_eni_alone(&seen),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "ok", false),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// An alias with a backslash ahead of the words `altname if6` is an alias
/// and no alternative name: both link listings of a release read
/// `altnames` alone for a device's alternative names, so the release
/// restores the ENI and removes the record.
#[test]
fn an_alias_with_a_backslash_ahead_of_altname_gives_its_device_no_altname() {
    let seen = released_beside(&links_beside(
        Link::ether(5, "ens5", OTHER_MAC).alias("x\\ altname if6"),
    ));
    assert_eq!(
        (
            wrote_the_eni_alone(&seen),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "ok", false),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// An alias whose words behind a newline spell a link line of the ENI's
/// index, as `6:`, `+6:` or `06:` opens one, is no second device at the
/// index: each link listing of a release counts objects, of which one
/// carries the index, so the release restores the ENI and removes the
/// record, in each spelling.
#[test]
fn an_alias_that_spells_a_link_line_of_the_index_is_no_second_device_there() {
    for spelled in ["6:", "+6:", "06:"] {
        let alias = format!("uplink\n{spelled} if6: <BROADCAST> mtu 1500");
        let seen = released_beside(&links_beside(
            Link::ether(5, "ens5", OTHER_MAC).alias(&alias),
        ));
        assert_eq!(
            (
                wrote_the_eni_alone(&seen),
                seen.ended.as_str(),
                seen.record_kept
            ),
            (true, "ok", false),
            "{spelled}: (every command names if6 and the MTU's is first, the release's end, the \
             record kept): {:?}",
            seen.runs
        );
    }
}

/// A device whose name holds an `@` holds the word `if6` only where its
/// whole name is `if6`. A device named `if6@x` does not: the release
/// restores the ENI and removes the record. A device
/// named `if6` that is stacked on `x` holds the word: the first listing
/// refuses it, and the release runs no command.
#[test]
fn a_name_that_holds_an_at_sign_holds_the_word_only_as_its_whole_name() {
    let named = released_beside(&links_beside(Link::ether(5, "if6@x", OTHER_MAC)));
    let stacked = released_beside(&links_beside(Link::ether(5, "if6", OTHER_MAC).on("x")));
    assert_eq!(
        (
            wrote_the_eni_alone(&named),
            named.ended.as_str(),
            named.record_kept
        ),
        (true, "ok", false),
        "a device named if6@x: {:?}",
        named.runs
    );
    assert_eq!(
        (
            commands(&stacked),
            stacked.ended.as_str(),
            stacked.record_kept
        ),
        (vec![], "step:network", true),
        "a device named if6 on x: {:?}",
        stacked.runs
    );
}
