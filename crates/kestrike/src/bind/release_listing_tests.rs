//! The device a release's first listing takes for the word `if<N>`, and
//! the tool version a bind and a release run under.
//!
//! A release names the ENI to `ip` by the word `if<N>` of its interface
//! index, and `ip` reads that word as a name or an alternative name ahead
//! of reading it as an index. The release's first listing shows whether
//! another device holds the word, and no command runs where it does or
//! where the listing does not show one device at the index.
//!
//! Each case binds the fixture's ENI alone, describes the host's links
//! once ([`fake_links::script`]), runs `Binder::release` over the fake
//! kernel and reads what the release did from the kernel's command log
//! and write log. A restore's route read lists the same links as `ip -o`
//! lines, behind the addresses, and refuses a line it cannot read: a case
//! whose links print such a line ends at the `network` step there, with
//! the record kept and every command it ran naming the ENI.

use std::fs;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_eni, bind_volume, new_binder};
use super::eni::EniError;
use super::fake_links::{self, LINKS, Link, VERSION};
use super::fixture::{ENI_MAC, FakeKernel, FakeMetadata, Fixture, VOLUME};
use super::replay_control::lists;

/// The first command of every restore of the fixture's ENI.
const MTU: &str = "ip link set dev if6 mtu 9001";
/// The MAC of the fixture's other device, `ens5` at the interface index 5.
const OTHER_MAC: &str = "0a:00:00:00:00:01";
/// A version line of an iproute2 below the floor.
const BELOW: &str = "ip utility, iproute2-6.0.0, libbpf 0.8.1\n";

/// What one release did, in plain values.
#[derive(Debug)]
struct Seen {
    /// `ok`, `step:<name>` for `BindError::Step`, else the error's `Debug` form.
    ended: String,
    /// Whether the binding record stands byte for byte as the bind wrote it.
    record_kept: bool,
    /// Every command line the release ran, in order.
    runs: Vec<String>,
    /// How many driver files the release wrote.
    driver_writes: usize,
}

impl Seen {
    /// The command lines that are no listing: each sets or replaces state.
    fn commands(&self) -> Vec<&str> {
        (self.runs.iter())
            .map(String::as_str)
            .filter(|run| !(*run == VERSION || *run == LINKS || lists(run)))
            .collect()
    }

    /// Whether the release ran a command, its first set the ENI's MTU, and
    /// every command names the ENI by its index's word behind `dev`.
    fn wrote_the_eni_alone(&self) -> bool {
        let commands = self.commands();
        let on_if6 = |run: &&str| {
            let mut words = run.split_whitespace().skip_while(|word| *word != "dev");
            words.nth(1) == Some("if6")
        };
        commands.first() == Some(&MTU) && commands.iter().all(on_if6)
    }
}

/// A fixture host whose ENI is bound alone, with empty command and write logs.
fn bound() -> (Fixture, Binder<FakeKernel>) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the ENI-only bind succeeds");
    binder.kernel.runs.borrow_mut().clear();
    binder.kernel.writes.borrow_mut().clear();
    (fixture, binder)
}

/// Runs a release and records what it did. It asserts nothing.
fn release(fixture: &Fixture, binder: &Binder<FakeKernel>) -> Seen {
    let before = fs::read(mappings_path(&fixture.state_dir())).ok();
    let ended = match binder.release(&[]) {
        Ok(()) => "ok".to_owned(),
        Err(BindError::Step { step, .. }) => format!("step:{step}"),
        Err(other) => format!("{other:?}"),
    };
    Seen {
        ended,
        record_kept: before.is_some()
            && fs::read(mappings_path(&fixture.state_dir())).ok() == before,
        runs: binder.kernel.runs.borrow().clone(),
        driver_writes: binder.kernel.writes.borrow().len(),
    }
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

/// An `ip` below 6.1.0 is refused ahead of a release's first driver write:
/// the release reads the tool's version, fails at its `network` step with
/// the record kept, runs no other `ip` process and writes no driver file.
/// The version line of the fixture's own tool is the control, under which
/// the same release restores the ENI.
#[test]
fn a_release_under_a_tool_below_the_floor_fails_ahead_of_its_first_driver_write() {
    let (fixture, binder) = bound();
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), Some(BELOW.to_owned()));
    let below = release(&fixture, &binder);
    (binder.kernel.outputs.borrow_mut()).insert(
        VERSION.to_owned(),
        Some(fake_links::VERSION_LINE.to_owned()),
    );
    binder.kernel.runs.borrow_mut().clear();
    let at = release(&fixture, &binder);
    drop(binder);
    drop(fixture);
    assert_eq!(
        (
            below.ended.as_str(),
            below.record_kept,
            &below.runs[..],
            below.driver_writes
        ),
        ("step:network", true, &[VERSION.to_owned()][..], 0),
        "(the release's end, the record kept, the command lines, the driver writes) under {BELOW:?}"
    );
    assert_eq!(
        (at.ended.as_str(), at.record_kept, at.wrote_the_eni_alone()),
        ("ok", false, true),
        "the control, under the fixture's own tool: {:?}",
        at.runs
    );
}

