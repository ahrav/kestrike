//! What a capture reads of its JSON listing of the host's links and IPv4
//! rules: the device each IPv4 rule is attached to.
//!
//! The kernel resolves the name a rule selects by, its `iif` or `oif`,
//! to a device's index when the rule is made, matches by that index from
//! then on, and marks a selector as detached where the rule is attached
//! to no device by it. The mark says nothing of the name: a rule made by an
//! alternative name of a device still selects the device once the name
//! is taken off it, and lists with no mark, though no link holds the
//! name. A run on Linux 6.1.193 with iproute2 6.10.0 shows it for an
//! IPv4 rule: the printed line and the JSON object are the same with the
//! name on the device and with the name taken off, no link holds the
//! name, and a route lookup by the device still takes the rule's table.
//! The capture refuses such a rule with `rules`, whichever device it
//! was made for: the rule may still select the ENI, the bind would then
//! detach it, and no release attaches it again.
//!
//! Each case of a capture's answer captures the fixture's ENI, `ens6` at
//! the interface index 6, through `Host::net_state` on the fixture's two
//! hosts: one without
//! IPv6, whose network namespace holds no `if_inet6`, and one with IPv6.
//! The case of the fixture's own form reads the fixture's kernel on both
//! hosts and captures nothing, and the case of the shared bound captures
//! on the host without IPv6 alone.
//! `ens5` at the index 5 is the fixture's other device. A case scripts
//! the host's IPv4 rules as the printed listing shows them, and the
//! fixture's kernel prints the same rules as JSON beside the host's
//! links for the capture's program of the links and the IPv4 rules
//! (`READ4`). A case whose rule selects by a name that a printed line
//! cannot carry, or whose link listing is not the host's own, scripts
//! those listings itself.

use super::eni::{EniClass, EniError, NetState};
use super::eni_classes_tests::{set, with_ipv6};
use super::fake_links::{self, Link};
use super::fake_routes::{READ4, READ6, RULES4_PRINTED, Rule, rules_json, rules4_json};
use super::fake_routes4;
use super::fixture::{ENI_MAC, FakeKernel, Fixture};
use super::host::Kernel;
use super::listing;

/// What a capture answers on the host without IPv6 and on the host with
/// IPv6, in that order.
type Captured = [Result<NetState, EniError>; 2];

/// A rule above the kernel's own that looks the table 7 up, and the
/// priority it stands at.
const PRIORITY: u32 = 32765;

/// The fixture's two hosts: one whose network namespace holds no
/// `if_inet6`, and one with IPv6 whose ENI holds its link-local address.
fn hosts() -> [(Fixture, FakeKernel); 2] {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    [(fixture, kernel), with_ipv6()]
}

/// What a capture answers on each of the two hosts once `script` has
/// scripted the host's kernel.
fn captured(script: impl Fn(&FakeKernel)) -> Captured {
    hosts().map(|(fixture, kernel)| {
        script(&kernel);
        fake_routes4::net_state(&fixture.host, &kernel, "ens6")
    })
}

