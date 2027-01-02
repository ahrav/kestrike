//! A bind's neighbor read asks the kernel for each hop's proxy entry by its key.
//!
//! The proxy listing of a read shows entries that stand; two listings that agree can both lack one. So each read
//! looks every hop up once more, by its address on the ENI's device, and takes a MAC only where the kernel answered
//! that it found no such entry. The cases resolve next hops through `Host::next_hops` on the fake kernel, whose proxy
//! listing a case scripts apart from the entries its lookups find, or script how a lookup's run ends. The last case
//! runs the lookup itself through the system kernel and the host's own `ip`. The case of a whole bind, whose two
//! listing runs both lost the entry, stands with those of the listings (`interrupted_listing_tests.rs`).

use std::fs;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;

use super::eni::{Eni, EniError, without_proxy};
use super::fake_neighbors::{Entry, READ, not_found};
use super::fixture::{
    ENI, ENI_BDF, ENI_NETDEV, FakeKernel, FakeMetadata, Fixture, neighbor_entry, not_run,
    spawn_quiet,
};
use super::host::{Kernel, SysfsKernel};
use super::listing;

/// Three addresses of the ENI's subnet, each its own next hop.
const HOPS: [Ipv4Addr; 3] = [
    Ipv4Addr::new(10, 0, 1, 9),
    Ipv4Addr::new(10, 0, 1, 10),
    Ipv4Addr::new(10, 0, 1, 11),
];
const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 1);

/// The MAC of the reachable entry of `hop`, an address of the ENI's
/// subnet, and that MAC as `ip` prints it.
fn mac(hop: Ipv4Addr) -> ([u8; 6], String) {
    let last = hop.octets()[3];
    (
        [0x0a, 0, 0, 0, 1, last],
        format!("0a:00:00:00:01:{last:02x}"),
    )
}

/// A host whose ENI has a reachable entry for each of `hops` and whose
/// proxy listing prints no entry in any run, whatever entries stand.
fn unlisted(hops: &[Ipv4Addr]) -> (Fixture, FakeKernel, Eni) {
    let fixture = Fixture::new(512);
    let entries: String = (hops.iter())
        .map(|hop| neighbor_entry(&hop.to_string(), Some(&mac(*hop).1), "REACHABLE"))
        .collect();
    fs::write(fixture.root.join("neigh/ens6"), entries).unwrap();
    let kernel = FakeKernel::new(&fixture.host);
    (kernel.outputs.borrow_mut()).insert(READ[0].to_owned(), Some("[]\n".to_owned()));
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    (fixture, kernel, eni)
}

/// Gives the ENI's device a proxy entry of each of `hops` under `root`.
fn proxied(root: &Path, hops: &[Ipv4Addr]) {
    let entry = |hop: &Ipv4Addr| Entry::at(&hop.to_string()).flag("proxy").line();
    fs::create_dir_all(root.join("proxy")).unwrap();
    fs::write(
        root.join("proxy/ens6"),
        hops.iter().map(entry).collect::<String>(),
    )
    .unwrap();
}

/// The input of one run of lookups of `hops` on the ENI's device.
fn lookup(hops: &[Ipv4Addr]) -> String {
    (hops.iter())
        .map(|hop| format!("neigh get proxy {hop} dev ens6\n"))
        .collect()
}

