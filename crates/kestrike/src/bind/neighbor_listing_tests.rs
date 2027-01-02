//! A bind's neighbor read, held to the closed form of `listing.rs`.
//!
//! Each case scripts the two listings of one read, the proxy entries of
//! every device and
//! every ordinary entry of the ENI's device, as the JSON `ip -4 -json -N`
//! prints, and resolves one next hop through `Host::next_hops`. Where a
//! case scripts both listings the fixture's own neighbor table is empty,
//! so a hop's MAC comes from the scripted listings alone. The case of the
//! two builds holds the listings to the command lines of `READ`, which the
//! scripts answer, and to their two processes: the proxy listing is a
//! settled listing run of its own, which the fake kernel answers once. The
//! fake kernel holds no proxy entry in any case here, so the read's lookup
//! shows every hop absent and each refusal is a listing's.

use std::collections::VecDeque;
use std::fs;
use std::net::Ipv4Addr;

use super::eni::{Eni, EniError};
use super::fake_neighbors::{Entry, LISTED, READ, json, of_device, table};
use super::fake_routes4;
use super::fixture::{ENI, FakeKernel, FakeMetadata, Fixture};

/// The hop every case but the first resolves, and the hardware address its
/// entry holds.
const HOP: Ipv4Addr = Ipv4Addr::new(10, 0, 1, 9);
const LLADDR: &str = "0a:00:00:00:01:09";
const MAC: [u8; 6] = [0x0a, 0, 0, 0, 1, 9];

/// The fixture with no neighbor entry of its own, its kernel scripted to
/// print `proxies` and `entries` for the two listings of a neighbor read,
/// and its ENI.
fn listed(proxies: &str, entries: &str) -> (Fixture, FakeKernel, Eni) {
    let fixture = Fixture::new(512);
    fs::write(fixture.root.join("neigh/ens6"), "").unwrap();
    let kernel = fake_routes4::kernel(&fixture.host);
    for (line, output) in READ.into_iter().zip([proxies, entries]) {
        let scripted = Some(output.to_owned());
        kernel
            .outputs
            .borrow_mut()
            .insert(line.to_owned(), scripted);
    }
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    (fixture, kernel, eni)
}

/// What a resolution answers: each peer with the MAC of its next hop.
type Hops = Result<Vec<(Ipv4Addr, [u8; 6])>, EniError>;

/// What the resolution of [`HOP`] answers beside an empty proxy listing and
/// the ordinary listing `entries`, and how many solicitations it sent. A
/// resolution that solicits nothing ran its one read and nothing else: no
/// flush and no second read.
fn resolved(entries: &str) -> (Hops, usize) {
    let (fixture, kernel, eni) = listed("[]\n", entries);
    let runs = kernel.runs.borrow().len();
    let hops = fixture.host.next_hops(&kernel, &eni, &[HOP]);
    let solicits = kernel.solicits.borrow().len();
    if solicits == 0 {
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{entries}");
    }
    (hops, solicits)
}

/// A reachable entry of [`HOP`] with its hardware address.
fn reachable() -> Entry {
    Entry::at("10.0.1.9").lladdr(LLADDR).state("REACHABLE")
}

/// A reply queued for a listing answers one run of it, and each run behind
/// it reads the fixture's own table again: the first read of the hop finds
/// the queued empty listing, and the read behind the solicitation finds
/// the entry the solicitation wrote into the table.
#[test]
fn a_drained_reply_queue_hands_a_listing_back_to_the_fixture_s_table() {
    let fixture = Fixture::new(512);
    fs::write(fixture.root.join("neigh/ens6"), "").unwrap();
    let kernel = fake_routes4::kernel(&fixture.host);
    let once = VecDeque::from([Some("[]\n".to_owned())]);
    kernel.queued.borrow_mut().insert(READ[1].to_owned(), once);
    kernel.answers.borrow_mut().insert(HOP, LLADDR);
    let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Ok(vec![(HOP, MAC)])
    );
    assert_eq!(*kernel.solicits.borrow(), ["10.0.1.9 dev ens6"]);
}

