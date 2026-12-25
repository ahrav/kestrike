//! The capture reads link metadata from the JSON output of `ip -json
//! -details -N addr show dev <name>`.

use super::eni::EniError;
use super::fake_links::{self, Link};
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