/// A lookup's one accepted absence is the kernel's not-found for the
/// hop's own command. The hop has a reachable entry and the listing shows
/// no proxy entry, so a read that took any other end of the lookup as
/// absence would resolve the hop. Each row is one end of the run: another
/// text on standard error behind a failed exit, such a text ahead of,
/// inside or behind the not-found, a part of the not-found alone, the
/// not-found of another command or of the ordinary table, a success that
/// printed no entry of the hop, and a run that was stopped or never
/// started. The text of the not-found is the tool's answer only as the
/// text of a failed exit: under an error of another kind, as one of the
/// runner's own, it shows nothing. Each refuses the read with `neighbors`,
/// with nothing solicited. The two controls are the not-found, which
/// leaves the hop its MAC, and the entry itself, which refuses the hop by
/// name.
#[test]
fn a_lookup_that_ends_in_anything_but_the_hop_s_not_found_or_its_entry_refuses_the_read() {
    let [hop, ..] = HOPS;
    let resolved = |end: io::Result<String>| {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        kernel.lookup_ends.borrow_mut().push_back(end);
        let answer = fixture.host.next_hops(&kernel, &eni, &[hop]);
        assert_eq!(kernel.solicits.borrow().len(), 0, "{answer:?}");
        answer
    };
    let failed = |said: &str| Err(io::Error::other(said.to_owned()));
    let absent = not_found(1);
    let (words, number) = absent.split_once('\n').unwrap();
    assert_eq!(resolved(failed(&absent)), Ok(vec![(hop, mac(hop).0)]));
    let entry = "{\"dst\":\"10.0.1.9\",\"dev\":\"ens6\",\"proxy\":null}";
    assert_eq!(
        resolved(Ok(format!("[{entry}]\n"))),
        Err(EniError::Neighbor(hop))
    );
    let said = [
        String::new(),
        format!("Cannot find device \"ens6\"\n{number}"),
        format!("Error: Unknown device ifindex.\n{number}"),
        format!("Error: Neighbour entry not found.\n{number}"),
        format!("RTNETLINK answers: Operation not permitted\n{number}"),
        format!("RTNETLINK answers: Operation not supported\n{number}"),
        format!("RTNETLINK answers: No such file or directory\n{number}"),
        format!("{words}\n"),
        number.to_owned(),
        not_found(2),
        format!("Message truncated\n{absent}"),
        format!("{words}\nMessage truncated\n{number}"),
        format!("{absent}Message truncated\n"),
        format!("{absent}{}", not_found(2)),
        format!("{absent}{absent}"),
    ];
    let printed = [
        String::new(),
        "[]\n".to_owned(),
        format!("[{entry}]"),
        format!("[{entry}]\n[{entry}]\n"),
        format!("[{entry},{}]\n", entry.replace("1.9", "1.10")),
        format!("[{}]\n", entry.replace("1.9", "1.10")),
        format!("[{}]\n", entry.replace("ens6", "ens7")),
        format!("[{}]\n", entry.replace(",\"proxy\":null", "")),
        "10.0.1.9 dev ens6 proxy \n".to_owned(),
    ];
    let kinds = [
        io::ErrorKind::TimedOut,
        io::ErrorKind::FileTooLarge,
        io::ErrorKind::InvalidData,
        io::ErrorKind::NotFound,
    ];
    let told = [io::ErrorKind::InvalidData, io::ErrorKind::TimedOut]
        .map(|kind| Err(io::Error::new(kind, absent.clone())));
    let ends = (said.iter().map(|said| failed(said)))
        .chain(printed.map(Ok))
        .chain(kinds.map(|kind| Err(kind.into())))
        .chain(told);
    for end in ends {
        let shown = format!("{end:?}");
        assert_eq!(
            resolved(end),
            Err(EniError::Unverifiable("neighbors")),
            "{shown}"
        );
    }
}

