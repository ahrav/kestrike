//! A capture's second look at the ENI's address listing. Behind the
//! finishes of its four programs a capture runs the address listing once
//! more, as a plain listing run of the same command, and holds what the
//! reader gives of it against the first look: an address the reader turns
//! away refuses in the reader's word, and a listing that differs in the
//! device's index, its alternative names, its IPv4 addresses in listed
//! order or its IPv6 addresses refuses with `ip`. A lifetime that counted
//! down is no difference.
//!
//! The fake kernel answers a command line from its queue first and from
//! its scripted outputs then, so a case gives the first look one listing,
//! through the queue, and the second look another. Each case runs the
//! capture (`Host::net_state`) or a bind over the fake kernel.

use super::binder::BindError;
use super::binder_tests::{bind_eni, new_binder, untouched};
use super::eni::{EniError, Listings, NetState};
use super::eni_classes_tests::ROUTES;
use super::fake_links::{self, Address, Link};
use super::fake_neighbors::READ;
use super::fake_routes::READ4;
use super::fixture::{FakeKernel, FakeMetadata, Fixture};

/// The address of the fixture's ENI as the kernel lists it once its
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

/// What a capture of the fixture's ENI returns and keeps where its first
/// look at the address listing reads `first` and its second `second`, with
/// the number of runs of the address listing it made.
fn looked(
    first: (&Link, &[Address]),
    second: (&Link, &[Address]),
) -> (Result<NetState, EniError>, Listings, usize) {
    let fixture = Fixture::new(512);
    let kernel = FakeKernel::new(&fixture.host);
    script(&kernel, first, second);
    let (state, kept) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
    let listing = fake_links::address_listing("ens6");
    let looks = (kernel.runs.borrow().iter())
        .filter(|run| **run == listing)
        .count();
    (state, kept, looks)
}

/// The answer of a capture whose two looks read `first` and `second` of
/// the fixture's own link.
fn captured(first: &[Address], second: &[Address]) -> Result<Vec<String>, EniError> {
    let link = fake_links::ens6();
    let (state, _, _) = looked((&link, first), (&link, second));
    state.map(|state| state.addresses)
}

/// An address whose preferred lifetime ends between the two looks is
/// deprecated in the second, and the capture refuses with the reader's
/// word for it. The first look read the address as preferred: a capture
/// that read the listing once would record it so, and a release would
/// write it back as preferred with no end.
#[test]
fn an_address_that_turns_deprecated_between_the_two_looks_refuses_the_capture() {
    let leased = fake_links::ens6_address();
    assert_eq!(
        captured(std::slice::from_ref(&leased), std::slice::from_ref(&leased)),
        Ok(vec!["10.0.1.5/24 brd 10.0.1.255 metric 1003".to_owned()]),
        "premise: the capture takes the address where both looks read it as preferred"
    );
    assert_eq!(
        captured(&[leased], &[deprecated()]),
        Err(EniError::Unverifiable("deprecated"))
    );
}

/// The second look is read by the reader of the first, so each address it
/// turns away refuses in its own word: a peer, another label, another
/// scope, and a member outside the row.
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
    let arrived = [
        fake_links::ens6_address(),
        Address::inet("fe80::811:22ff:fe33:4455", 64, "")
            .family("inet6")
            .scope("253")
            .unlabeled(),
    ];
    let (mut renumbered, mut renamed) = (fake_links::ens6(), fake_links::ens6());
    renumbered.index += 1;
    renamed.name = "ens7".to_owned();
    let named = own.clone().altname("uplink");
    let rows = [
        (&renumbered, &leased[..]),
        (&named, &leased[..]),
        (&own, &arrived[..]),
        (&renamed, &leased[..]),
    ];
    let refused = || Err(EniError::Unverifiable("ip"));
    assert_eq!(
        rows.map(|second| looked((&own, &leased), second).0.map(drop)),
        [refused(), refused(), refused(), refused()],
        "(another index, a joined name, an IPv6 address, another device)"
    );
}

/// A second look whose run fails shows nothing of the addresses behind
/// the other programs' runs, so the capture refuses with `ip`, as it does
/// where the first look's run fails.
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

