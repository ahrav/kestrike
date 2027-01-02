//! What a capture reads of the ENI's address listing, the JSON of
//! `ip -json -details -N addr show dev <name>`: the device's alternative
//! names and its IPv4 addresses, in the binder's closed form.
//!
//! Each case describes the ENI's link and its addresses through
//! `fake_links`, and runs the capture (`Host::net_state`) over the fake
//! kernel.

use super::eni::EniError;
use super::fake_links::{self, Address, Link};
use super::fake_routes::{READ4, Route, Rule, rules_json};
use super::fake_routes4;
use super::fixture::{FakeKernel, Fixture};

/// The command line of the capture's IPv4 rule listing.
const RULES: &str = "ip -4 -o rule show";

/// The kernel's three rules and one that selects by the device `eth9`.
const RULES_NAMING_ETH9: &str = "0:\tfrom all lookup local\n32765:\tfrom all iif eth9 lookup 100\n\
                                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";

/// An alias of the ENI's own link that holds a newline is one string of a
/// member the capture does not read: the capture gives the ENI's state.
#[test]
fn an_alias_with_a_newline_leaves_the_capture_its_state() {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let link = fake_links::ens6().alias("uplink\nof rack 4");
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let state = fixture
        .host
        .net_state(&kernel, "ens6")
        .expect("the capture reads the alias as one string");
    assert_eq!(state.addresses, ["10.0.1.5/24 brd 10.0.1.255 metric 1003"]);
    assert_eq!(
        state.routes,
        ["10.0.1.0/24 proto kernel scope link src 10.0.1.5 metric 1003"]
    );
}

/// Whether a capture of the fixture's ENI, whose link is `link`, gives its
/// state on a host whose IPv4 rule listing prints `rules`.
fn captured_beside(link: &Link, rules: &str) -> Result<(), EniError> {
    captured_on(link, rules, |_, _| {})
}

/// As [`captured_beside`], on a host that `host` scripts further: a
/// device a rule selects by, or the JSON listing of a rule whose printed
/// line the fixture's kernel cannot cut.
fn captured_on(
    link: &Link,
    rules: &str,
    host: impl FnOnce(&Fixture, &FakeKernel),
) -> Result<(), EniError> {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fake_links::script_addresses(&kernel, link, &[fake_links::ens6_address()]);
    let rules = Some(rules.to_owned());
    kernel.outputs.borrow_mut().insert(RULES.into(), rules);
    host(&fixture, &kernel);
    fake_routes4::net_state(&fixture.host, &kernel, "ens6").map(drop)
}

/// Scripts `kernel` to print `rule` among the kernel's three rules in its
/// JSON listing of the IPv4 rules, for a rule whose printed line the
/// fixture's kernel cannot cut into the rule's members.
fn list(kernel: &FakeKernel, rule: Rule) {
    let own = |priority, table| Rule::lookup(priority, table).protocol(2);
    let listed = rules_json(&[own(0, 255), rule, own(32766, 254), own(32767, 253)]);
    (kernel.outputs.borrow_mut()).insert(READ4[1].to_owned(), Some(listed));
}

/// Scripts `kernel` to list the fixture's two devices for the capture's
/// program of the links and the IPv4 rules, its other device `ens5` with
/// the alternative name `name` and the ENI as `eni` shows it: a holder of
/// a name that a rule selects by.
fn hold(kernel: &FakeKernel, name: &str, eni: &Link) {
    let links = [
        Link::ether(5, "ens5", "0a:00:00:00:00:01").altname(name),
        eni.clone(),
    ];
    let listed = Some(fake_links::json_numeric(&links));
    (kernel.outputs.borrow_mut()).insert(READ4[0].to_owned(), listed);
}