/// One run looks up every hop of the read, and the first hop whose entry
/// it finds is the one refused. A hop that is absent fails its command,
/// and the run with it, so neither the run's exit nor one not-found tells
/// of the others: a read that took either for every hop would resolve all
/// three. The found hop is looked up once more alone, since a failed run
/// hands out no entry. Where every hop has an entry no command fails, and
/// the run's own output names the first hop with no second run: a read
/// that asked once more there would refuse by the second run's answer.
/// In the fifth row the found hop's entry is gone by the second lookup.
/// No lookup showed the entry and the first one did not show it absent,
/// so the read refuses with `neighbors`. The rows behind it are runs
/// whose every command succeeded and whose output is not one array for
/// each hop with that hop's own entry: an array too few, the entries in
/// another order, an array of no entry, and an entry of another device.
/// Each refuses with `neighbors` on that one run. So do the three rows of
/// a failed run whose text holds the not-found pairs in another order, or
/// one pair twice, in the place of a pair or beside all three: a read that
/// took the pairs as a set of numbers would resolve the three hops of the
/// first, and ask once more behind the second.
#[test]
fn a_lookup_of_several_hops_names_the_first_hop_with_an_entry() {
    let [_, second, third] = HOPS;
    let twice = [lookup(&HOPS), lookup(&[second])];
    let gone = Err(io::Error::other(not_found(1) + &not_found(3)));
    let found = |hop: Ipv4Addr, netdev: &str| {
        format!("[{{\"dst\":\"{hop}\",\"dev\":\"{netdev}\",\"proxy\":null}}]\n")
    };
    let printed = |entries: [(usize, &str); 3]| {
        Ok((entries.iter())
            .map(|&(hop, netdev)| found(HOPS[hop], netdev))
            .collect::<String>())
    };
    let unreadable = || Err(EniError::Unverifiable("neighbors"));
    let said = |numbers: &[usize]| {
        Err(io::Error::other(
            numbers.iter().map(|&at| not_found(at)).collect::<String>(),
        ))
    };
    let rows = [
        (
            vec![second],
            None,
            Err(EniError::Neighbor(second)),
            &twice[..],
        ),
        (
            vec![second, third],
            None,
            Err(EniError::Neighbor(second)),
            &twice[..],
        ),
        (
            HOPS.to_vec(),
            None,
            Err(EniError::Neighbor(HOPS[0])),
            &twice[..1],
        ),
        (
            vec![],
            None,
            Ok(HOPS.map(|hop| (hop, mac(hop).0)).to_vec()),
            &twice[..1],
        ),
        (vec![], Some(gone), unreadable(), &twice[..]),
        (vec![], Some(said(&[2, 1, 3])), unreadable(), &twice[..1]),
        (vec![], Some(said(&[1, 1, 3])), unreadable(), &twice[..1]),
        (vec![], Some(said(&[1, 1, 2, 3])), unreadable(), &twice[..1]),
        (
            vec![],
            Some(Ok(found(HOPS[0], "ens6") + &found(second, "ens6"))),
            unreadable(),
            &twice[..1],
        ),
        (
            vec![],
            Some(printed([(1, "ens6"), (0, "ens6"), (2, "ens6")])),
            unreadable(),
            &twice[..1],
        ),
        (
            vec![],
            Some(Ok(found(HOPS[0], "ens6")
                + "[]\n"
                + &found(HOPS[2], "ens6"))),
            unreadable(),
            &twice[..1],
        ),
        (
            vec![],
            Some(printed([(0, "ens6"), (1, "ens7"), (2, "ens6")])),
            unreadable(),
            &twice[..1],
        ),
    ];
    for (held, scripted, answer, lookups) in rows {
        let (fixture, kernel, eni) = unlisted(&HOPS);
        proxied(&fixture.root, &held);
        kernel.lookup_ends.borrow_mut().extend(scripted);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &HOPS),
            answer,
            "{held:?}"
        );
        assert_eq!(kernel.lookups.borrow()[..], *lookups, "{held:?}");
    }
}

/// Every read looks up every hop, behind the read's wait. The first read
/// resolves the first hop from its reachable entry and leaves the gateway,
/// which is solicited. In the wait of the next read the first hop gains a
/// proxy entry that no listing shows, and that read refuses the hop. A
/// read that looked up the unresolved hop alone, or that made its lookup
/// ahead of its wait, would resolve the gateway there and answer with both
/// MACs, as the control without the entry does.
#[test]
fn a_later_read_s_lookup_refuses_a_hop_that_an_earlier_read_resolved() {
    let [hop, ..] = HOPS;
    let both = lookup(&[hop, GATEWAY]);
    let lookups = [both.clone(), both, lookup(&[hop])];
    for (arrives, answer, lookups) in [
        (true, Err(EniError::Neighbor(hop)), &lookups[..]),
        (
            false,
            Ok(vec![(hop, mac(hop).0), (GATEWAY, mac(GATEWAY).0)]),
            &lookups[..2],
        ),
    ] {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        (kernel.answers.borrow_mut()).insert(GATEWAY, "0a:00:00:00:01:01");
        let root = fixture.root.clone();
        (kernel.on_settle.borrow_mut()).push(Box::new(move || {
            if arrives {
                proxied(&root, &[hop]);
            }
        }));
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop, GATEWAY]),
            answer,
            "with a proxy entry: {arrives}"
        );
        assert_eq!(kernel.lookups.borrow()[..], *lookups, "{arrives}");
        assert_eq!(*kernel.solicits.borrow(), ["10.0.1.1 dev ens6"]);
    }
}