/// The class of rules a capture's listings give on each of the two hosts
/// once `script` has scripted the host's kernel.
fn classed(script: impl Fn(&FakeKernel)) -> [EniClass; 2] {
    hosts().map(|(fixture, kernel)| {
        script(&kernel);
        let (_, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        kept.classes().rules
    })
}

/// The printed IPv4 rule listing of a host that holds `rule`, one line
/// or several with a line feed between two and none behind the last,
/// above the kernel's main and default rules.
fn printed(rule: &str) -> String {
    format!(
        "0:\tfrom all lookup local\n{rule}\n32766:\tfrom all lookup main\n\
         32767:\tfrom all lookup default\n"
    )
}

/// Scripts `kernel` to hold `rule` in its printed IPv4 rule listing.
fn hold(kernel: &FakeKernel, rule: &str) {
    set(kernel, RULES4_PRINTED, Some(printed(rule)));
}

/// The JSON IPv4 rule listing of a host that holds `rule` among the
/// kernel's three, as `ip -4 -json -details -N rule show` prints it.
fn listed(rule: Rule) -> String {
    let own = |priority, table| Rule::lookup(priority, table).protocol(2);
    rules_json(&[own(0, 255), rule, own(32766, 254), own(32767, 253)])
}

/// A rule at [`PRIORITY`] that looks the table 7 up, as a caller adds it
/// with no protocol.
fn rule() -> Rule {
    Rule::lookup(PRIORITY, 7).protocol(0)
}

/// Scripts `kernel` to list `links` for the capture's program of the
/// links and the IPv4 rules.
fn link(kernel: &FakeKernel, links: &[Link]) {
    set(kernel, READ4[0], Some(fake_links::json_numeric(links)));
}

/// A further Ethernet device of the host at the interface index `index`.
fn other(index: u32, name: &str) -> Link {
    Link::ether(index, name, "0a:00:00:00:00:09")
}

/// The fixture's two devices as a link listing shows them.
fn own_links() -> [Link; 2] {
    [
        Link::ether(5, "ens5", "0a:00:00:00:00:01"),
        Link::ether(6, "ens6", ENI_MAC),
    ]
}

fn refused(detail: &'static str) -> Captured {
    [(); 2].map(|()| Err(EniError::Unverifiable(detail)))
}

/// An IPv4 rule whose `iif` or `oif` no link holds, and which the kernel
/// does not mark as detached, refuses the capture with `rules`, on a host
/// with IPv6 and on one without, and stands in the class of rules by its
/// members. The printed lines are those a real kernel listed for a rule
/// made by the alternative name `uplink0` once the name was taken off
/// its device.
///
/// The first two rows hold such a rule, by `iif` and by `oif`. A capture
/// that held an IPv4 rule's words against the ENI's names and addresses
/// alone passes both, a hold of `iif` alone passes the second, and a hold
/// that rests on the IPv6 program's link listing passes both on the host
/// without IPv6. The controls: the same two rules with the kernel's mark,
/// which select no device, where a hold that read no mark would refuse;
/// a rule whose name the fixture's other device holds as its name; and
/// one whose name that device holds as an alternative name, where a hold
/// against a link's name alone would refuse.
///
/// A mark on one selector excuses no other. A rule whose `iif` carries
/// the kernel's mark and whose `oif` no link holds refuses with `rules`,
/// and so does the rule the other way round, where a judgment that took
/// a mark on either selector for the whole rule gives the state. The
/// control carries the mark on both.
#[test]
fn an_ipv4_rule_that_is_attached_to_a_name_no_link_holds_refuses_the_capture() {
    let alone = captured(|_| {});
    assert!(
        alone.iter().all(Result::is_ok),
        "premise: the fixture's ENI is captured on both hosts: {alone:?}"
    );
    let beside = |rule: &'static str| captured(move |kernel| hold(kernel, rule));
    assert_eq!(
        [
            beside("32765:\tfrom all iif uplink0 lookup 7"),
            beside("32765:\tfrom all oif uplink0 lookup 7"),
        ],
        [refused("rules"), refused("rules")],
        "(a rule attached to a name no link holds, by `iif` and by `oif`)"
    );
    assert_eq!(
        [
            beside("32765:\tfrom all iif uplink0 [detached] lookup 7"),
            beside("32765:\tfrom all oif uplink0 [detached] lookup 7"),
            beside("32765:\tfrom all iif ens5 lookup 7"),
            beside("32765:\tfrom all oif ens5 lookup 7"),
        ],
        [alone.clone(), alone.clone(), alone.clone(), alone.clone()],
        "(the two with the kernel's mark of a detached name; a rule whose name the fixture's \
         other device holds, by `iif` and by `oif`)"
    );
    assert_eq!(
        [
            beside("32765:\tfrom all iif uplink0 [detached] oif uplink1 lookup 7"),
            beside("32765:\tfrom all iif uplink1 oif uplink0 [detached] lookup 7"),
            beside("32765:\tfrom all iif uplink0 [detached] oif uplink1 [detached] lookup 7"),
        ],
        [refused("rules"), refused("rules"), alone.clone()],
        "(a rule with the mark on its `iif` and a name no link holds as its `oif`; the same the \
         other way round; the control with the mark on both)"
    );
    let [ens5, ens6] = own_links();
    let renamed = [ens5.altname("uplink0"), ens6];
    for selector in ["iif", "oif"] {
        let line = format!("32765:\tfrom all {selector} uplink0 lookup 7");
        let held = captured(|kernel| {
            hold(kernel, &line);
            link(kernel, &renamed);
        });
        assert_eq!(
            held, alone,
            "{selector}: the other device holds the name as an alternative name"
        );
    }
    let listed = classed(|kernel| hold(kernel, "32765:\tfrom all iif uplink0 lookup 7"));
    let expected = EniClass {
        listed: vec!["priority 32765 src all iif uplink0 table 7 protocol 0".to_owned()],
        whole: true,
    };
    assert_eq!(listed, [expected.clone(), expected]);
}

/// The name a rule selects by is one member of its JSON object, held
/// whole, and the kernel's mark is a member of its own. The kernel takes
/// an alternative name with white space in it, and the tool prints the
/// name as it stands in a rule's line, so a reader of the line's words
/// takes `up link` for the name `up`, and takes the name `x [detached]`
/// for the name `x` with the kernel's mark.
///
/// A rule by the name `up link` that no link holds refuses with `rules`;
/// it is captured where a link holds `up link`, and refuses where one
/// link is named `up` and another `link`, which a hold by words passes.
/// A rule by the name `x [detached]` with no mark refuses with `rules`,
/// and the rule by the name `x` with the mark, whose printed line is the
/// same line word for word, is captured: a reader that took the mark
/// from the line's text would answer alike for both.
#[test]
fn a_name_an_ipv4_rule_selects_by_is_held_whole_and_its_mark_is_a_member() {
    let alone = captured(|_| {});
    assert!(
        alone.iter().all(Result::is_ok),
        "premise: the fixture's ENI is captured on both hosts: {alone:?}"
    );
    let [ens5, ens6] = own_links();
    let beside = |line: &'static str, rule: Rule, links: Vec<Link>| {
        captured(move |kernel| {
            hold(kernel, line);
            set(kernel, READ4[1], Some(listed(rule.clone())));
            link(kernel, &links);
        })
    };
    let spaced = "32765:\tfrom all iif up link lookup 7";
    let own = || vec![ens5.clone(), ens6.clone()];
    assert_eq!(
        [
            beside(spaced, rule().iif("up link"), own()),
            beside(
                spaced,
                rule().iif("up link"),
                vec![ens5.clone().altname("up link"), ens6.clone()],
            ),
            beside(
                spaced,
                rule().iif("up link"),
                vec![ens5.clone(), ens6.clone(), other(8, "up"), other(9, "link")],
            ),
        ],
        [refused("rules"), alone.clone(), refused("rules")],
        "(a rule by the name `up link` that no link holds; where a link holds the name whole; \
         where one link is named `up` and another `link`)"
    );
    let marked = "32765:\tfrom all oif x [detached] lookup 7";
    assert_eq!(
        [
            beside(marked, rule().oif("x [detached]"), own()),
            beside(marked, rule().oif("x").detached(), own()),
        ],
        [refused("rules"), alone],
        "(a rule by the name `x [detached]` with no mark; the rule by the name `x` with the \
         kernel's mark, which prints the same line)"
    );
}

