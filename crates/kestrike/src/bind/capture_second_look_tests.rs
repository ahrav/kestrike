//! The second look of a last capture at the ENI's address listing. A
//! capture that is the last ahead of a move, the one of a bind's second
//! check or one with none behind it (`Host::net_state`), runs the address
//! listing once more where its other steps would return a state, as a
//! plain listing run of the same command, and holds what the reader gives
//! of it against the first look: an address the reader turns away refuses
//! in the reader's word, and a listing that differs in the device's index,
//! its alternative names, its IPv4 addresses in listed order or its IPv6
//! addresses refuses with `ip`. A lifetime that counted down is no
//! difference. A capture that one of the other steps refuses answers that
//! refusal and looks once, and so does the capture of a bind's first
//! check, whatever it reads.
//!
//! The fake kernel answers a command line from its queue first and from
//! its scripted outputs then, so a case gives the first look one listing,
//! through the queue, and the second look another. Each case runs a last
//! capture (`Host::net_state`, `Host::net_state_listed`) or a bind over
//! the fake kernel.

use std::time::Duration;

use super::binder::BindError;
use super::binder_tests::{bind_eni, new_binder, untouched};
use super::eni::{EniClass, EniError, Listings, NetState};
use super::eni_classes_tests::ROUTES;
use super::fake_links::{self, Address, Link};
use super::fake_neighbors::READ;
use super::fake_routes::READ4;
use super::fixture::{FakeKernel, FakeMetadata, Fixture};
use super::network_tests::{ATTRIBUTES, LINK_LOCAL};
use super::tool::LIMITS;

/// The command line of a capture's printed listing of the IPv4 rules.
const RULES: &str = "ip -4 -o rule show";

/// The fixture's ENI address one second ahead of the end of its preferred
/// lifetime: the kernel lists it with no mark.
fn ending() -> Address {
    fake_links::ens6_address().lifetimes(2401, 1)
}

/// That address one second later, as the kernel lists it once its
/// preferred lifetime has ended: deprecated, with a valid lifetime left.
fn deprecated() -> Address {
    fake_links::ens6_address()
        .flag("deprecated")
        .lifetimes(2400, 0)
}

/// A second address of the ENI, in another prefix, that asks no route.
fn other() -> Address {
    Address::inet("10.0.2.5", 24, "ens6").flag("noprefixroute")
}

/// Scripts `kernel` to show the ENI as `first` in the next run of its
/// address listing and as `second` in each run behind it. The address
/// listing alone changes: the link listings of the other programs show the
/// fixture's own link throughout.
fn script(kernel: &FakeKernel, first: (&Link, &[Address]), second: (&Link, &[Address])) {
    let listing = fake_links::address_listing("ens6");
    let [first, second] =
        [first, second].map(|(link, addresses)| Some(fake_links::addressed(link, addresses)));
    (kernel.queued.borrow_mut()).insert(listing.clone(), [first].into());
    kernel.outputs.borrow_mut().insert(listing, second);
}

/// The runs of the ENI's address listing that `kernel` made.
fn looks(kernel: &FakeKernel) -> usize {
    let listing = fake_links::address_listing("ens6");
    (kernel.runs.borrow().iter())
        .filter(|run| **run == listing)
        .count()
}

/// What a last capture of the fixture's ENI returns and keeps where its
/// first look at the address listing reads `first` and its second
/// `second`, over `rules` as the printed listing of the IPv4 rules where
/// a case gives one, with the number of runs of the address listing it
/// made.
fn looked_over(
    rules: Option<&str>,
    first: (&Link, &[Address]),
    second: (&Link, &[Address]),
) -> (Result<NetState, EniError>, Listings, usize) {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    script(&kernel, first, second);
    if let Some(rules) = rules {
        (kernel.outputs.borrow_mut()).insert(RULES.to_owned(), Some(rules.to_owned()));
    }
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    (state, kept, looks(&kernel))
}

/// [`looked_over`] the fixture's own rules.
fn looked(
    first: (&Link, &[Address]),
    second: (&Link, &[Address]),
) -> (Result<NetState, EniError>, Listings, usize) {
    looked_over(None, first, second)
}

/// The answer of a last capture whose two looks read `first` and `second`
/// of the fixture's own link.
fn captured(first: &[Address], second: &[Address]) -> Result<Vec<String>, EniError> {
    let link = fake_links::ens6();
    let (state, _, _) = looked((&link, first), (&link, second));
    state.map(|state| state.addresses)
}