/// The last read answers for every hop. The first read resolves the first
/// hop and leaves the gateway, which is solicited; in the wait of the next
/// read the first hop's entry turns to another MAC, and the read that
/// resolves the gateway lists it so. A resolution that kept the MAC of its
/// first read would publish one that its own last listing contradicts.
#[test]
fn a_hop_whose_entry_turns_to_another_mac_ahead_of_the_last_read_resolves_to_that_one() {
    let [hop, ..] = HOPS;
    let (fixture, kernel, eni) = unlisted(&[hop]);
    (kernel.answers.borrow_mut()).insert(GATEWAY, "0a:00:00:00:01:01");
    let table = fixture.root.join("neigh/ens6");
    (kernel.on_settle.borrow_mut()).push(Box::new(move || {
        let held = fs::read_to_string(&table).unwrap();
        let turned = held.replace(&mac(hop).1, "0a:00:00:00:02:09");
        assert_ne!(held, turned, "premise: the hop's entry stands");
        fs::write(&table, turned).unwrap();
    }));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop, GATEWAY]),
        Ok(vec![
            (hop, [0x0a, 0, 0, 0, 2, 9]),
            (GATEWAY, mac(GATEWAY).0)
        ])
    );
    assert_eq!(*kernel.solicits.borrow(), ["10.0.1.1 dev ens6"]);
}

/// The lookup stands behind both listings. The hop's proxy entry arrives
/// while `ip` lists the ordinary entries, behind the proxy listing, which
/// printed none: the lookup alone can show it, and the read refuses the
/// hop by name, with nothing solicited. A read that looked the hop up
/// ahead of the ordinary listing and took that answer behind it would
/// resolve the hop from its reachable entry, as the control does, in
/// which no entry arrives. The device does not change in either row.
#[test]
fn a_proxy_entry_that_arrives_between_the_listings_and_the_lookup_refuses_its_hop() {
    let [hop, ..] = HOPS;
    for (arrives, answer) in [
        (true, Err(EniError::Neighbor(hop))),
        (false, Ok(vec![(hop, mac(hop).0)])),
    ] {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        let root = fixture.root.clone();
        let arrive = Box::new(move || {
            if arrives {
                proxied(&root, &[hop]);
            }
        });
        (kernel.during_run).replace(Some((READ[1].to_owned(), arrive)));
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            answer,
            "an entry arrives: {arrives}"
        );
        assert!(
            kernel.during_run.borrow().is_none(),
            "premise: the ordinary listing ran: {arrives}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{arrives}");
        assert_eq!(*kernel.lookups.borrow(), [lookup(&[hop])], "{arrives}");
        assert_eq!(
            fixture.host.netdev_index_on(ENI_NETDEV, ENI_BDF),
            Some(6),
            "premise: the device is the one the read began with: {arrives}"
        );
    }
}