/// One read has two listings, each fed to a start of `ip` of its own: the
/// first is fed the proxy listing of
/// every device, as a settled listing run, and the second the ordinary
/// listing of the ENI's, as a plain one. The fake kernel answers a settled
/// listing run in one process, so the listings are two processes here; the
/// tool runner starts `ip` two to six times for the proxy listing. Each prints one JSON array on a
/// line of its own, and the hop's MAC is
/// the `lladdr` member of its entry. The listings are those a build of
/// iproute2 6.1.0 and one of 6.10.0 printed. A read that fed both
/// listings to one process would run them as one plain listing run, and
/// a proxy listing the kernel answered in parts would be read once. The
/// read's third program is its run of keyed proxy lookups, whose options
/// are those of the listings and `-force`.
#[test]
fn a_neighbor_read_of_iproute2_6_1_0_and_6_10_0_is_one_json_array_from_each_of_two_processes() {
    let gateway = Ipv4Addr::new(10, 0, 1, 1);
    let (fixture, kernel, eni) = listed(LISTED[0], LISTED[1]);
    let (starts, runs) = (kernel.starts.borrow().len(), kernel.runs.borrow().len());
    let processes = kernel.processes.borrow().len();
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[gateway]),
        Ok(vec![(gateway, [0x0a, 0, 0, 0, 1, 1])])
    );
    assert_eq!(
        kernel.starts.borrow()[starts..],
        ["ip -4 -json -N -batch -"; 2]
    );
    assert_eq!(kernel.runs.borrow()[runs..], READ);
    assert_eq!(
        *kernel.lookup_starts.borrow(),
        ["ip -4 -json -N -force -batch -"]
    );
    assert_eq!(
        kernel.processes.borrow()[processes..],
        [runs, runs + 1],
        "each listing has a process of its own, the proxy listing's first"
    );
    assert!(kernel.solicits.borrow().is_empty());
}

/// A member holds its text whole. A protocol whose name spells a state, a
/// hardware address behind the word `lladdr`, or the word `proxy`, with an
/// ASCII space or one outside ASCII between its words, is one string of the
/// member `protocol`: the hop takes the MAC and the state of its entry's
/// own members. The names are made for the case: under `-N` the tool
/// prints a protocol as its number. The case rejects a reader that ends a
/// word at each ASCII space: such a reader takes the second name's
/// `lladdr` for the entry's own and gives the hop the MAC inside the name.
#[test]
fn a_name_that_spells_the_read_s_words_is_one_member_of_its_entry() {
    let names = [
        "REACHABLE",
        "x lladdr 02:00:00:00:00:99",
        "x\u{a0}lladdr\u{a0}02:00:00:00:00:99",
        "STALE REACHABLE",
        "proxy",
        "dev ens5",
    ];
    for name in names {
        let entries = table(&[reachable().protocol(name)]);
        assert_eq!(
            resolved(&json(&entries)),
            (Ok(vec![(HOP, MAC)]), 0),
            "{name:?}"
        );
        // An entry in the kernel's state zero stays unresolved under each name.
        let entries = table(&[Entry::at("10.0.1.9").lladdr(LLADDR).protocol(name)]);
        assert_eq!(
            resolved(&json(&entries)),
            (Err(EniError::NextHop(HOP)), 5),
            "{name:?}"
        );
    }
}