/// An IPv4 rule that selects by a name of the ENI's link in the rules'
/// own listing refuses the capture with `rules`, also where the ENI's
/// address listing lacks the name. The two listings are two processes: a
/// name the ENI gains between them stands in the later one alone. Here
/// the link listing of the rules' own process shows `uplink0` among the
/// ENI's alternative names and the address listing shows none. A capture
/// that held a JSON rule against the address listing's names alone finds
/// the name on a link, so the rule is attached to a name that is held,
/// finds no name of the ENI in the rule, and returns the record of a
/// device the rule selects. The control: the same listings with the name
/// on the fixture's other device.
#[test]
fn an_ipv4_rule_by_a_name_of_the_eni_s_link_in_the_rules_own_listing_refuses_the_capture() {
    let alone = captured(|_| {});
    assert!(
        alone.iter().all(Result::is_ok),
        "premise: the fixture's ENI is captured on both hosts: {alone:?}"
    );
    let [ens5, ens6] = own_links();
    let gained = [ens5.clone(), ens6.clone().altname("uplink0")];
    let elsewhere = [ens5.altname("uplink0"), ens6];
    for selector in ["iif", "oif"] {
        let line = format!("32765:\tfrom all {selector} uplink0 lookup 7");
        let beside = |links: &[Link]| {
            captured(|kernel| {
                hold(kernel, &line);
                link(kernel, links);
            })
        };
        assert_eq!(beside(&gained), refused("rules"), "{selector}");
        assert_eq!(beside(&elsewhere), alone, "{selector}: the control");
    }
    let listed = classed(|kernel| {
        hold(kernel, "32765:\tfrom all iif uplink0 lookup 7");
        link(kernel, &gained);
    });
    let expected = EniClass {
        listed: vec!["priority 32765 src all iif uplink0 table 7 protocol 0".to_owned()],
        whole: true,
    };
    assert_eq!(listed, [expected.clone(), expected]);
}