/// The capture takes the ENI's alternative names from the member
/// `altnames` alone. An alias that holds the words `altname eth9` names no
/// alternative name: beside a rule that selects by a device `eth9` the
/// capture gives its state, as with no alias. With `eth9` among the link's
/// alternative names the rule names the ENI, and the capture refuses with
/// `rules`. In the first two rows the host holds a device `eth9`, which
/// the rule selects by: a rule by a name that no link holds refuses the
/// capture whatever the alias says.
#[test]
fn the_words_altname_eth9_in_an_alias_give_the_eni_no_alternative_name() {
    let read = |link: Link| {
        captured_on(&link, RULES_NAMING_ETH9, |fixture, _| {
            fixture.netdev("eth9", "0000:00:09.0", "0a:00:00:00:00:09", 0x1003);
        })
    };
    assert_eq!(
        read(fake_links::ens6()),
        Ok(()),
        "premise: the rule names no name of the ENI's link without an alias"
    );
    assert_eq!(read(fake_links::ens6().alias("altname eth9")), Ok(()));
    assert_eq!(
        captured_beside(&fake_links::ens6().altname("eth9"), RULES_NAMING_ETH9),
        Err(EniError::Unverifiable("rules")),
        "the control: `eth9` among the link's alternative names"
    );
}

/// The kernel takes an alternative name that holds a space, and `ip`
/// prints the name a rule selects by as it stands in the rule's line,
/// which the capture reads word by word. A rule that selects by the ENI's
/// alternative name `up link` refuses the capture with `rules`, and so does
/// a rule that holds the name's later word alone, `iif link`: the capture
/// holds a rule's line against each word of each alternative name. In
/// that row the host's other device holds the name `link`, so the rule
/// is attached to a name that a link holds and selects by no name of the
/// ENI held whole: the words of its printed line alone refuse it, and a
/// capture that held a line against an alternative name whole, or against
/// its first word, gives its state. The
/// control: beside a link with no such name the same rules name no name
/// of the ENI, and the capture gives its state, where the host's other
/// device holds the name each rule selects by. The rule's name stands
/// whole in its JSON listing, which each row scripts: the printed line
/// of the name `up link` shows no reader where the name ends.
#[test]
fn a_rule_that_selects_by_an_alternative_name_with_a_space_refuses_the_capture() {
    let rules = "0:\tfrom all lookup local\n32765:\tfrom all iif up link lookup 100\n\
                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let later = rules.replace("iif up link", "iif link");
    assert_ne!(later, rules);
    for (rules, name) in [(rules, "up link"), (later.as_str(), "link")] {
        let beside = |link: &Link, held: bool| {
            captured_on(link, rules, |_, kernel| {
                list(kernel, Rule::lookup(32765, 100).protocol(0).iif(name));
                if held {
                    hold(kernel, name, link);
                }
            })
        };
        assert_eq!(beside(&fake_links::ens6(), true), Ok(()));
        assert_eq!(
            beside(&fake_links::ens6().altname("up link"), name == "link"),
            Err(EniError::Unverifiable("rules")),
            "{rules}"
        );
    }
}

/// An alternative name that holds a line feed lets a rule that selects by
/// it print over two lines, since `ip` prints the name as it stands: for
/// the name of a line feed and `7:` the rule's own line ends behind `iif`,
/// and a second line reads `7: lookup 100`, led by an index as a rule's
/// line is. No word of either line is a word of the name, so the rules
/// would name no name of the ENI. The capture refuses with `text` where
/// an alternative name of the address listing holds a line feed, and its
/// three classes read as not whole. The control: beside a link with no
/// such name the same rule listing names no name of the ENI, and the
/// capture gives its state, where the host's other device holds the
/// name. Each row scripts the rule's JSON listing, in which the name is
/// one string.
#[test]
fn an_alternative_name_with_a_line_feed_refuses_the_capture_with_text() {
    let rules = "0:\tfrom all lookup local\n32765:\tfrom all iif \n7: lookup 100\n\
                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let named = |kernel: &FakeKernel| {
        list(kernel, Rule::lookup(32765, 100).protocol(0).iif("\n7:"));
    };
    let control = captured_on(&fake_links::ens6(), rules, |_, kernel| {
        named(kernel);
        hold(kernel, "\n7:", &fake_links::ens6());
    });
    assert_eq!(control, Ok(()));
    let link = fake_links::ens6().altname("\n7:");
    assert_eq!(
        captured_on(&link, rules, |_, kernel| named(kernel)),
        Err(EniError::Unverifiable("text"))
    );
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let listed = Some(rules.to_owned());
    kernel.outputs.borrow_mut().insert(RULES.into(), listed);
    named(&kernel);
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    assert_eq!(state.map(drop), Err(EniError::Unverifiable("text")));
    let classes = kept.classes();
    for class in [&classes.defaults, &classes.tables, &classes.rules] {
        assert!(
            !class.whole,
            "beside a name with a line feed no class reads whole: {classes:?}"
        );
    }
}