/// A member the read does not take leaves the entry as it is: the flags the
/// tool prints from 6.2.0 to 6.10.0 as members that hold `null`, the flag
/// `extern_valid` of a later release and a flag no release names, a member
/// a later release adds, one that nests the names of the entry's own
/// members ahead of them,
/// and a `dev` that names the device the listing was asked by.
#[test]
fn a_member_the_read_does_not_take_leaves_the_entry_its_mac_and_state() {
    let flagged = [
        "router",
        "managed",
        "extern_learn",
        "offload",
        "extern_valid",
        "future_flag",
    ]
    .into_iter()
    .fold(reachable(), Entry::flag);
    // What the writer of 6.2.0 to 6.10.0 prints for an entry with a flag and a protocol, by its
    // source: the address, the hardware address, each flag, the states, the protocol's number.
    assert_eq!(
        reachable().flag("router").protocol("4").line(),
        format!(
            "{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"router\":null,\
             \"state\":[\"REACHABLE\"],\"protocol\":\"4\"}}\n"
        )
    );
    let entries = [
        table(&[flagged.protocol("4")]),
        format!(
            "{{\"dst\":\"10.0.1.9\",\"dev\":\"ens6\",\"lladdr\":\"{LLADDR}\",\"state\":[\"PERMANENT\"]}}\n"
        ),
        format!(
            "{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"probes\":3,\"later\":{{\"a\":[true,null,-1.5e3]}},\"state\":[\"REACHABLE\"]}}\n"
        ),
        format!(
            "{{\"dst\":\"10.0.1.9\",\"later\":{{\"dst\":\"10.0.1.40\",\"lladdr\":\"0a:00:00:00:01:40\",\"state\":[\"NOARP\"],\"proxy\":null}},\"lladdr\":\"{LLADDR}\",\"state\":[\"REACHABLE\"]}}\n"
        ),
        // An unread member nests to the form's bound, seven containers.
        format!(
            "{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"state\":[\"REACHABLE\"],\"later\":[[[[[7]]]]]}}\n"
        ),
    ];
    for entries in entries {
        assert_eq!(
            resolved(&json(&entries)),
            (Ok(vec![(HOP, MAC)]), 0),
            "{entries}"
        );
    }
}

/// An entry's state is the one word of its `state` member, and the kernel's
/// state zero where the entry holds no such member. A member with no word,
/// with two, with the word `NONE`, which the tool never prints, or
/// with a word the read does not know refuses the hop as `Neighbor`, and
/// so does the member `proxy`, whatever it holds and in either listing.
#[test]
fn a_state_is_one_known_word_or_no_member_and_a_proxy_member_refuses() {
    let states = [
        "[]",
        "[\"NONE\"]",
        "[\"REACHABLE\",\"STALE\"]",
        "[\"NOARP\"]",
        "[\"reachable\"]",
        "[\"\"]",
    ];
    for state in states {
        let entry =
            format!("[{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"state\":{state}}}]\n");
        assert_eq!(
            resolved(&entry),
            (Err(EniError::Neighbor(HOP)), 0),
            "{state}"
        );
    }
    for proxy in ["null", "true", "false", "\"no\"", "0"] {
        let flagged = format!(
            "[{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"proxy\":{proxy},\"state\":[\"REACHABLE\"]}}]\n"
        );
        assert_eq!(
            resolved(&flagged),
            (Err(EniError::Neighbor(HOP)), 0),
            "{proxy}"
        );
        let alone = format!("[{{\"dst\":\"10.0.1.9\",\"proxy\":{proxy}}}]\n");
        let (fixture, kernel, eni) = listed(&alone, &json(&table(&[reachable()])));
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Neighbor(HOP)),
            "{proxy}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{proxy}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{proxy}");
        assert!(kernel.lookups.borrow().is_empty(), "{proxy}");
    }
}