/// An address whose preferred lifetime ends between the two looks is
/// deprecated in the second, and the capture refuses with the reader's
/// word for it. The first look read the address one second ahead of that
/// end, with no mark; the second reads the same address one second later,
/// with a preferred lifetime of 0 and the kernel's mark. A capture that
/// read the listing once would record the address as preferred, and a
/// release would write it back as preferred with no end. The other way
/// round refuses as well: an address that the first look reads as
/// deprecated refuses there, whatever the second look would read, so a
/// capture that turned to its second look where the reader refused the
/// first would take an address renewed between the two.
#[test]
fn an_address_that_turns_deprecated_between_the_two_looks_refuses_the_capture() {
    assert_eq!(
        captured(&[ending()], &[ending()]),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()]),
        "premise: the capture takes the address where both looks read it with no mark"
    );
    let refused = || Err(EniError::Unverifiable("deprecated"));
    assert_eq!(
        [
            captured(&[ending()], &[deprecated()]),
            captured(&[deprecated()], &[ending()])
        ],
        [refused(), refused()],
        "(the lifetime ends between the looks, a deprecated address is renewed between them)"
    );
}

/// The second look is read by the reader of the first, so each address it
/// turns away refuses in its own word: a peer, another label, another
/// scope, and a member outside the row. The reader also judges the
/// device's alternative names: one that holds a line feed at the second
/// look refuses with `text`, where a second look read without that
/// judgment would refuse as a list of names that differs does, with `ip`.
#[test]
fn an_address_the_reader_turns_away_at_the_second_look_refuses_in_the_reader_s_word() {
    let leased = fake_links::ens6_address;
    let turned = [
        leased().peer("10.0.1.9"),
        leased().label("ens6:1"),
        leased().scope("253"),
        leased().flag("tentative"),
    ];
    let refused = |word| Err(EniError::Unverifiable(word));
    assert_eq!(
        turned.map(|address| captured(&[leased()], &[address])),
        ["peer", "label", "scope", "addresses"].map(refused),
        "(a peer, another label, another scope, a member outside the row)"
    );
    let (own, named) = (fake_links::ens6(), fake_links::ens6().altname("up\nlink"));
    let state = looked((&own, &[leased()]), (&named, &[leased()])).0;
    assert_eq!(state.map(drop), Err(EniError::Unverifiable("text")));
}

/// An address that joins the device between the two looks, one that
/// leaves it and one that changes a member the capture records, the
/// metric of the second address here, each refuse the capture with `ip`,
/// as a listing that does not settle does: the capture would record a
/// list the device no longer holds. Each of the lists is one the capture
/// takes where both looks read it.
#[test]
fn an_address_that_joins_leaves_or_changes_between_the_two_looks_refuses_the_capture() {
    let one = [fake_links::ens6_address()];
    let two = [fake_links::ens6_address(), other()];
    let changed = [fake_links::ens6_address(), other().metric(7)];
    for list in [&one[..], &two[..], &changed[..]] {
        assert!(
            captured(list, list).is_ok(),
            "premise: the capture takes {list:?} where both looks read it"
        );
    }
    let refused = || Err(EniError::Unverifiable("ip"));
    assert_eq!(
        [
            captured(&one, &two),
            captured(&two, &one),
            captured(&two, &changed)
        ],
        [refused(), refused(), refused()],
        "(an address that joins, an address that leaves, a metric that changes)"
    );
}

/// A release assigns the addresses in recorded order, so the order is part
/// of what a capture records: two addresses that change places between the
/// two looks refuse the capture with `ip`, though each look alone holds
/// the same two addresses.
#[test]
fn an_order_of_addresses_that_changes_between_the_two_looks_refuses_the_capture() {
    let listed = [fake_links::ens6_address(), other()];
    let swapped = [other(), fake_links::ens6_address()];
    for list in [&listed, &swapped] {
        assert!(
            captured(list, list).is_ok(),
            "premise: the capture takes {list:?} where both looks read it"
        );
    }
    assert_eq!(
        captured(&listed, &swapped),
        Err(EniError::Unverifiable("ip"))
    );
}

/// The kernel counts an address's lifetimes down between two listings
/// with no change of the address. The capture records no lifetime, so a
/// count that fell between the two looks is no difference: the capture
/// gives the state it gives where both looks read one text, and it made
/// both looks. A compare of the two texts byte for byte would refuse
/// every address with a lease.
#[test]
fn a_lifetime_that_counts_down_between_the_two_looks_leaves_the_capture_its_state() {
    let link = fake_links::ens6();
    let (first, second) = (
        [fake_links::ens6_address().lifetimes(3000, 3000)],
        [fake_links::ens6_address().lifetimes(2990, 2990)],
    );
    assert_ne!(
        fake_links::addressed(&link, &first),
        fake_links::addressed(&link, &second),
        "premise: the two looks read two texts"
    );
    let (state, _, looks) = looked((&link, &first), (&link, &second));
    let still = looked((&link, &first), (&link, &first)).0;
    assert!(state.is_ok(), "{state:?}");
    assert_eq!((state, looks), (still, 2));
}