/// The two listings and the lookup name the ENI by its device's name, so
/// the name has to stand for the ENI across them: the read takes the
/// device's interface index, on the ENI's PCI function, ahead of the
/// ordinary listing and again behind the lookup. In each row the name
/// passes to another device, once while `ip` lists the ordinary entries
/// and once while it looks the hop up: it gets another index, moves to
/// another function or leaves. A lookup behind the change asked another
/// device, whose not-found tells nothing of the ENI, and the read refuses
/// with `neighbors`. A read that took the index once, on either side,
/// would resolve the hop in one of the first two rows, and one that took
/// its second index ahead of the lookup in each row of a change inside it.
/// The control changes nothing and resolves the hop. A name that sysfs does
/// not show as a device when the read starts, as one the device holds as
/// an alternative name alone, gives no index at the first reading: the
/// read refuses behind its proxy listing, with no ordinary listing and no
/// lookup made.
#[test]
fn a_device_that_changes_between_the_listing_and_the_lookup_s_end_refuses_the_read() {
    let [hop, ..] = HOPS;
    type Change = fn(&Path);
    let changes: [(&str, Change); 4] = [
        ("no change", |_| ()),
        ("another index", |device| {
            fs::write(device.join("ifindex"), "9\n").unwrap();
        }),
        ("another function", |device| {
            fs::remove_file(device.join("device")).unwrap();
            let other = Path::new("../../../bus/pci/devices/0000:00:05.0");
            std::os::unix::fs::symlink(other, device.join("device")).unwrap();
        }),
        ("no device", |device| {
            fs::rename(device, device.with_file_name("ens9")).unwrap();
        }),
    ];
    let runs = [READ[1].to_owned(), lookup(&[hop]).trim_end().to_owned()];
    let rows = (changes.iter()).flat_map(|row| runs.iter().map(move |run| (*row, run)));
    for ((what, change), during) in rows {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        let device = fixture.host.sys.join("class/net").join(ENI_NETDEV);
        assert_eq!(
            fixture.host.netdev_index_on(ENI_NETDEV, ENI_BDF),
            Some(6),
            "premise: the ENI's device stands at its index"
        );
        let changed = Box::new(move || change(&device));
        kernel.during_run.replace(Some((during.clone(), changed)));
        let answer = match what {
            "no change" => Ok(vec![(hop, mac(hop).0)]),
            _ => Err(EniError::Unverifiable("neighbors")),
        };
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            answer,
            "{what}, during {during}"
        );
        assert!(
            kernel.during_run.borrow().is_none(),
            "premise: the change fell into the run of {during}: {what}"
        );
        assert_eq!(*kernel.lookups.borrow(), [lookup(&[hop])], "{what}");
    }
    let (fixture, kernel, eni) = unlisted(&[hop]);
    let device = fixture.host.sys.join("class/net").join(ENI_NETDEV);
    fs::rename(&device, device.with_file_name("ens9")).unwrap();
    let runs = kernel.runs.borrow().len();
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[hop]),
        Err(EniError::Unverifiable("neighbors"))
    );
    assert_eq!(kernel.runs.borrow()[runs..], READ[..1]);
    assert!(kernel.lookups.borrow().is_empty());
    assert!(
        kernel.lookup_starts.borrow().is_empty(),
        "no run of lookups was started and dropped"
    );
}