/// An entry outside its row of the form refuses the whole read with
/// `neighbors`, ahead of every hop's judgment and with nothing flushed or
/// solicited:
/// in either listing, for an address no peer routes through as for the
/// hop's own, and behind an entry that refuses the hop by itself, in the
/// same listing or in the one read ahead of it. An entry that names
/// another device stands outside the ordinary listing alone: in the proxy
/// listing it is an entry of that device, which the read passes over. The
/// first listing is the
/// control: the same read with every entry inside its row resolves the
/// hop.
#[test]
fn an_entry_outside_its_row_refuses_the_read() {
    let own = format!("{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"state\":[\"REACHABLE\"]}}");
    // An entry of an address no peer routes through, inside its row: its hardware address is a
    // string and its state an array of one, and the read judges neither.
    let other = "{\"dst\":\"10.0.1.40\",\"lladdr\":\"x\",\"state\":[\"GONE\"]}";
    assert_eq!(
        resolved(&format!("[{other},{own}]\n")),
        (Ok(vec![(HOP, MAC)]), 0),
        "the control"
    );
    let outside = [
        ("an element that is no object", "7".to_owned()),
        ("an element that is a string", "\"10.0.1.9\"".to_owned()),
        ("an element that is an array", format!("[{own}]")),
        ("no dst", own.replace("\"dst\"", "\"other\"")),
        (
            "a dst that is a number",
            own.replace("\"10.0.1.9\"", "167772425"),
        ),
        ("a dst that is null", own.replace("\"10.0.1.9\"", "null")),
        ("a dst with a letter", own.replace("10.0.1.9", "10.0.1.x")),
        (
            "a dst with a prefix length",
            own.replace("10.0.1.9", "10.0.1.9/32"),
        ),
        ("a dst behind a space", own.replace("10.0.1.9", " 10.0.1.9")),
        ("an IPv6 dst", own.replace("10.0.1.9", "fe80::1")),
        (
            "a lladdr that is a number",
            own.replace(&format!("\"{LLADDR}\""), "7"),
        ),
        (
            "a lladdr that is null",
            own.replace(&format!("\"{LLADDR}\""), "null"),
        ),
        (
            "a state that is a string",
            own.replace("[\"REACHABLE\"]", "\"REACHABLE\""),
        ),
        (
            "a state that is null",
            own.replace("[\"REACHABLE\"]", "null"),
        ),
        (
            "a state that holds a number",
            own.replace("[\"REACHABLE\"]", "[2]"),
        ),
        (
            "a state that holds an array",
            own.replace("[\"REACHABLE\"]", "[[\"REACHABLE\"]]"),
        ),
        (
            "a state that is an object",
            own.replace("[\"REACHABLE\"]", "{\"REACHABLE\":null}"),
        ),
        (
            "a protocol that is a number",
            own.replace('}', ",\"protocol\":4}"),
        ),
        (
            "a protocol that is null",
            own.replace('}', ",\"protocol\":null}"),
        ),
        ("a dev that is a number", own.replace('}', ",\"dev\":6}")),
    ];
    // A `dev` of another name than the one asked by stands outside the ordinary listing, which
    // the tool was asked by a device, and inside the proxy listing, which it was asked by none.
    let foreign = [
        (
            "a dev of another name",
            own.replace('}', ",\"dev\":\"ens5\"}"),
        ),
        (
            "a dev of the name behind a space",
            own.replace('}', ",\"dev\":\"ens6 \"}"),
        ),
    ];
    // An entry that refuses the hop by itself as `Neighbor`: one in a state the read resolves
    // nothing from, and a proxy entry.
    let noarp = own.replace("REACHABLE", "NOARP");
    let proxy = "{\"dst\":\"10.0.1.9\",\"proxy\":null}";
    // An entry of the hop that a read with every entry inside its row flushes.
    let stale = own.replace("REACHABLE", "STALE");
    let refuses = |what: &str, proxies: &str, entries: &str| {
        let (fixture, kernel, eni) = listed(proxies, entries);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Unverifiable("neighbors")),
            "{what}: {proxies:?} {entries:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{what}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{what}");
    };
    // The same entry as one of the proxy listing, which holds `proxy` where it is an object.
    let marked = |entry: &str| entry.replacen('{', "{\"proxy\":null,", 1);
    for (what, entry) in outside.iter().chain(&foreign) {
        // The same entry under an address no peer routes through, where it holds an address.
        let moved = entry.replace("10.0.1.9", "10.0.1.40");
        // The entry stands as the hop's own, as another address's behind an entry that refuses
        // the hop or behind one the read would flush, and behind a proxy entry of the hop in
        // the listing read ahead of its own.
        refuses(what, "[]\n", &format!("[{entry}]\n"));
        refuses(what, "[]\n", &format!("[{noarp},{moved}]\n"));
        refuses(what, "[]\n", &format!("[{stale},{moved}]\n"));
        refuses(what, &format!("[{proxy}]\n"), &format!("[{moved}]\n"));
    }
    // In the proxy listing, as the hop's own and as another address's, beside the hop's own
    // entry in the ordinary one.
    for (what, entry) in &outside {
        let moved = entry.replace("10.0.1.9", "10.0.1.40");
        for entry in [entry, &moved] {
            let proxies = format!("[{}]\n", marked(entry));
            refuses(what, &proxies, &format!("[{own}]\n"));
        }
    }
    for (what, entry) in &foreign {
        let (fixture, kernel, eni) =
            listed(&format!("[{}]\n", marked(entry)), &format!("[{own}]\n"));
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Ok(vec![(HOP, MAC)]),
            "{what}"
        );
    }
    // The controls of the entries that refuse the hop or have it flushed: with every entry
    // inside its row each refuses its hop by name, and the stale one is flushed.
    let (by_state, _) = resolved(&format!("[{noarp},{other}]\n"));
    assert_eq!(by_state, Err(EniError::Neighbor(HOP)));
    let (fixture, kernel, eni) = listed("[]\n", &format!("[{stale},{other}]\n"));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Err(EniError::NextHop(HOP))
    );
    let flush = "ip -4 neigh flush to 10.0.1.9 dev ens6";
    assert!(kernel.runs.borrow().iter().any(|run| run == flush));
    let (fixture, kernel, eni) = listed(&format!("[{proxy}]\n"), &format!("[{other}]\n"));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Err(EniError::Neighbor(HOP))
    );
    assert!(kernel.lookups.borrow().is_empty());
}