/// An IPv6 address of the device that stands in the first look and
/// leaves ahead of the second.
fn arrived() -> Address {
    Address::inet("fe80::811:22ff:fe33:4455", 64, "")
        .family("inet6")
        .scope("253")
        .unlabeled()
}

/// The reader gives the device's interface index, its alternative names
/// and its IPv6 addresses from the same listing, and the capture judges
/// rules and routes by them. Each that differs at the second look refuses
/// the capture with `ip`: another index under the name, an alternative
/// name that joined, and an IPv6 address that arrived. So does a second
/// look that lists a device of another name, which the reader refuses.
#[test]
fn an_index_a_name_or_an_ipv6_address_that_differs_at_the_second_look_refuses_the_capture() {
    let own = fake_links::ens6();
    let leased = [fake_links::ens6_address()];
    let joined = [fake_links::ens6_address(), arrived()];
    let (mut renumbered, mut renamed) = (fake_links::ens6(), fake_links::ens6());
    renumbered.index += 1;
    renamed.name = "ens7".to_owned();
    let named = own.clone().altname("uplink");
    let rows = [
        (&renumbered, &leased[..]),
        (&named, &leased[..]),
        (&own, &joined[..]),
        (&renamed, &leased[..]),
    ];
    let refused = || Err(EniError::Unverifiable("ip"));
    assert_eq!(
        rows.map(|second| looked((&own, &leased), second).0.map(drop)),
        [refused(), refused(), refused(), refused()],
        "(another index, a joined name, an IPv6 address, another device)"
    );
}

/// The second look speaks where every other step of the capture would
/// give a state, and displaces no refusal of theirs. The first look lists
/// an IPv6 address that the kernel's address table did not give, which
/// refuses with `ipv6`; the address leaves ahead of the second look, so
/// the two looks differ as well. The capture answers `ipv6`, as a capture
/// of one look does, and makes no second look. A second look judged ahead
/// of the table's check would answer `ip`.
#[test]
fn a_refusal_of_the_first_look_stands_ahead_of_what_the_second_look_reads() {
    let own = fake_links::ens6();
    let leased = [fake_links::ens6_address()];
    let joined = [fake_links::ens6_address(), arrived()];
    let (state, _, looks) = looked((&own, &joined), (&own, &leased));
    assert_eq!(
        (state.map(drop), looks),
        (Err(EniError::Unverifiable("ipv6")), 1)
    );
}

/// A second look whose run fails shows nothing of the addresses behind
/// the first look, so the capture refuses with `ip`, as it does where the
/// first look's run fails.
#[test]
fn a_second_look_whose_run_fails_refuses_the_capture() {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let link = fake_links::ens6();
    let listing = fake_links::address_listing("ens6");
    let first = Some(fake_links::addressed(&link, &[fake_links::ens6_address()]));
    (kernel.queued.borrow_mut()).insert(listing.clone(), [first].into());
    kernel.outputs.borrow_mut().insert(listing, None);
    assert_eq!(
        fixture.host.net_state(&kernel, "ens6"),
        Err(EniError::Unverifiable("ip"))
    );
}

/// The second look starts only inside the capture's deadline, the
/// runner's deadline for a run counted from ahead of the capture's first
/// start: where that has passed, the capture refuses with `ip` and starts
/// no run, so a last capture whose programs took their whole deadline
/// holds the route-step lock for no further run. The fake kernel's clock
/// moves by that whole deadline with each command line it runs, so the
/// capture's deadline has passed when its other steps have given their
/// state, and the address listing ran once. With a clock that stands
/// still the same capture gives its state over two looks.
#[test]
fn a_second_look_that_the_capture_s_deadline_leaves_no_time_refuses_and_starts_no_run() {
    let captured = |cost: Duration| {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        kernel.run_cost.set(cost);
        let state = fixture.host.net_state(&kernel, "ens6");
        (state.map(drop), looks(&kernel))
    };
    assert_eq!(
        [captured(Duration::ZERO), captured(LIMITS.total)],
        [(Ok(()), 2), (Err(EniError::Unverifiable("ip")), 1)],
        "(a clock that stands still, a clock past the capture's deadline): (the answer, the runs of \
         the address listing)"
    );
}