/// A word of an alternative name can be a word of one of the kernel's own
/// rules: `main` of the name `up main` stands in `32766: from all lookup
/// main`, where no word tells a table's name from a device's. Beside the
/// kernel's three rules alone the capture refuses with `rules` while that
/// name stands, and its class of rules lists the kernel's rule. The
/// control: the name `up link`, no word of which those rules hold, leaves
/// the capture its state. A capture that held a name against the word
/// behind `iif` or `oif` alone, or passed over the kernel's own rules,
/// would give its state beside `up main`.
#[test]
fn an_alternative_name_with_a_word_of_a_kernel_s_own_rule_refuses_the_capture_with_rules() {
    let rules = "0:\tfrom all lookup local\n32766:\tfrom all lookup main\n\
                 32767:\tfrom all lookup default\n";
    assert_eq!(
        captured_beside(&fake_links::ens6().altname("up link"), rules),
        Ok(()),
        "the control: a name with no word of a rule"
    );
    let link = fake_links::ens6().altname("up main");
    assert_eq!(
        captured_beside(&link, rules),
        Err(EniError::Unverifiable("rules"))
    );
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let listed = Some(rules.to_owned());
    kernel.outputs.borrow_mut().insert(RULES.into(), listed);
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    assert_eq!(state.map(drop), Err(EniError::Unverifiable("rules")));
    assert_eq!(
        kept.classes().rules.listed,
        ["32766: from all lookup main"],
        "the rules the capture read as naming the ENI"
    );
}

/// An alternative name that holds no word gives the capture no word to
/// hold a rule's line against: `ip` prints the name as it stands, so a
/// rule that selects by a name of two spaces reads `iif    lookup 7`, with
/// no word between `iif` and `lookup`, and would name no name of the ENI.
/// The capture refuses with `text` where an alternative name of the
/// address listing holds no word, a name of two spaces, of one tab and of
/// no byte alike, and its three classes read as not whole. The control:
/// beside a link with no such name the same rule listing names no name of
/// the ENI, the capture gives its state and each class reads whole, where
/// the host's other device holds the name of two spaces. A
/// capture that took such a
/// name would give its state beside the rule that selects by it. Each
/// row scripts the rule's JSON listing, in which the name of two spaces
/// is one string.
#[test]
fn an_alternative_name_with_no_word_refuses_the_capture_with_text() {
    let rules = "0:\tfrom all lookup local\n32765:\tfrom all iif    lookup 7\n\
                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let named = |kernel: &FakeKernel| list(kernel, Rule::lookup(32765, 7).protocol(0).iif("  "));
    let control = captured_on(&fake_links::ens6(), rules, |_, kernel| {
        named(kernel);
        hold(kernel, "  ", &fake_links::ens6());
    });
    assert_eq!(control, Ok(()));
    for name in ["  ", "\t", ""] {
        assert_eq!(
            captured_on(&fake_links::ens6().altname(name), rules, |_, kernel| named(
                kernel
            )),
            Err(EniError::Unverifiable("text")),
            "{name:?}"
        );
    }
    // The capture's answer and the classes its listings give, for the ENI's link `link`, on a
    // host whose other device holds the rule's name where `held` says so.
    let read = |link: &Link, held: bool| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        fake_links::script_addresses(&kernel, link, &[fake_links::ens6_address()]);
        let listed = Some(rules.to_owned());
        kernel.outputs.borrow_mut().insert(RULES.into(), listed);
        named(&kernel);
        if held {
            hold(&kernel, "  ", &fake_links::ens6());
        }
        let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        (state.map(drop), kept.classes())
    };
    let (state, classes) = read(&fake_links::ens6(), true);
    assert_eq!(state, Ok(()));
    for class in [&classes.defaults, &classes.tables, &classes.rules] {
        assert!(
            class.whole,
            "the control: beside a link with no such name each class reads whole: {classes:?}"
        );
    }
    let (state, classes) = read(&fake_links::ens6().altname("  "), false);
    assert_eq!(state, Err(EniError::Unverifiable("text")));
    for class in [&classes.defaults, &classes.tables, &classes.rules] {
        assert!(
            !class.whole,
            "beside a name with no word no class reads whole: {classes:?}"
        );
    }
}