/// An output outside the closed form refuses the read with `neighbors` and
/// nothing flushed or solicited: no output of either listing, another
/// count of arrays than one in either, text
/// between or behind them, a member name twice, a raw control byte, a
/// container past the form's bound of seven, each of the three in either
/// listing, and the words the tool prints
/// without `-json`. Each fault of the ordinary listing stands beside a
/// proxy listing inside the form, so that listing's own read refuses it;
/// its two arrays hold the hop's reachable entry in the first, which a
/// read of the first array alone would resolve the hop from.
#[test]
fn an_output_outside_the_form_refuses_the_read() {
    let own = format!("{{\"dst\":\"10.0.1.9\",\"lladdr\":\"{LLADDR}\",\"state\":[\"REACHABLE\"]}}");
    // An entry of the proxy listing, of an address no peer routes through.
    let proxy = "{\"dst\":\"10.0.1.40\",\"proxy\":null}";
    let outside = [
        (
            "no output of the proxy listing",
            String::new(),
            format!("[{own}]\n"),
        ),
        (
            "no output of the ordinary listing",
            "[]\n".to_owned(),
            String::new(),
        ),
        (
            "two arrays in the proxy listing",
            "[]\n[]\n".to_owned(),
            format!("[{own}]\n"),
        ),
        (
            "two arrays in the ordinary listing",
            "[]\n".to_owned(),
            format!("[{own}]\n[]\n"),
        ),
        (
            "no newline behind the last array",
            "[]\n".to_owned(),
            format!("[{own}]"),
        ),
        (
            "two newlines between the arrays",
            "[]\n\n".to_owned(),
            format!("[{own}]\n"),
        ),
        (
            "a space behind an array",
            "[] \n".to_owned(),
            format!("[{own}]\n"),
        ),
        (
            "an object for an array",
            "{}\n".to_owned(),
            format!("[{own}]\n"),
        ),
        (
            "a member name twice",
            "[]\n".to_owned(),
            format!("[{}]\n", own.replace('}', ",\"dst\":\"10.0.1.9\"}")),
        ),
        (
            "a raw tab in a string",
            "[]\n".to_owned(),
            format!("[{}]\n", own.replace('}', ",\"protocol\":\"a\tb\"}")),
        ),
        (
            "an eighth container",
            "[]\n".to_owned(),
            format!("[{}]\n", own.replace('}', ",\"later\":[[[[[[7]]]]]]}")),
        ),
        (
            "a member name twice in the proxy listing",
            format!("[{}]\n", proxy.replace('}', ",\"proxy\":null}")),
            format!("[{own}]\n"),
        ),
        (
            "a raw tab in a string of the proxy listing",
            format!("[{}]\n", proxy.replace('}', ",\"dev\":\"a\tb\"}")),
            format!("[{own}]\n"),
        ),
        (
            "an eighth container in the proxy listing",
            format!("[{}]\n", proxy.replace('}', ",\"later\":[[[[[[7]]]]]]}")),
            format!("[{own}]\n"),
        ),
        (
            "printed words",
            "[]\n".to_owned(),
            format!("10.0.1.9 lladdr {LLADDR} REACHABLE \n"),
        ),
    ];
    for (what, proxies, entries) in outside {
        let (fixture, kernel, eni) = listed(&proxies, &entries);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Unverifiable("neighbors")),
            "{what}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{what}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{what}");
    }
    // The control of the proxy listing's three: the same entry inside the form is one of an
    // address no peer routes through, and the hop resolves.
    let (fixture, kernel, eni) = listed(&format!("[{proxy}]\n"), &format!("[{own}]\n"));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Ok(vec![(HOP, MAC)])
    );
}