/// A class of no entries that reads whole says that the device has none.
/// Where the second look did not bear the first out, the capture read two
/// address listings of which neither stands, so its classes hold what the
/// addresses of either look select and none reads whole. A rule selects
/// by 10.0.2.5, which the second look alone lists: the capture refuses
/// with `ip`, and the rules class lists that rule and does not read
/// whole. Classes built from the first look alone would read "none",
/// whole, though the capture read both the rule and its address. Where
/// the second look's run fails, or the reader turns an address of it
/// away, no class reads whole either. Where both looks read the first
/// listing, the capture gives a state and the rules class is empty and
/// whole: the rule names no address of the device.
#[test]
fn the_classes_of_a_second_look_that_differs_list_by_both_looks_and_none_reads_whole() {
    let link = fake_links::ens6();
    let rules = "0:\tfrom all lookup local\n32765:\tfrom 10.0.2.5 lookup 10001\n\
                 32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let leased = [fake_links::ens6_address()];
    let two = [fake_links::ens6_address(), other()];
    let over = |second: &[Address]| {
        let (state, kept, _) = looked_over(Some(rules), (&link, &leased), (&link, second));
        let classes = kept.classes();
        let whole = [&classes.defaults, &classes.tables, &classes.rules].map(|class| class.whole);
        (state.map(drop), classes.rules, whole)
    };
    let none = EniClass {
        listed: Vec::new(),
        whole: true,
    };
    assert_eq!(
        over(&leased),
        (Ok(()), none, [true, true, true]),
        "premise: both looks read the one address"
    );
    let selected = EniClass {
        listed: vec!["32765: from 10.0.2.5 lookup 10001".to_owned()],
        whole: false,
    };
    assert_eq!(
        over(&two),
        (Err(EniError::Unverifiable("ip")), selected, [false; 3]),
        "the second look alone lists the address the rule selects by"
    );
    let (refusal, _, whole) = over(&[deprecated()]);
    assert_eq!(
        (refusal, whole),
        (Err(EniError::Unverifiable("deprecated")), [false; 3]),
        "the reader turns an address of the second look away"
    );
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    let listing = fake_links::address_listing("ens6");
    let first = Some(fake_links::addressed(&link, &leased));
    (kernel.queued.borrow_mut()).insert(listing.clone(), [first].into());
    kernel.outputs.borrow_mut().insert(listing, None);
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    let classes = kept.classes();
    assert_eq!(
        (
            state.map(drop),
            [classes.defaults, classes.tables, classes.rules].map(|class| class.whole)
        ),
        (Err(EniError::Unverifiable("ip")), [false; 3]),
        "the second look's run fails"
    );
}

/// A capture that refuses starts no further process. Where a route run
/// fails, the IPv4 program's listing by device here, or the run of the
/// program of the links and the IPv4 rules does, the capture refuses
/// with `ip` as a capture of one look does; where a rule selects by the
/// device's address, it refuses with `rules`. In each the count of the
/// address listing's runs shows no second look, though the listing the
/// second look would read holds a deprecated address.
#[test]
fn a_capture_that_refuses_makes_no_second_look() {
    let selecting = "0:\tfrom all lookup local\n32765:\tfrom 10.0.1.5 lookup 10001\n\
                     32766:\tfrom all lookup main\n32767:\tfrom all lookup default\n";
    let rows = [
        (ROUTES, None, "ip"),
        (READ4[1], None, "ip"),
        (RULES, Some(selecting.to_owned()), "rules"),
    ];
    for (command, output, word) in rows {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        let link = fake_links::ens6();
        let leased = [fake_links::ens6_address()];
        script(&kernel, (&link, &leased), (&link, &[deprecated()]));
        (kernel.outputs.borrow_mut()).insert(command.to_owned(), output);
        let (state, _) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        assert_eq!(
            (state.map(drop), looks(&kernel)),
            (Err(EniError::Unverifiable(word)), 1),
            "{command}: {:?}",
            kernel.runs.borrow()
        );
    }
}