/// An IPv4 rule is held to the link array of its own process, so a link
/// that holds the rule's name in the IPv6 program's listing alone is no
/// holder of it. The two programs are two processes: here the IPv6
/// program's link array shows `uplink0` among the alternative names of
/// the fixture's other device, and the link array beside the IPv4 rules
/// shows the name on no link. The capture refuses with `rules`, and the
/// class lists the rule by its members. A capture that held an IPv4 rule
/// against the links of either program finds a holder there and returns
/// the record of a device the rule still selects. The host without IPv6
/// feeds its IPv6 program no command, so the rule refuses there as a rule
/// by a name that no listing holds.
#[test]
fn an_ipv4_rule_whose_name_a_link_of_the_ipv6_listing_alone_holds_refuses_the_capture() {
    let [ens5, ens6] = own_links();
    // The IPv6 program's links: the fixture's two devices and the loopback device, which the
    // host's IPv6 routes name.
    let elsewhere = fake_links::json_numeric(&[ens5.altname("uplink0"), ens6, other(1003, "lo")]);
    let beside = captured(|kernel| set(kernel, READ6[0], Some(elsewhere.clone())));
    assert!(
        beside.iter().all(Result::is_ok),
        "premise: the fixture's ENI is captured on both hosts beside that link array: {beside:?}"
    );
    for selector in ["iif", "oif"] {
        let line = format!("32765:\tfrom all {selector} uplink0 lookup 7");
        let script = |kernel: &FakeKernel| {
            hold(kernel, &line);
            set(kernel, READ6[0], Some(elsewhere.clone()));
        };
        let [_, (_fixture, with_ipv6)] = hosts();
        script(&with_ipv6);
        let shown = with_ipv6.run(
            "ip",
            &["-6", "-json", "-details", "-N", "-batch", "-"],
            "link show\n",
        );
        assert!(
            shown.is_ok_and(|links| links.contains("uplink0")),
            "premise: the IPv6 program's link array holds the name"
        );
        assert_eq!(captured(script), refused("rules"), "{selector}");
        let entry = format!("priority 32765 src all {selector} uplink0 table 7 protocol 0");
        assert_eq!(classed(script), whole(&[&entry]), "{selector}");
    }
}

/// The class of rules on each of the two hosts where it reads whole and
/// lists `listed`.
fn whole(listed: &[&str]) -> [EniClass; 2] {
    let class = EniClass {
        listed: listed.iter().map(|&rule| rule.to_owned()).collect(),
        whole: true,
    };
    [class.clone(), class]
}

/// A rule by the ENI's name that the JSON listing alone shows stands in
/// the class of rules. The capture's two listings of the IPv4 rules are
/// two processes, and a rule that arrives between them stands in the
/// later one alone: here the printed listing holds the kernel's three
/// rules and the JSON listing a rule by `ens6` as well. The capture
/// refuses with `rules`, and the class lists the rule by its members. A
/// class that passed a rule of the JSON listing over for its name, on
/// the forecast that a printed line lists it, reads whole with no entry,
/// which the binder's program prints as `none` beside the refusal. The
/// control: the same rule in both listings stands in the class once, as
/// its printed line.
#[test]
fn a_rule_by_the_eni_s_name_that_the_json_listing_alone_shows_stands_in_the_class_of_rules() {
    let later = |kernel: &FakeKernel| set(kernel, READ4[1], Some(listed(rule().iif("ens6"))));
    assert_eq!(captured(later), refused("rules"));
    assert_eq!(
        classed(later),
        whole(&["priority 32765 src all iif ens6 table 7 protocol 0"])
    );
    assert_eq!(
        classed(|kernel| hold(kernel, "32765:\tfrom all iif ens6 lookup 7")),
        whole(&["32765: from all iif ens6 lookup 7"]),
        "the control: both listings show the rule"
    );
}