/// An alias whose second line spells a rule that names the ENI is one
/// string of a member the capture does not read: the capture gives its
/// state, and its classes list no rule.
#[test]
fn a_rule_spelled_behind_an_alias_s_newline_is_no_rule_of_the_host() {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let link = fake_links::ens6().alias("x\n7: from all lookup ens6");
    fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    assert_eq!(state.map(drop), Ok(()));
    let rules = kept.classes().rules;
    assert!(rules.whole && rules.listed.is_empty(), "{rules:?}");
}

/// The command lines of the capture's two IPv4 route listings.
const OWN_ROUTES: &str = "ip -4 -o route show table all dev ens6";
const EVERY_ROUTE: &str = "ip -4 -o route show table all";
/// A local-table entry of another device, which shows the route listings
/// to be of every table.
const OTHER_LOCAL: &str =
    "local 10.2.64.5 dev ens5 table local proto kernel scope host src 10.2.64.5\n";

/// The addresses a capture records for `ens6` where its address listing
/// prints `listing`, on a host on which the ENI holds no route.
fn captured_addresses(listing: String) -> Result<Vec<String>, EniError> {
    let fixture = Fixture::new(512);
    let kernel = fake_routes4::kernel(&fixture.host);
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(fake_links::address_listing("ens6"), Some(listing));
    outputs.insert(OWN_ROUTES.into(), Some(String::new()));
    outputs.insert(EVERY_ROUTE.into(), Some(OTHER_LOCAL.into()));
    drop(outputs);
    fake_routes4::list(&kernel);
    (fake_routes4::net_state(&fixture.host, &kernel, "ens6")).map(|state| state.addresses)
}

/// The address listing of the fixture's ENI with `addresses`.
fn listed(addresses: &[Address]) -> String {
    fake_links::addressed(&fake_links::ens6(), addresses)
}

/// The member `addr_info` is required. In one `ip` process an address
/// listing behind a link listing prints the device's link object with no
/// `addr_info`: the capture refuses that text with `ip` and does not read
/// it as a device with no address. A listing whose `addr_info` is empty is
/// a device with no address, and the capture records none.
#[test]
fn a_listing_without_addr_info_refuses_the_capture_and_an_empty_one_gives_no_address() {
    let behind_a_link_listing = fake_links::json(&[fake_links::ens6()]);
    assert!(!behind_a_link_listing.contains("addr_info"));
    assert_eq!(
        captured_addresses(behind_a_link_listing),
        Err(EniError::Unverifiable("ip"))
    );
    assert_eq!(captured_addresses(listed(&[])), Ok(Vec::new()));
    assert_eq!(
        captured_addresses(listed(&[fake_links::ens6_address()])),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()]),
        "the control: the same listings with the fixture's address"
    );
}

/// From 6.4.0 on iproute2 prints the member `protocol` for an address that
/// holds one. The address row has no word for it: the capture refuses with
/// `addresses`. The
/// releases from the floor to 6.3.0 print the same address with no such
/// member, as 6.1.0 does, and the capture
/// records it.
#[test]
fn the_protocol_member_of_iproute2_6_4_0_refuses_and_the_address_of_6_1_0_is_recorded() {
    let from_6_4_0 = fake_links::ens6_address().protocol("5");
    assert!(listed(std::slice::from_ref(&from_6_4_0)).contains("\"protocol\":\"5\""));
    assert_eq!(
        captured_addresses(listed(&[from_6_4_0])),
        Err(EniError::Unverifiable("addresses"))
    );
    let at_6_1_0 = listed(&[fake_links::ens6_address()]);
    assert!(!at_6_1_0.contains("protocol"));
    assert_eq!(
        captured_addresses(at_6_1_0),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()])
    );
}

