//! The capture reads link metadata from the JSON output of `ip -json
//! -details -N addr show dev <name>`.

use super::eni::EniError;
use super::fake_links::{self, Address, Link};
use super::fixture::{FakeKernel, Fixture};

const RULES: &str = "ip -4 -o rule show";

const RULES_NAMING_ETH9: &str = "0:\tfrom all lookup local\n32765:\tfrom all iif eth9 lookup 100\n\
                                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";

/// The capture must read an alias containing a newline as one string.
#[test]
fn an_alias_with_a_newline_leaves_the_capture_its_state() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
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

#[test]
fn the_words_altname_eth9_in_an_alias_give_the_eni_no_alternative_name() {
    let read = |link: Link| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        fake_links::script_addresses(&kernel, &link, &[fake_links::ens6_address()]);
        let rules = Some(RULES_NAMING_ETH9.to_owned());
        kernel.outputs.borrow_mut().insert(RULES.into(), rules);
        fixture.host.net_state(&kernel, "ens6").map(drop)
    };
    assert_eq!(
        read(fake_links::ens6()),
        Ok(()),
        "premise: the rule names no name of a link without an alias"
    );
    assert_eq!(read(fake_links::ens6().alias("altname eth9")), Ok(()));
    assert_eq!(
        read(fake_links::ens6().altname("eth9")),
        Err(EniError::Unverifiable("rules")),
        "the control: `eth9` among the link's alternative names"
    );
}

const OWN_ROUTES: &str = "ip -4 -o route show table all dev ens6";
const EVERY_ROUTE: &str = "ip -4 -o route show table all";
const OTHER_LOCAL: &str =
    "local 10.2.64.5 dev ens5 table local proto kernel scope host src 10.2.64.5\n";

fn captured_addresses(listing: String) -> Result<Vec<String>, EniError> {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(fake_links::address_listing("ens6"), Some(listing));
    outputs.insert(OWN_ROUTES.into(), Some(String::new()));
    outputs.insert(EVERY_ROUTE.into(), Some(OTHER_LOCAL.into()));
    drop(outputs);
    (fixture.host.net_state(&kernel, "ens6")).map(|state| state.addresses)
}

fn listed(addresses: &[Address]) -> String {
    fake_links::addressed(&fake_links::ens6(), addresses)
}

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

#[test]
fn an_inet6_object_of_addr_info_is_passed_over_and_another_family_refuses() {
    let link_local = Address::inet6("fe80::811:22ff:fe33:4455", 64, "253")
        .protocol("3")
        .flag("deprecated");
    assert_eq!(
        captured_addresses(listed(&[fake_links::ens6_address(), link_local.clone()])),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()])
    );
    assert_eq!(captured_addresses(listed(&[link_local])), Ok(Vec::new()));
    for family in ["link", "mpls", "inet4", ""] {
        let other = fake_links::ens6_address().family(family);
        assert_eq!(
            captured_addresses(listed(&[other])),
            Err(EniError::Unverifiable("addresses")),
            "{family:?}"
        );
    }
}