/// The capture's two listings of the IPv4 rules are two processes, and
/// what a bind admits rests on neither's agreement with the other. A rule
/// that one listing alone shows, that selects by a name the fixture's
/// other device holds and that names nothing of the ENI leaves the
/// capture as it is: the rule stands in the JSON listing alone in one
/// row, and in the printed listing alone in the other. A capture that
/// refused wherever the two listings hold different rules refuses both.
#[test]
fn a_rule_of_another_device_that_one_listing_alone_shows_leaves_the_capture_as_it_is() {
    let alone = captured(|_| {});
    assert!(
        alone.iter().all(Result::is_ok),
        "premise: the fixture's ENI is captured on both hosts: {alone:?}"
    );
    let json_alone = captured(|kernel| {
        set(kernel, READ4[1], Some(listed(rule().iif("ens5"))));
    });
    let printed_alone = captured(|kernel| {
        hold(kernel, "32765:\tfrom all iif ens5 lookup 7");
        let kernel_s_own = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n\
                            32767:\tfrom all lookup default\n";
        set(kernel, READ4[1], Some(rules4_json(kernel_s_own)));
    });
    assert_eq!(
        [json_alone, printed_alone],
        [alone.clone(), alone],
        "(the rule in the JSON listing alone; the rule in the printed listing alone)"
    );
}

/// A rule that a listed printed line shows stands in the class of rules
/// once. A rule from the ENI's own address by a name that no link holds
/// is listed as its printed line, for the address, and refuses by its
/// JSON object as well, for the name. The class lists it once, as the
/// line. A class that passed a rule of the JSON listing over only where
/// its `iif` or `oif` holds a word of the ENI's names lists this rule a
/// second time, member by member.
#[test]
fn a_rule_from_the_eni_s_address_by_a_name_no_link_holds_stands_in_the_class_of_rules_once() {
    let lost = "32765:\tfrom 10.0.1.5 iif uplink0 lookup 7";
    assert_eq!(captured(|kernel| hold(kernel, lost)), refused("rules"));
    assert_eq!(
        classed(|kernel| hold(kernel, lost)),
        whole(&["32765: from 10.0.1.5 iif uplink0 lookup 7"])
    );
}

/// Two rules of one priority stand in the class of rules each, where the
/// printed line of one is listed and both forms print what tells the two
/// apart. Each row holds a first rule whose line the class lists, for
/// the ENI's address or its name, and a second by the same lost name
/// that the JSON listing alone refuses: the class lists the first as its
/// line and the second by its members. The two differ in their source;
/// in a destination that the second lacks; and in an `oif` that the
/// second lacks. A class that matched a rule of the JSON listing to a
/// listed line by its priority and the words of its `iif` and `oif`
/// alone lists the first rule alone in each row, and reads whole: an
/// operator who removes that rule meets the same refusal again.
#[test]
fn two_rules_of_one_priority_stand_in_the_class_of_rules_each() {
    let second = "priority 32765 src all iif uplink0 table 8 protocol 0";
    for first in [
        "from 10.0.1.5 iif uplink0 lookup 7",
        "from all to 10.0.1.5 iif uplink0 lookup 7",
        "from all iif uplink0 oif ens6 lookup 7",
    ] {
        let rules = format!("32765:\t{first}\n32765:\tfrom all iif uplink0 lookup 8");
        assert_eq!(
            captured(|kernel| hold(kernel, &rules)),
            refused("rules"),
            "{first}"
        );
        assert_eq!(
            classed(|kernel| hold(kernel, &rules)),
            whole(&[&format!("32765: {first}"), second]),
            "{first}"
        );
    }
}