/// Two equal readings of the index do not show that the name stood for
/// the ENI's device between them: a name that left the device and came
/// back was `ip`'s name for another device in between. The kernel sends a
/// uevent for a rename before another rename starts, and the read takes
/// the host's count of uevents ahead of its first index reading and
/// behind its second. In the first two rows the ENI's device gives its
/// name to another device and takes it back, once while `ip` lists the
/// ordinary entries and once while it looks the hop up, and the count
/// moves by the four renames. The hop has a proxy entry on the ENI's
/// device that no listing shows, and the lookup answers as for the device
/// that held the name meanwhile, with a not-found. Both index readings
/// are the ENI's, and the read refuses with `neighbors`: one that held
/// the name to its two index readings alone would take the hop's MAC, as
/// the control does, in which the count stands. The third row moves the
/// count alone, as a device event elsewhere on the host does, and refuses
/// as well, and so do the two rows in which the count is gone, or reads
/// as no number, at the read's second reading of it: a read that refused
/// only for a second count that is another number would take the hop's
/// MAC there. A count that reads as no number at the read's start refuses
/// behind the proxy listing, with no ordinary listing made and no run of
/// lookups started.
#[test]
fn a_name_that_leaves_the_device_and_returns_inside_a_read_refuses_the_read() {
    let [hop, ..] = HOPS;
    let runs = [READ[1].to_owned(), lookup(&[hop]).trim_end().to_owned()];
    type Change = fn(&Path, &Path);
    let renamed: Change = |device, counter| {
        let (away, other) = (device.with_file_name("ens9"), device.with_file_name("ens5"));
        let (away, other) = (away.as_path(), other.as_path());
        for (from, to) in [
            (device, away),
            (other, device),
            (device, other),
            (away, device),
        ] {
            fs::rename(from, to).unwrap();
        }
        fs::write(counter, "7069\n").unwrap();
    };
    let elsewhere: Change = |_, counter| fs::write(counter, "7066\n").unwrap();
    let gone: Change = |_, counter| fs::remove_file(counter).unwrap();
    let unread: Change = |_, counter| fs::write(counter, "x\n").unwrap();
    let rows: [(&str, Change, &str); 6] = [
        ("renamed in the listing", renamed, &runs[0]),
        ("renamed in the lookup", renamed, &runs[1]),
        ("an event of another device", elsewhere, &runs[1]),
        ("no count at the second reading", gone, &runs[1]),
        ("no number at the second reading", unread, &runs[1]),
        ("no event", |_, _| (), &runs[1]),
    ];
    for (what, change, during) in rows {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        proxied(&fixture.root, &[hop]);
        kernel.show_absent(1, 1);
        let device = fixture.host.sys.join("class/net").join(ENI_NETDEV);
        let counter = fixture.host.sys.join("kernel/uevent_seqnum");
        assert_eq!(
            fs::read_to_string(&counter).unwrap(),
            "7065\n",
            "premise: the count at the read's start"
        );
        let changed = Box::new(move || change(&device, &counter));
        (kernel.during_run).replace(Some((during.to_owned(), changed)));
        let answer = match what {
            "no event" => Ok(vec![(hop, mac(hop).0)]),
            _ => Err(EniError::Unverifiable("neighbors")),
        };
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            answer,
            "{what}"
        );
        assert!(
            kernel.during_run.borrow().is_none(),
            "premise: the change fell into the run of {during}: {what}"
        );
        assert_eq!(
            fixture.host.netdev_index_on(ENI_NETDEV, ENI_BDF),
            Some(6),
            "premise: the name is the ENI's device's again: {what}"
        );
        assert_eq!(*kernel.lookups.borrow(), [lookup(&[hop])], "{what}");
    }
    for count in ["", "x\n", "-1\n"] {
        let (fixture, kernel, eni) = unlisted(&[hop]);
        fs::write(fixture.host.sys.join("kernel/uevent_seqnum"), count).unwrap();
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[hop]),
            Err(EniError::Unverifiable("neighbors")),
            "{count:?}"
        );
        assert_eq!(kernel.runs.borrow()[runs..], READ[..1], "{count:?}");
        assert!(kernel.lookup_starts.borrow().is_empty(), "{count:?}");
    }
}