/// The address listing runs with no family word, so `addr_info` holds the
/// device's IPv6 addresses beside the IPv4 ones. The capture takes the
/// device's IPv6 addresses from the kernel's own table, and the listing is
/// its second view of them: an `inet6` address of the listing that is not
/// the one link-local address the table gave refuses with `ipv6`. The
/// table here gives the ENI one link-local address, and the IPv6 listing
/// holds the kernel's entries of it.
///
/// The listing's object of that address records nothing: beside it the
/// IPv4 address is recorded, and alone it leaves the device no address. A
/// state of the address changes no judgment, so the object passes as
/// tentative, deprecated, optimistic and with a failed duplicate
/// detection. A global address that the table lacks refuses, a second
/// link-local address does, and so does the first one beside a table that
/// gives the device no address. A capture that passes an `inet6` object
/// over returns the record in each of the three.
///
/// An `inet6` object outside its row of the form refuses with
/// `addresses`: a peer's address, a label, an anycast address, a local
/// address that is no IPv6 address, a prefix length past 128, and a metric
/// that holds `true`, which a reader that took every member that is `true`
/// for a state would pass. An object
/// of any other family, or of none, refuses with `addresses`.
#[test]
fn an_inet6_object_of_addr_info_is_held_to_the_address_table_and_another_family_refuses() {
    const OWN: &str = "fe80::811:22ff:fe33:4455";
    const TABLE: &str = "fe80000000000000081122fffe334455 03 40 20 80     ens6\n";
    let inet6 = |local: &str| {
        Address::inet(local, 64, "")
            .family("inet6")
            .scope("253")
            .unlabeled()
            .protocol("0x3")
    };
    // The addresses a capture records where the address table is `table` and the device's
    // listing holds `addresses`.
    let captured = |table: &str, addresses: &[Address]| {
        let fixture = Fixture::new(512);
        let kernel = fake_routes4::kernel(&fixture.host);
        fixture.file("proc/thread-self/net/if_inet6", table);
        kernel.routes6.replace(match table {
            "" => vec![],
            _ => vec![
                Route::link_local("ens6"),
                Route::local("::1", "lo"),
                Route::local(OWN, "ens6"),
                Route::multicast("ens6"),
            ],
        });
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(fake_links::address_listing("ens6"), Some(listed(addresses)));
        outputs.insert(OWN_ROUTES.into(), Some(String::new()));
        outputs.insert(EVERY_ROUTE.into(), Some(OTHER_LOCAL.into()));
        drop(outputs);
        fake_routes4::list(&kernel);
        (fake_routes4::net_state(&fixture.host, &kernel, "ens6")).map(|state| state.addresses)
    };
    let own = inet6(OWN);
    assert_eq!(
        captured(TABLE, &[fake_links::ens6_address(), own.clone()]),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()])
    );
    assert_eq!(captured(TABLE, std::slice::from_ref(&own)), Ok(Vec::new()));
    for state in ["tentative", "deprecated", "optimistic", "dadfailed"] {
        assert_eq!(
            captured(TABLE, &[own.clone().flag(state)]),
            Ok(Vec::new()),
            "{state}"
        );
    }
    let refused = || Err(EniError::Unverifiable("ipv6"));
    assert_eq!(
        [
            captured(TABLE, &[own.clone(), inet6("2001:db8::5").scope("0")]),
            captured(TABLE, &[own.clone(), inet6("fe80::811:22ff:fe33:4466")]),
            captured("", std::slice::from_ref(&own)),
        ],
        [refused(), refused(), refused()],
        "(a global address the table lacks, a second link-local address, the first one beside a \
         table that gives the device no address)"
    );
    let outside = [
        own.clone().peer("fe80::1"),
        own.clone().label("ens6"),
        own.clone().with(",\"anycast\":\"fe80::\""),
        inet6("10.0.1.5"),
        own.clone().with(",\"metric\":true"),
        Address::inet(OWN, 129, "")
            .family("inet6")
            .scope("253")
            .unlabeled(),
    ];
    for object in outside {
        assert_eq!(
            captured(TABLE, std::slice::from_ref(&object)),
            Err(EniError::Unverifiable("addresses")),
            "{object:?}"
        );
    }
    for family in ["link", "mpls", "inet4", ""] {
        let other = fake_links::ens6_address().family(family);
        assert_eq!(
            captured_addresses(listed(&[other])),
            Err(EniError::Unverifiable("addresses")),
            "{family:?}"
        );
    }
}