/// The listing of the links and the IPv4 rules is held to the closed
/// form ahead of any judgment, and each link and rule to its row. A run
/// of the program that fails, an output that is no JSON, one array where
/// two are asked, a link whose `ifindex` is a string beside the ENI's
/// own well-formed link, and a link listing
/// with no link at the ENI's index each refuse the capture with `ip`; a
/// rule whose `iif` is a number, beside a link that is not the ENI and is
/// named by that number's digits, and one whose mark of a detached name
/// holds `false`, refuse with `rules`, the second also where a link
/// holds its name. A capture that passed over what it could not read
/// returns the record in each row: one that passed the malformed link
/// over finds the ENI's link beside it, and one that read the number as
/// the name of its digits finds that name on a link. Where the link
/// array or the rule array is outside its form, the class of rules does
/// not read whole. The control: the host's own listings.
#[test]
fn a_listing_of_the_links_and_the_ipv4_rules_outside_its_form_refuses_the_capture() {
    let alone = captured(|_| {});
    assert!(alone.iter().all(Result::is_ok), "{alone:?}");
    let [ens5, ens6] = own_links();
    let scripted = |at: usize, output: Option<&str>| {
        let output = output.map(str::to_owned);
        captured(move |kernel| set(kernel, READ4[at], output.clone()))
    };
    // The ENI's link as the listing prints it, behind a link whose index is a string.
    let eni = fake_links::json_numeric(std::slice::from_ref(&ens6));
    let unindexed = format!(
        "[{{\"ifindex\":\"5\",\"ifname\":\"ens5\"}},{}",
        eni.strip_prefix('[')
            .expect("premise: the fixture prints a link array")
    );
    let without_the_eni = fake_links::json_numeric(std::slice::from_ref(&ens5));
    let twice = format!("{}{}", listed(rule()), listed(rule()));
    assert_eq!(
        [
            scripted(0, None),
            scripted(1, None),
            scripted(1, Some("0:\tfrom all lookup local\n")),
            scripted(1, Some("")),
            scripted(1, Some(&twice)),
            scripted(0, Some(&unindexed)),
            scripted(0, Some(&without_the_eni)),
        ],
        [(); 7].map(|()| refused("ip")),
        "(a failed link listing; a failed rule listing; a rule listing of printed lines; no \
         rule array; two rule arrays; a link whose `ifindex` is a string beside the ENI's \
         link; a link listing with no link at the ENI's index)"
    );
    let numbered = "[{\"priority\":32765,\"src\":\"all\",\"iif\":7,\"table\":\"7\"}]\n";
    let unmarked = listed(rule().iif("ens5").marked("false"));
    // A link that is not the ENI holds the name `7`, the digits of the numeric `iif`.
    let named_seven = [ens5, ens6, other(7, "7")];
    let numeric = |kernel: &FakeKernel| {
        set(kernel, READ4[1], Some(numbered.to_owned()));
        link(kernel, &named_seven);
    };
    assert_eq!(
        [captured(numeric), scripted(1, Some(&unmarked)),],
        [refused("rules"), refused("rules")],
        "(a rule whose `iif` is a number, beside a link named by its digits; a rule whose mark \
         holds `false` on a name a link holds)"
    );
    let unread = |kernel: &FakeKernel| set(kernel, READ4[0], Some(unindexed.clone()));
    assert_eq!(
        [classed(unread), classed(numeric)].map(|hosts| hosts.map(|class| class.whole)),
        [[false; 2]; 2],
        "(the class of rules reads whole beside a link outside its row; beside a rule outside \
         its row)"
    );
}

/// On a host with IPv6 and on one without, a capture reads the host's
/// links and its IPv4 rules as two JSON arrays of one `ip -4` process
/// that takes its commands as a batch, the links ahead of the rules, and
/// reads the printed rule listing of its IPv4 program beside them. A
/// capture that listed the links in another process than the rules would
/// start a second batch for them, and one that took its link listing
/// from the IPv6 program would start none on the host without IPv6. The
/// program of the IPv4 routes opens with the same arguments and holds no
/// batch.
#[test]
fn a_capture_reads_the_links_and_the_ipv4_rules_as_two_json_arrays_of_one_process() {
    for (fixture, kernel) in hosts() {
        let state = fake_routes4::net_state(&fixture.host, &kernel, "ens6");
        assert!(state.is_ok(), "{state:?}");
        let starts = kernel.starts.borrow();
        let started: Vec<&String> = (starts.iter())
            .filter(|start| start.starts_with("ip -4 -json") && start.ends_with("-batch -"))
            .collect();
        assert_eq!(started, ["ip -4 -json -details -N -batch -"]);
        let runs = kernel.runs.borrow();
        let listed: Vec<usize> = (runs.iter().enumerate())
            .filter(|(_, run)| READ4.contains(&run.as_str()))
            .map(|(at, _)| at)
            .collect();
        let first = *listed
            .first()
            .expect("the capture's listing of links and rules");
        assert_eq!(listed, [first, first + 1], "{runs:?}");
        assert_eq!(runs[first..first + 2], READ4);
        // A process is noted by the count of commands run ahead of it: one began at the link
        // listing and none at the rule listing.
        let processes = kernel.processes.borrow();
        assert!(
            processes.contains(&first) && !processes.contains(&(first + 1)),
            "one process read the two listings: {processes:?}"
        );
        let printed = runs.iter().filter(|run| *run == RULES4_PRINTED).count();
        assert_eq!(printed, 1, "the printed rule listing is read as before");
    }
}