/// A read behind a solicitation carries its refusal out of the resolution
/// as the first read does. The first read lists nothing of the hop, which
/// the resolution solicits once, and the read behind the solicitation
/// prints an output outside the form, an entry outside its row under an
/// address no peer routes through, or an entry of the hop the read
/// refuses.
#[test]
fn a_read_behind_a_solicitation_refuses_as_the_first_read_does() {
    let unreadable = EniError::Unverifiable("neighbors");
    let later = [
        (
            format!("10.0.1.9 lladdr {LLADDR} REACHABLE \n"),
            unreadable.clone(),
        ),
        (
            "[{\"dst\":\"10.0.1.40\",\"lladdr\":7}]\n".to_owned(),
            unreadable,
        ),
        (
            json(&table(&[reachable().state("STALE")])),
            EniError::Neighbor(HOP),
        ),
    ];
    for (entries, refusal) in later {
        let fixture = Fixture::new(512);
        fs::write(fixture.root.join("neigh/ens6"), "").unwrap();
        let kernel = fake_routes4::kernel(&fixture.host);
        let once = VecDeque::from([Some("[]\n".to_owned())]);
        kernel.queued.borrow_mut().insert(READ[1].to_owned(), once);
        let scripted = Some(entries.clone());
        (kernel.outputs.borrow_mut()).insert(READ[1].to_owned(), scripted);
        let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(refusal),
            "{entries}"
        );
        assert_eq!(
            *kernel.solicits.borrow(),
            ["10.0.1.9 dev ens6"],
            "{entries}"
        );
        assert_eq!(
            kernel.runs.borrow()[runs..],
            [READ, READ].concat(),
            "{entries}"
        );
    }
}