/// An `ip` below 6.1.0 is refused ahead of a bind's first `ip` process:
/// the bind of an ENI answers `Unverifiable("version")`, starts no `ip`
/// beside the read of the version, writes no driver file and leaves no
/// record.
#[test]
fn a_bind_under_a_tool_below_the_floor_is_refused_ahead_of_its_first_ip_process() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), Some(BELOW.to_owned()));
    let answer = bind_eni(&binder, None, &FakeMetadata::new()).map(drop);
    let runs = binder.kernel.runs.borrow().clone();
    let driver_writes = binder.kernel.writes.borrow().len();
    let record = mappings_path(&fixture.state_dir()).exists();
    drop(binder);
    drop(fixture);
    assert!(
        matches!(
            answer,
            Err(BindError::Eni(EniError::Unverifiable("version")))
        ),
        "{answer:?}"
    );
    assert_eq!(
        (&runs[..], driver_writes, record),
        (&[VERSION.to_owned()][..], 0, false),
        "(the command lines, the driver writes, a record) of the refused bind"
    );
}

/// A bind and a release of a volume alone name no ENI: neither reads the
/// tool's version and neither starts an `ip` process, so both run to their
/// end on a host whose `ip` is below the floor.
#[test]
fn a_bind_and_a_release_that_name_no_eni_start_no_ip_and_meet_no_floor() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    (binder.kernel.outputs.borrow_mut()).insert(VERSION.to_owned(), Some(BELOW.to_owned()));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map(drop);
    let bind_runs = binder.kernel.runs.borrow().clone();
    let released = binder.release(&[]);
    let runs = binder.kernel.runs.borrow().clone();
    drop(binder);
    drop(fixture);
    assert!(bound.is_ok() && released.is_ok(), "{bound:?}, {released:?}");
    assert_eq!(
        (bind_runs, runs),
        (vec![], vec![]),
        "(the command lines of the bind, those of the bind and the release)"
    );
}

/// A host with a bridge, whose timers `ip` prints as fractions under
/// `-details`, and with a link whose peer's network namespace has no id,
/// which `ip` prints as a `link_netnsid` of `-1`, releases as a host
/// without them: the first listing reads neither member, finds the ENI
/// alone at its index, and the release restores the ENI and removes the
/// record.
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
            seen.wrote_the_eni_alone(),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "ok", false),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// A link's alias that holds a newline names no device and holds no word:
/// the first listing reads the alias as one string, finds the ENI alone at
/// its index and the word `if6` on no other device, and the release's
/// commands go to the ENI. The route read lists the same links as lines,
/// where the words behind the newline open a line with no index, so the
/// release ends at its `network` step behind the addresses with the record
/// kept.
#[test]
fn an_alias_that_holds_a_newline_leaves_the_first_listing_the_eni() {
    let seen = released_beside(&links_beside(
        Link::ether(5, "ens5", OTHER_MAC).alias("uplink\nof rack 4"),
    ));
    assert_eq!(
        (
            seen.wrote_the_eni_alone(),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "step:network", true),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// An alias with a backslash ahead of the words `altname if6` is an alias
/// and no alternative name: the first listing reads `altnames` alone for a
/// device's alternative names, so the release's commands go to the ENI.
/// The route read's lines print the alias's backslash as the listing
/// prints its own separator and refuse the read, so the release ends at
/// its `network` step behind the addresses with the record kept.
#[test]
fn an_alias_with_a_backslash_ahead_of_altname_gives_its_device_no_altname() {
    let seen = released_beside(&links_beside(
        Link::ether(5, "ens5", OTHER_MAC).alias("x\\ altname if6"),
    ));
    assert_eq!(
        (
            seen.wrote_the_eni_alone(),
            seen.ended.as_str(),
            seen.record_kept
        ),
        (true, "step:network", true),
        "(every command names if6 and the MTU's is first, the release's end, the record kept): {:?}",
        seen.runs
    );
}

/// An alias whose words behind a newline spell a link line of the ENI's
/// index, as `6:`, `+6:` or `06:` opens one, is no second device at the
/// index: the first listing counts objects, of which one carries the
/// index, so the release's commands go to the ENI. The route read's lines
/// refuse the read in each spelling, and the release ends at its `network`
/// step behind the addresses with the record kept.
#[test]
fn an_alias_that_spells_a_link_line_of_the_index_is_no_second_device_there() {
    for spelled in ["6:", "+6:", "06:"] {
        let alias = format!("uplink\n{spelled} if6: <BROADCAST> mtu 1500");
        let seen = released_beside(&links_beside(
            Link::ether(5, "ens5", OTHER_MAC).alias(&alias),
        ));
        assert_eq!(
            (
                seen.wrote_the_eni_alone(),
                seen.ended.as_str(),
                seen.record_kept
            ),
            (true, "step:network", true),
            "{spelled}: (every command names if6 and the MTU's is first, the release's end, the \
             record kept): {:?}",
            seen.runs
        );
    }
}

/// A device whose name holds an `@` holds the word `if6` only where its
/// whole name is `if6`. A device named `if6@x` does not, and the release's
/// commands go to the ENI; the route read's lines print that name as they
/// print a device `if6` stacked on `x`, and refuse the read. A device
/// named `if6` that is stacked on `x` holds the word: the first listing
/// refuses it, and the release runs no command.
#[test]
fn a_name_that_holds_an_at_sign_holds_the_word_only_as_its_whole_name() {
    let named = released_beside(&links_beside(Link::ether(5, "if6@x", OTHER_MAC)));
    let stacked = released_beside(&links_beside(Link::ether(5, "if6", OTHER_MAC).on("x")));
    assert_eq!(
        (
            named.wrote_the_eni_alone(),
            named.ended.as_str(),
            named.record_kept
        ),
        (true, "step:network", true),
        "a device named if6@x: {:?}",
        named.runs
    );
    assert_eq!(
        (
            stacked.commands(),
            stacked.ended.as_str(),
            stacked.record_kept
        ),
        (vec![], "step:network", true),
        "a device named if6 on x: {:?}",
        stacked.runs
    );
}