/// What a capture keeps for the classes of a refusal is the address
/// listing its refusal read. Where the reader turned an address of the
/// second look away, that is the second look's text, which the classes
/// cannot read either, so no class reads whole. Where the two looks differ
/// and each reads, it is the first look's text, and the classes read whole
/// as they do behind a capture that gave its state.
#[test]
fn the_classes_of_a_refusal_read_the_look_that_refused() {
    let link = fake_links::ens6();
    let leased = [fake_links::ens6_address()];
    let (state, kept, _) = looked((&link, &leased), (&link, &[deprecated()]));
    assert_eq!(state.map(drop), Err(EniError::Unverifiable("deprecated")));
    let classes = kept.classes();
    assert!(
        !classes.rules.whole && !classes.defaults.whole && !classes.tables.whole,
        "the classes read the listing the reader refused: {classes:?}"
    );
    let two = [fake_links::ens6_address(), other()];
    let (state, kept, _) = looked((&link, &leased), (&link, &two));
    assert_eq!(state.map(drop), Err(EniError::Unverifiable("ip")));
    let (taken, whole, _) = looked((&link, &leased), (&link, &leased));
    assert!(taken.is_ok(), "premise: {taken:?}");
    assert_eq!(kept.classes(), whole.classes());
    assert!(kept.classes().rules.whole, "{:?}", kept.classes());
}

/// A capture that a failed run has ended cannot give a state, and starts
/// no further process. Where a route run fails, the IPv4 program's
/// listing by device here, or the run of the program of the links and the
/// IPv4 rules does, the capture refuses with `ip` as it does with one
/// look, and the count of the address listing's runs shows no second look.
#[test]
fn a_capture_that_a_failed_run_ended_makes_no_second_look() {
    for failed in [ROUTES, READ4[1]] {
        let fixture = Fixture::new(512);
        let kernel = FakeKernel::new(&fixture.host);
        kernel.outputs.borrow_mut().insert(failed.to_owned(), None);
        let (state, _) = fixture.host.net_state_listed(&kernel, None, "ens6", None);
        assert_eq!(
            state.map(drop),
            Err(EniError::Unverifiable("ip")),
            "{failed}"
        );
        let listing = fake_links::address_listing("ens6");
        let looks = (kernel.runs.borrow().iter())
            .filter(|run| **run == listing)
            .count();
        assert_eq!(looks, 1, "{failed}: {:?}", kernel.runs.borrow());
    }
}

/// A bind captures the ENI's state in each of its two checks, and each
/// capture looks at the addresses twice. An address that turns deprecated
/// between the two looks of the first check refuses the bind there, ahead
/// of its next hops and its record, and one that turns between the two
/// looks of the second check refuses it ahead of the ENI's driver write:
/// in both the bind writes nothing. The case gives each bind the number of
/// looks that read the address as preferred, one for the first check and
/// three for the second, and reads whether the bind went on to the ENI's
/// neighbors, which it reads behind its first check alone.
#[test]
fn a_bind_refuses_an_address_that_turns_deprecated_inside_either_check_and_writes_nothing() {
    let link = fake_links::ens6();
    let listing = fake_links::address_listing("ens6");
    let met = |ahead: usize| {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let turned = Some(fake_links::addressed(&link, &[deprecated()]));
        (binder.kernel.outputs.borrow_mut()).insert(listing.clone(), turned);
        let preferred = fake_links::addressed(&link, &[fake_links::ens6_address()]);
        let queue = std::iter::repeat_n(Some(preferred), ahead).collect();
        (binder.kernel.queued.borrow_mut()).insert(listing.clone(), queue);
        let refused = match bind_eni(&binder, None, &FakeMetadata::new()) {
            Err(BindError::Eni(EniError::Unverifiable(word))) => word.to_owned(),
            other => format!("{:?}", other.map(drop)),
        };
        let resolved = (binder.kernel.runs.borrow().iter()).any(|run| run == READ[1]);
        (refused, resolved, untouched(&binder))
    };
    assert_eq!(
        [met(1), met(3)],
        [
            ("deprecated".to_owned(), false, true),
            ("deprecated".to_owned(), true, true)
        ],
        "for the first check and for the second: (the word of the bind's refusal, whether the bind \
         read the ENI's neighbors, whether it wrote nothing)"
    );
}