/// Every entry of the proxy listing holds the member `proxy`. An entry
/// without it shows an output that is not the listing asked for, and
/// refuses the whole read with `neighbors` ahead of every hop's judgment:
/// as the hop's own reachable entry beside an empty ordinary listing,
/// under an address no peer routes through, and behind a proxy entry that
/// refuses the hop by itself. The control is the same entry with the
/// member, which refuses its hop as `Neighbor`.
#[test]
fn an_entry_of_the_proxy_listing_without_the_proxy_member_refuses_the_read() {
    let unmarked = table(&[reachable()]);
    let unmarked = unmarked.trim_end();
    let marked = table(&[reachable().flag("proxy")]);
    let marked = marked.trim_end();
    let elsewhere = unmarked.replace("10.0.1.9", "10.0.1.40");
    let places = [
        (format!("[{unmarked}]\n"), "[]\n".to_owned()),
        (format!("[{elsewhere}]\n"), format!("[{unmarked}]\n")),
        (format!("[{marked},{elsewhere}]\n"), "[]\n".to_owned()),
    ];
    for (proxies, entries) in places {
        let (fixture, kernel, eni) = listed(&proxies, &entries);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Unverifiable("neighbors")),
            "{proxies:?} {entries:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{proxies:?}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{proxies:?}");
    }
    let (fixture, kernel, eni) = listed(&format!("[{marked}]\n"), "[]\n");
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Err(EniError::Neighbor(HOP))
    );
    assert!(kernel.lookups.borrow().is_empty());
}

/// A proxy entry refuses its hop whether or not the hop already holds a
/// MAC: a hop that the first read of a resolution resolved is refused by
/// the proxy entry a later read lists for it, in the proxy listing and,
/// with the member on the hop's own entry, in the ordinary one. The later
/// read runs for the second hop, which the resolution solicits. An entry
/// of the proxy listing refuses ahead of that read's lookup, so the first
/// read's run of lookups is the one made; the member on the ordinary
/// entry refuses behind the later read's lookup, the second run.
#[test]
fn a_proxy_entry_refuses_a_hop_that_an_earlier_read_resolved() {
    let own = table(&[reachable()]);
    let gateway = Ipv4Addr::new(10, 0, 1, 1);
    // One listing's command line, what the first read prints for it and what each read behind
    // it prints. The other listing comes from the fixture's tables.
    let scripts = [
        (
            READ[0],
            "[]\n".to_owned(),
            json(&table(&[Entry::at("10.0.1.9").flag("proxy")])),
        ),
        (
            READ[1],
            json(&own),
            json(&table(&[reachable().flag("proxy")])),
        ),
    ];
    for (line, first, later) in scripts {
        let fixture = Fixture::new(512);
        fs::write(fixture.root.join("neigh/ens6"), &own).unwrap();
        let kernel = fake_routes4::kernel(&fixture.host);
        let once = VecDeque::from([Some(first)]);
        kernel.queued.borrow_mut().insert(line.to_owned(), once);
        (kernel.outputs.borrow_mut()).insert(line.to_owned(), Some(later));
        let eni = fixture.host.resolve_eni(&FakeMetadata::new(), ENI).unwrap();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP, gateway]),
            Err(EniError::Neighbor(HOP)),
            "{line}"
        );
        assert_eq!(*kernel.solicits.borrow(), ["10.0.1.1 dev ens6"], "{line}");
        let lookups = if line == READ[0] { 1 } else { 2 };
        assert_eq!(kernel.lookups.borrow().len(), lookups, "{line}");
    }
}