/// The arguments of the capture's program of the links and the IPv4
/// rules.
const PROGRAM: [&str; 6] = ["-4", "-json", "-details", "-N", "-batch", "-"];

/// One state of the case of the fixture's own form: its name, its links
/// where the case scripts them, the interface index of the link that holds
/// `uplink0` there, its printed rules and their objects.
type State<'s> = (
    &'s str,
    Option<&'s [Link]>,
    Option<u32>,
    &'s [&'s str],
    &'s [&'s str],
);

/// The fixture's kernel prints the IPv4 rules of a case's printed listing
/// as JSON as a real kernel printed them. Each row is one state of a
/// network namespace on Linux 6.1.193 with iproute2 6.10.0: what
/// `ip -4 -o rule show` printed there, and the array that
/// `ip -4 -json -details -N rule show` printed for the same rules, member
/// for member. The states: two rules made by the alternative name
/// `uplink0` of a device, one by `iif` and one by `oif`, and a third by
/// `iif`, with the name on the device and with the name taken off, which
/// print alike; the first two with the name on another device; and the
/// first two once the device was renamed, which detached them. The
/// kernel's own three rules print their tables as numbers and the
/// protocol 2, a rule added with no protocol prints the protocol 0, and
/// the mark of a detached name stands directly behind the name.
///
/// The fixture's batch prints two arrays, each on a line of its own, the
/// links ahead of the rules. Each state scripts the links it had, but for
/// the state with the name taken off, whose link array is the host's own,
/// the one its IPv6 program prints on the same host. The case reads the
/// printed link array with the capture's reader and holds the link that
/// carries `uplink0` to its interface index: the device's own with the
/// name on it, none with the name taken off, the other device's with the
/// name there, and none once the device was renamed. A fixture that
/// printed another form for a rule than the tool does would hold the
/// capture's cases to that form, and one that printed the host's own
/// links whatever a case scripted would leave the name on no link in
/// every state.
#[test]
fn the_fixture_prints_the_ipv4_rules_as_json_as_a_real_kernel_printed_them() {
    const OWN: [&str; 3] = [
        "{\"priority\":0,\"src\":\"all\",\"table\":\"255\",\"protocol\":\"2\"}",
        "{\"priority\":32766,\"src\":\"all\",\"table\":\"254\",\"protocol\":\"2\"}",
        "{\"priority\":32767,\"src\":\"all\",\"table\":\"253\",\"protocol\":\"2\"}",
    ];
    const HELD: [&str; 3] = [
        "100:\tfrom all iif uplink0 lookup 7",
        "101:\tfrom all oif uplink0 lookup 8",
        "102:\tfrom all iif uplink0 lookup 9",
    ];
    const HELD_JSON: [&str; 3] = [
        "{\"priority\":100,\"src\":\"all\",\"iif\":\"uplink0\",\"table\":\"7\",\"protocol\":\"0\"}",
        "{\"priority\":101,\"src\":\"all\",\"oif\":\"uplink0\",\"table\":\"8\",\"protocol\":\"0\"}",
        "{\"priority\":102,\"src\":\"all\",\"iif\":\"uplink0\",\"table\":\"9\",\"protocol\":\"0\"}",
    ];
    let [ens5, ens6] = own_links();
    let named = [ens5.clone().altname("uplink0"), ens6.clone()];
    let moved = [
        ens5.clone(),
        ens6.clone(),
        other(8, "ens8").altname("uplink0"),
    ];
    let renamed = [Link::ether(5, "eth5", "0a:00:00:00:00:01"), ens6];
    let rows: [State<'_>; 4] = [
        (
            "the name on its device",
            Some(&named),
            Some(5),
            &HELD,
            &HELD_JSON,
        ),
        ("the name taken off", None, None, &HELD, &HELD_JSON),
        (
            "the name on another device",
            Some(&moved),
            Some(8),
            &HELD[..2],
            &HELD_JSON[..2],
        ),
        (
            "the device renamed",
            Some(&renamed),
            None,
            &[
                "100:\tfrom all iif uplink0 [detached] lookup 7",
                "101:\tfrom all oif uplink0 [detached] lookup 8",
            ],
            &[
                "{\"priority\":100,\"src\":\"all\",\"iif\":\"uplink0\",\"iif_detached\":null,\"table\":\"7\",\"protocol\":\"0\"}",
                "{\"priority\":101,\"src\":\"all\",\"oif\":\"uplink0\",\"oif_detached\":null,\"table\":\"8\",\"protocol\":\"0\"}",
            ],
        ),
    ];
    for (state, links, holder, lines, objects) in rows {
        for (_, kernel) in hosts() {
            let printed = format!(
                "0:\tfrom all lookup local\n{}\n32766:\tfrom all lookup main\n\
                 32767:\tfrom all lookup default\n",
                lines.join("\n")
            );
            set(&kernel, RULES4_PRINTED, Some(printed));
            if let Some(links) = links {
                link(&kernel, links);
            }
            let listed = (kernel.run("ip", &PROGRAM, "link show\nrule show\n"))
                .expect("the fixture's kernel runs the program");
            let expected = [&OWN[..1], objects, &OWN[1..]].concat().join(",");
            let array = match links {
                Some(links) => fake_links::json_numeric(links),
                None => (kernel.run(
                    "ip",
                    &["-6", "-json", "-details", "-N", "-batch", "-"],
                    "link show\n",
                ))
                .expect("the fixture's kernel lists its links"),
            };
            assert_eq!(listed, format!("{array}[{expected}]\n"), "{state}");
            let [shown, _] = listing::arrays::<2>(&listed)
                .expect("premise: the capture's reader takes the fixture's two arrays");
            let shown = listing::links(&shown)
                .expect("premise: the capture's reader takes the fixture's link array");
            let holders: Vec<u32> = (shown.iter())
                .filter(|link| link.holds("uplink0"))
                .map(|link| link.index)
                .collect();
            assert_eq!(
                holders,
                Vec::from_iter(holder),
                "{state}: the interface index of each link that holds `uplink0`"
            );
        }
    }
}