/// `ip` prints an entry under the name it was asked by, so an entry that
/// a lookup finds is the ENI's only where the name stood for the ENI's
/// device to the lookup's end. In each row the lookup finds a proxy entry
/// of a hop under the ENI's name, in its one run or in the second run
/// that follows a run with a hop absent, and inside that run the device
/// of the name gets another index: the entry may be another device's,
/// and the read refuses with `neighbors`. A read that handed the found
/// entry on ahead of its second index reading would refuse for the hop
/// by name, as each control does, whose device does not change.
#[test]
fn an_entry_found_under_a_name_that_changed_devices_refuses_with_neighbors() {
    let [first, second, _] = HOPS;
    // A row: the hops asked, the hop with an entry, and the runs of lookups the read makes.
    let rows = [
        (&HOPS[..1], first, vec![lookup(&HOPS[..1])]),
        (&HOPS[..], second, vec![lookup(&HOPS), lookup(&[second])]),
    ];
    for (asked, held, lookups) in rows {
        for changes in [true, false] {
            let (fixture, kernel, eni) = unlisted(asked);
            proxied(&fixture.root, &[held]);
            let index = (fixture.host.sys.join("class/net"))
                .join(ENI_NETDEV)
                .join("ifindex");
            let during = lookup(&[held]).trim_end().to_owned();
            let changed = Box::new(move || {
                if changes {
                    fs::write(&index, "9\n").unwrap();
                }
            });
            kernel.during_run.replace(Some((during, changed)));
            let answer = match changes {
                true => EniError::Unverifiable("neighbors"),
                false => EniError::Neighbor(held),
            };
            assert_eq!(
                fixture.host.next_hops(&kernel, &eni, asked),
                Err(answer),
                "{asked:?}, a change: {changes}"
            );
            assert!(
                kernel.during_run.borrow().is_none(),
                "premise: the change fell into the run that found the entry: {asked:?}"
            );
            assert_eq!(*kernel.lookups.borrow(), lookups, "{asked:?}, {changes}");
        }
    }
}

/// The lookup itself, through the system kernel and the host's own `ip`,
/// against this kernel: two addresses set aside for documentation have no
/// proxy entry on the loopback device, and each lookup's not-found is told
/// as one; a device the host lacks refuses with `neighbors`. The case
/// holds the words this kernel and this `ip` print for a not-found to
/// those the read takes, and shows that a run whose every command failed
/// is read to its end. It cannot show an entry that the kernel finds: one
/// has to be added first, which takes `CAP_NET_ADMIN` in a network
/// namespace.
///
/// The host is not the case's own, so the case first reads what its
/// answers rest on, by other means than the lookup: an `ip` that a bind
/// admits, which prints the kernel's message for another request the
/// kernel refuses, an ordinary entry that is absent; a proxy listing with
/// no entry of either address on the loopback device or on no device; and
/// no device of the name the case takes for none. A host that lacks one
/// of them runs no body.
#[test]
fn the_host_s_own_ip_tells_a_not_found_from_a_device_the_host_lacks() {
    // `spawn_quiet` keeps the case's children from holding copies of another case's descriptors.
    let quiet = spawn_quiet();
    let hops = [
        Ipv4Addr::new(198, 51, 100, 1),
        Ipv4Addr::new(198, 51, 100, 2),
    ];
    let version = SysfsKernel.list("ip", &["-V"], "");
    if !matches!(&version, Ok(line) if listing::admitted(line).is_ok()) {
        return not_run("this host has no ip that a bind admits");
    }
    let ordinary = ["-4", "neigh", "get", "198.51.100.1", "dev", "lo"];
    let said = SysfsKernel.list("ip", &ordinary, "");
    if !matches!(&said, Err(said) if said.to_string() == "Error: Neighbour entry not found.\n") {
        return not_run("this host's ip prints no message of the kernel for an absent entry");
    }
    let listed = SysfsKernel.list("ip", &["-4", "-json", "-N", "neigh", "show", "proxy"], "");
    let free = listed.ok().and_then(|listed| {
        let [entries] = listing::arrays(&listed).ok()?;
        let entries = listing::proxies(&entries).ok()?;
        let held = |entry: &listing::Neighbor<'_>| {
            hops.contains(&entry.address) && entry.device.is_none_or(|named| named == "lo")
        };
        Some(!entries.iter().any(held))
    });
    if free != Some(true) {
        return not_run("this host's proxy entries hold an address of the case, or do not list");
    }
    if Path::new("/sys/class/net/ks-no-device")
        .symlink_metadata()
        .is_ok()
    {
        return not_run("this host has a device of the name the case takes for none");
    }
    let answers = ["lo", "ks-no-device"].map(|netdev| without_proxy(&SysfsKernel, netdev, &hops));
    drop(quiet);
    assert_eq!(answers, [Ok(()), Err(EniError::Unverifiable("neighbors"))]);
}