/// An address stands once in each listing of a read. Two entries of one
/// address in one array refuse the whole read with `neighbors`, ahead of
/// any hop's judgment and with nothing flushed or solicited: two reachable
/// entries with different MACs and a reachable entry beside a `NOARP` one
/// or beside one with the member `proxy`,
/// each in both orders, the same entry twice, an address no peer routes
/// through twice, and a proxy entry twice in the proxy listing. The two
/// listings are held apart: a proxy entry and an ordinary entry of one
/// address still refuse that hop as `Neighbor`, and two addresses in one
/// listing resolve the hop.
#[test]
fn an_address_twice_in_one_listing_refuses_the_read() {
    let own = table(&[reachable()]);
    let other = table(&[reachable().lladdr("0a:00:00:00:01:0a")]);
    let noarp = table(&[Entry::at("10.0.1.9").lladdr(LLADDR).state("NOARP")]);
    let proxied = table(&[Entry::at("10.0.1.9").flag("proxy")]);
    let elsewhere = own.replace("10.0.1.9", "10.0.1.40");
    let pair = |first: &str, second: &str| json(&format!("{first}{second}"));
    let twice = [
        ("[]\n".to_owned(), pair(&own, &other)),
        ("[]\n".to_owned(), pair(&other, &own)),
        ("[]\n".to_owned(), pair(&own, &noarp)),
        ("[]\n".to_owned(), pair(&noarp, &own)),
        ("[]\n".to_owned(), pair(&own, &proxied)),
        ("[]\n".to_owned(), pair(&proxied, &own)),
        ("[]\n".to_owned(), pair(&own, &own)),
        ("[]\n".to_owned(), pair(&elsewhere, &elsewhere)),
        (pair(&proxied, &proxied), json(&own)),
    ];
    for (proxies, entries) in twice {
        let (fixture, kernel, eni) = listed(&proxies, &entries);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Unverifiable("neighbors")),
            "{proxies:?} {entries:?}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{entries:?}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{entries:?}");
    }
    let (fixture, kernel, eni) = listed(&json(&proxied), &json(&own));
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Err(EniError::Neighbor(HOP))
    );
    assert!(kernel.lookups.borrow().is_empty());
    assert_eq!(resolved(&pair(&own, &elsewhere)), (Ok(vec![(HOP, MAC)]), 0));
}

/// The proxy listing holds the proxy entries of every device and of none,
/// each of a device with the member `dev`. An entry of no device and one
/// of the ENI's device each refuse the hop beside its reachable entry,
/// alone and beside an entry of another device, with nothing flushed or
/// solicited. An entry of another device, one whose name only opens with
/// the ENI's among them, leaves the hop its MAC. One address under two
/// devices is no address twice, and one address twice under one device
/// refuses the read.
#[test]
fn a_proxy_entry_refuses_its_hop_where_it_names_the_eni_s_device_or_none() {
    let own = json(&table(&[reachable()]));
    let unbound = table(&[Entry::at("10.0.1.9").flag("proxy")]);
    let of = |device: &str| of_device(unbound.trim_end(), device);
    assert_eq!(
        of("ens6"),
        "{\"dst\":\"10.0.1.9\",\"dev\":\"ens6\",\"proxy\":null}\n"
    );
    let refusing = [
        unbound.clone(),
        of("ens6"),
        of("ens7") + &unbound,
        of("ens6") + &of("ens7"),
        unbound.clone() + &of("ens6"),
    ];
    for proxies in refusing {
        let (fixture, kernel, eni) = listed(&json(&proxies), &own);
        let runs = kernel.runs.borrow().len();
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Err(EniError::Neighbor(HOP)),
            "{proxies}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{proxies}");
        assert_eq!(kernel.runs.borrow()[runs..], READ, "{proxies}");
        assert!(kernel.lookups.borrow().is_empty(), "{proxies}");
    }
    for proxies in [String::new(), of("ens7"), of("ens60") + &of("ens7")] {
        let (fixture, kernel, eni) = listed(&json(&proxies), &own);
        assert_eq!(
            fixture.host.next_hops(&kernel, &eni, &[HOP]),
            Ok(vec![(HOP, MAC)]),
            "{proxies}"
        );
        assert!(kernel.solicits.borrow().is_empty(), "{proxies}");
    }
    let (fixture, kernel, eni) = listed(&json(&(of("ens7") + &of("ens7"))), &own);
    assert_eq!(
        fixture.host.next_hops(&kernel, &eni, &[HOP]),
        Err(EniError::Unverifiable("neighbors"))
    );
}