/// The two arrays of the program of the links and the IPv4 rules come
/// from one process and share the megabyte a tool's run may print, on the
/// fixture's kernel as on the system's. A host whose rule array ends
/// inside the bound by itself, and passes it together with the link
/// array, refuses the capture with `ip`; the control, the same host with
/// so many rules fewer that both arrays end inside the bound, is
/// captured. A fixture that gave each array a bound of its own, as it
/// gives each listing of the program that takes one command a process,
/// would capture both.
#[test]
fn the_links_and_the_ipv4_rules_share_the_bound_of_one_tool_run() {
    /// What the tool runner captures of a tool's standard output.
    const BOUND: usize = 1 << 20;
    // Rules of one length in both forms: priorities of five digits that look the table 7 up.
    let filler = |count: usize| -> String {
        let rules = (0..count).map(|at| format!("{}:\tfrom all lookup 7\n", 10_000 + at));
        let rules: String = rules.collect();
        format!(
            "0:\tfrom all lookup local\n{rules}32766:\tfrom all lookup main\n\
             32767:\tfrom all lookup default\n"
        )
    };
    let read = |count: usize| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        set(&kernel, RULES4_PRINTED, Some(filler(count)));
        let printed = |command: &str| {
            // Each array is the batch program's, fed the one command, as the capture starts it.
            let listed = kernel.run("ip", &PROGRAM, command);
            listed.expect("the fixture's kernel lists").len()
        };
        let lengths = (printed("link show\n"), printed("rule show\n"));
        (
            lengths,
            fake_routes4::net_state(&fixture.host, &kernel, "ens6").map(drop),
        )
    };
    // One rule's object and its comma.
    let ((links, few), _) = read(2);
    let ((_, one), _) = read(1);
    assert!(
        links > 0 && few > one,
        "premise: the fixture's kernel prints the link array, and one object more for a rule \
         more: {links} bytes of links, {one} and {few} bytes of rules"
    );
    let object = few - one;
    let within = (BOUND - one) / object;
    let ((links_at, rules_at), refused) = read(within);
    assert!(
        rules_at <= BOUND && links_at + rules_at > BOUND && links_at == links,
        "premise: the rule array ends inside the bound by itself and passes it beside the link \
         array: {rules_at} beside {links_at}"
    );
    assert_eq!(refused, Err(EniError::Unverifiable("ip")));
    let fewer = within - links.div_ceil(object) - 1;
    let ((links_at, rules_at), control) = read(fewer);
    assert!(
        links_at + rules_at <= BOUND,
        "premise: the control's two arrays end inside the bound together: {rules_at} beside \
         {links_at}"
    );
    assert_eq!(control, Ok(()));
}