/// A bind captures the ENI's state in each of its two checks. The first
/// check's capture looks at the addresses once and the second check's,
/// the bind's last capture, twice: a bind that goes through ran the
/// address listing three times. An address that turns deprecated behind
/// the first check's look is refused by the first look of the last
/// capture, and one that turns between the two looks of the last capture
/// by its second look. Both refuse behind the read of the ENI's
/// neighbors, which a bind makes behind its first check alone, and ahead
/// of the ENI's driver write: the bind writes nothing. The case gives
/// each bind the number of looks that read the address as preferred.
#[test]
fn a_bind_refuses_an_address_that_turns_deprecated_behind_its_first_check_and_writes_nothing() {
    let link = fake_links::ens6();
    let listing = fake_links::address_listing("ens6");
    let met = |ahead: Option<usize>| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        if let Some(ahead) = ahead {
            let turned = Some(fake_links::addressed(&link, &[deprecated()]));
            (binder.kernel.outputs.borrow_mut()).insert(listing.clone(), turned);
            let preferred = fake_links::addressed(&link, &[ending()]);
            let queue = std::iter::repeat_n(Some(preferred), ahead).collect();
            (binder.kernel.queued.borrow_mut()).insert(listing.clone(), queue);
        }
        let answer = match bind_eni(&binder, None, &FakeMetadata::new()) {
            Err(BindError::Eni(EniError::Unverifiable(word))) => word.to_owned(),
            other => format!("{:?}", other.map(drop)),
        };
        let resolved = (binder.kernel.runs.borrow().iter()).any(|run| run == READ[1]);
        (answer, resolved, untouched(&binder), looks(&binder.kernel))
    };
    assert_eq!(
        [met(None), met(Some(1)), met(Some(2))],
        [
            ("Ok(())".to_owned(), true, false, 3),
            ("deprecated".to_owned(), true, true, 2),
            ("deprecated".to_owned(), true, true, 3)
        ],
        "for a bind of the fixture's own listing, for a turn behind the first check's look and for \
         one between the two looks of the last capture: (the word of the bind's answer, whether \
         the bind read the ENI's neighbors, whether it wrote nothing, the runs of the address \
         listing)"
    );
}

/// Each approved attribute outside the restoration domain that appears
/// between the two captures of a bind is refused by the bind's last
/// capture in the attribute's own word, as a capture of one look refuses
/// it. The case binds the fixture's ENI alone under the script of the
/// combined bind's case (`network_tests`): each command that plants the
/// attribute answers the first capture as the fixture prints it and the
/// next run with the planted text, and the address table gains the
/// attribute's line at the read of the ENI's neighbors, which stands
/// between the captures. The first capture looks at the address listing
/// once and so reads it ahead of the attribute; the last capture's first
/// look reads the planted listing, and the refusal of that read stands:
/// the capture makes no second look, whose listing would be the
/// fixture's own again, so the address listing ran twice in the bind at
/// the most, and once where the last capture refuses ahead of its
/// programs' feed. A
/// second look judged ahead of the rules would answer `ip` for the
/// altname that a rule names, and a first capture of two looks would
/// meet the planted listing ahead of the neighbors' read.
#[test]
fn each_attribute_that_appears_between_the_captures_refuses_in_its_own_word_at_the_first_look() {
    let met = ATTRIBUTES.iter().map(|attribute| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        for (command, output) in attribute.planted() {
            let first = binder.kernel.outputs.borrow().get(&command).cloned();
            let first = first.or_else(|| binder.kernel.listed6(&command).map(Some));
            binder.kernel.queued.borrow_mut().insert(
                command,
                [first.unwrap_or(Some(String::new())), Some(output)].into(),
            );
        }
        fixture.file("proc/thread-self/net/if_inet6", LINK_LOCAL);
        if let Some(line) = attribute.inet6 {
            let table = fixture.root.join("proc/thread-self/net/if_inet6");
            let plant = move || std::fs::write(table, format!("{LINK_LOCAL}{line}")).unwrap();
            let at = Some((READ[1].to_owned(), Box::new(plant) as _));
            binder.kernel.during_run.replace(at);
        }
        let refused = match bind_eni(&binder, None, &FakeMetadata::new()) {
            Err(BindError::Eni(EniError::Unverifiable(word))) => word.to_owned(),
            other => format!("{:?}", other.map(drop)),
        };
        let resolved = (binder.kernel.runs.borrow().iter()).any(|run| run == READ[1]);
        let twice = looks(&binder.kernel) < 3;
        (attribute.name, refused, resolved, untouched(&binder), twice)
    });
    let asked = (ATTRIBUTES.iter()).map(|attribute| {
        (
            attribute.name,
            attribute.detail.to_owned(),
            true,
            true,
            true,
        )
    });
    assert_eq!(
        met.collect::<Vec<_>>(),
        asked.collect::<Vec<_>>(),
        "for each attribute: (its name, the word of the bind's refusal, whether the bind read the \
         ENI's neighbors, whether it wrote nothing, whether the address listing ran twice at the most)"
    );
}
