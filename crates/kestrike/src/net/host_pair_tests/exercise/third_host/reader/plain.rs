//! The plain cases of the reader: its words, the counting layer over the kernel's socket, the ledger's
//! rules on what is told and what is counted, and the reader's lines over the module's simulated owner
//! behind sockets on the loopback address. Each case states the wrong reading that it fails.

use std::cell::Cell;
use std::collections::VecDeque;
use std::net::UdpSocket;

use super::super::loopback::{Relay, Relayed, client_of, owned, tagged, tags, who};
use super::super::plain::{filled, stored, words};
use super::super::udp::{ELSEWHERE, LOOPBACK, at, consecutive};
use super::*;
use crate::net::{Payload, PeerId};

/// The boot clock's nanoseconds at the pump's origin, as the cases' lines count from it.
const ORIGIN_NS: u64 = 5_000_000_000;

/// The limit of a read in the cases over the simulated owner, in simulated microseconds.
const SIM_LIMIT_US: u64 = 200_000;

/// The simulated owner's address as the ledger's own cases state it.
fn stated_owner() -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 5), OWNER_PORT)
}

/// The reader's words over a table that holds each of them.
const TABLE: [(&str, &str); 8] = [
    ("KESTRIKE_LISTEN", "10.0.0.9:7300"),
    ("KESTRIKE_PEER", "10.0.0.5"),
    ("KESTRIKE_EXERCISE_KEYS", "3"),
    ("KESTRIKE_EXERCISE_BYTES", "20000"),
    ("KESTRIKE_EXERCISE_GENERATION", "7"),
    (
        "KESTRIKE_READER_BESIDE",
        "10.0.0.9:7308, 10.0.0.9:7292,10.0.0.8:7300",
    ),
    ("KESTRIKE_READER_ASK_MS", "250"),
    ("KESTRIKE_READER_SECONDS", "90"),
];

/// What [`Words::of`] gives for [`TABLE`] with the word `name` at `value`, or unset for `None`.
fn with(name: &str, value: Option<&str>) -> Result<Words, String> {
    let mut table: Vec<(&str, &str)> = TABLE.into_iter().filter(|row| row.0 != name).collect();
    table.extend(value.map(|value| (name, value)));
    Words::of(&words(&table))
}

/// The reader's words name its own address and base port, the owner, the keys from 0, the limit of a
/// read in milliseconds, the stated time in seconds and the clients beside it, which stand eight ports
/// from it on its address or at another address. Each word that is unset or does not read is refused
/// by its name, and the keys as the check's are: a reader that took a first key other than 0, a limit of
/// 0 or above one second, or a time above a day would ask otherwise than its text says.
#[test]
fn the_reader_s_words_name_its_owner_its_keys_its_limits_and_the_clients_beside_it() {
    let read = Words {
        listen: "10.0.0.9:7300".parse().unwrap(),
        owner: Ipv4Addr::new(10, 0, 0, 5),
        load: load_of(0, 3),
        limit_us: 250_000,
        run_us: 90_000_000,
    };
    assert_eq!(Words::of(&words(&TABLE)), Ok(read));
    assert_eq!(with("KESTRIKE_READER_BESIDE", Some("")), Ok(read));
    let most = Words {
        limit_us: 1_000_000,
        run_us: 86_400_000_000,
        ..read
    };
    let greatest = [
        ("KESTRIKE_READER_ASK_MS", "1000"),
        ("KESTRIKE_READER_SECONDS", "86400"),
    ];
    let table: Vec<_> = TABLE.into_iter().chain(greatest).rev().collect();
    assert_eq!(Words::of(&words(&table)), Ok(most));
    let refusals = [
        ("KESTRIKE_LISTEN", None, "KESTRIKE_LISTEN is not set"),
        ("KESTRIKE_PEER", None, "KESTRIKE_PEER is not set"),
        (
            "KESTRIKE_PEER",
            Some("owner"),
            "KESTRIKE_PEER=owner is no IPv4 address",
        ),
        (
            "KESTRIKE_EXERCISE_FIRST_KEY",
            Some("1"),
            "KESTRIKE_EXERCISE_FIRST_KEY=1 is not 0: `check` reads the keys from 0",
        ),
        (
            "KESTRIKE_READER_ASK_MS",
            None,
            "KESTRIKE_READER_ASK_MS is not set",
        ),
        (
            "KESTRIKE_READER_ASK_MS",
            Some("0"),
            "KESTRIKE_READER_ASK_MS=0 is no whole number from 1 to 1000",
        ),
        (
            "KESTRIKE_READER_ASK_MS",
            Some("1001"),
            "KESTRIKE_READER_ASK_MS=1001 is no whole number from 1 to 1000",
        ),
        (
            "KESTRIKE_READER_SECONDS",
            Some("86401"),
            "KESTRIKE_READER_SECONDS=86401 is no whole number from 1 to 86400",
        ),
        (
            "KESTRIKE_READER_SECONDS",
            Some("a minute"),
            "KESTRIKE_READER_SECONDS=a minute is no whole number from 1 to 86400",
        ),
        (
            "KESTRIKE_READER_BESIDE",
            None,
            "KESTRIKE_READER_BESIDE is not set",
        ),
        (
            "KESTRIKE_READER_BESIDE",
            Some("10.0.0.9"),
            "KESTRIKE_READER_BESIDE holds 10.0.0.9, which is no IPV4:PORT",
        ),
        (
            "KESTRIKE_LISTEN",
            Some("10.0.0.9:65529"),
            "KESTRIKE_LISTEN=10.0.0.9:65529: its 8 ports pass 65535",
        ),
    ];
    for (name, value, line) in refusals {
        assert_eq!(with(name, value), Err(line.to_owned()), "{name}={value:?}");
    }
    assert!(with("KESTRIKE_LISTEN", Some("10.0.0.9:65528")).is_ok());
}

/// The rule on two clients at one address whose ports lie too near. A client beside the reader at the
/// reader's own address ends the reader's words, and with them the case ahead of its socket and its
/// first datagram, where its base port stands one to seven ports from the reader's on either side or
/// on it; eight ports away on either side it does not, and neither does a client at another address at
/// any port. A rule that compared the two base ports for equality alone would admit the fourteen
/// neighbours, whose eight ports overlap the reader's.
#[test]
fn a_client_beside_the_reader_fewer_than_eight_ports_from_it_ends_the_reader_ahead_of_its_socket() {
    let listen: SocketAddrV4 = "10.0.0.9:7300".parse().unwrap();
    for away in -9i32..=9 {
        let port = (7300 + away) as u16;
        let near = format!("10.0.0.9:{port}");
        let line = format!(
            "the reader at 10.0.0.9:7300 and the client at {near} stand fewer than 8 ports apart"
        );
        let expected = match away.abs() < 8 {
            true => Err(line),
            false => Ok(()),
        };
        assert_eq!(apart(listen, &near), expected, "{away} ports away");
        assert_eq!(apart(listen, &format!("10.0.0.8:{port}")), Ok(()));
        // The list is held whole: a near client behind a far one is refused as well.
        let behind = format!("10.0.0.9:7400,{near}");
        assert_eq!(apart(listen, &behind), expected, "{away} ports away");
        let refused = with("KESTRIKE_READER_BESIDE", Some(&near)).map(|_| ());
        assert_eq!(refused, expected, "{away} ports away");
    }
}

/// A header's length of bytes that open a frame of `kind`.
fn header_of(kind: Kind) -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[..8].copy_from_slice(&crate::net::frame::MAGIC);
    header[KIND_AT] = kind as u8;
    header
}

/// One datagram to the asked owner: `header` and then `body`.
fn framed<'b>(header: &'b [u8; HEADER_LEN], body: &'b [u8]) -> Outgoing<'b, 'static> {
    Outgoing {
        peer: PeerId(0),
        header,
        payload: [Payload::Inline(body), Payload::EMPTY],
    }
}

/// The counting layer over the kernel's socket counts the kernel's answer to each datagram. A datagram
/// the kernel took counts as taken, a HELLO among the bootstrap frames and a GET not. In a batch of
/// three whose second datagram is too long for any path, the socket's own answer is the length of the
/// taken prefix, which names no refusal; the layer hands the socket one datagram a call and counts the
/// second as turned down with the kernel's error number, as a run of one. A send toward the limited
/// broadcast address, which the kernel turns down on a socket that was not given the right to
/// broadcast, lengthens the run, and the next taken datagram ends it and leaves the count. A port
/// that has closed is told to this socket by nothing: each datagram toward it is taken, and no send is
/// turned down. A datagram from one of the owner's ports counts as heard, a CHALLENGE among the frames
/// of a handshake, and one from another source counts as neither. A layer that took the socket's
/// answer to a batch for the answer to each datagram would count no send turned down in the batch.
#[test]
fn the_counting_layer_counts_what_the_kernel_took_turned_down_and_handed_on() {
    let flows = FLOWS as u16;
    let pool = crate::net::packet::test_pool(32, 8).unwrap();
    let ports = consecutive(LOOPBACK, flows);
    let closed = at(&UdpSocket::bind((ELSEWHERE, 0)).unwrap());
    let broadcast = SocketAddrV4::new(Ipv4Addr::BROADCAST, at(&ports[0]).port());
    let (udp, client) = client_of(&[at(&ports[0]), broadcast, closed]);
    let mut counted = Counted::over(udp);
    let (hello, get) = (header_of(Kind::Hello), header_of(Kind::Get));
    let long = vec![1u8; 66_000];
    let both = [framed(&hello, &[]), framed(&get, &[])];
    assert_eq!(counted.send(&both), Ok(2));
    let taken = Sends {
        taken: 2,
        bootstraps: 1,
        ..Sends::default()
    };
    assert_eq!(counted.sends, taken);
    let three = [framed(&hello, &[]), framed(&get, &long), framed(&get, &[])];
    assert_eq!(
        counted.under.send(&three),
        Ok(1),
        "the socket's own answer names no refusal"
    );
    assert_eq!(counted.sends, taken);
    assert_eq!(counted.send(&three), Ok(1));
    let too_long = Sends {
        taken: 3,
        bootstraps: 2,
        turned_down: 1,
        run: 1,
        code: Some(libc::EMSGSIZE),
        ..Sends::default()
    };
    assert_eq!(counted.sends, too_long);
    counted.under.ask(1);
    let refused = counted.send(&both[..1]);
    let Err(DatagramError::Failed { code: Some(code) }) = refused else {
        panic!("the kernel turns a broadcast down: {refused:?}");
    };
    assert_eq!(counted.send(&both[1..]), refused);
    let turned = Sends {
        turned_down: 3,
        run: 3,
        code: Some(code),
        ..too_long
    };
    assert_eq!(counted.sends, turned);
    assert_eq!(counted.send(&[]), Ok(0));
    assert_eq!(
        counted.sends, turned,
        "a call with no datagram counts nothing"
    );
    counted.under.ask(2);
    for _ in 0..3 {
        assert_eq!(
            counted.send(&both[..1]),
            Ok(1),
            "a closed port takes the send"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let closed = Sends {
        taken: 6,
        bootstraps: 5,
        run: 0,
        ..turned
    };
    assert_eq!(counted.sends, closed);
    counted.under.ask(0);
    let stranger = UdpSocket::bind((LOOPBACK, 0)).unwrap();
    let challenge = header_of(Kind::Challenge);
    ports[3].send_to(&challenge, client).unwrap();
    stranger.send_to(&challenge, client).unwrap();
    ports[7].send_to(b"from the owner", client).unwrap();
    ports[1].send_to(&header_of(Kind::Data), client).unwrap();
    let mut into: [Option<PacketLease<'_>>; 8] = std::array::from_fn(|_| None);
    let mut meta = [Received::default(); 8];
    assert_eq!(counted.receive(&pool, &mut into, &mut meta), Ok(3));
    let heard = Sends {
        heard: 3,
        hands: 1,
        ..closed
    };
    assert_eq!(counted.sends, heard);
}

/// Each tenure that answered stands in a `READER` line of its own, in the order of its first answer,
/// with the count of its answers by kind and the kind, the start and the end of the last of them. A
/// handshake that was answered with no read behind it is an answer of its own kind with its own time,
/// under its session's tenure; one whose tenure is not known stands in a line of its own that says
/// `unknown`. A later tenure's answer is the last answer of all: the silent time begins at its end. A
/// ledger that kept one line for every answer would state the first tenure for the two others, and one
/// that told no handshake would leave the last two answers untold.
#[test]
fn each_tenure_that_answered_has_its_line_with_its_last_answer_a_handshake_alone_among_them() {
    let mut ledger = Ledger::new(100);
    let first = Some((1, 2));
    ledger.answered(Gave::Handshake, first, (100, 700));
    ledger.answered(Gave::Hit, first, (700, 1_500));
    ledger.answered(
        Gave::Refused(Status::StoragePressure),
        first,
        (1_500, 1_900),
    );
    ledger.answered(Gave::Refused(Status::Closed), first, (1_900, 2_000));
    ledger.answered(Gave::Refused(Status::Closed), first, (2_000, 2_100));
    ledger.answered(Gave::Miss, first, (2_100, 2_500));
    ledger.read_in_vain((2_500, 202_500));
    // A later child of the owner answers an opening, and no read behind it.
    ledger.answered(Gave::Handshake, Some((1, 3)), (230_000, 231_000));
    ledger.read_in_vain((231_000, 431_000));
    // A session that stated no tenure answers an opening.
    ledger.answered(Gave::Handshake, None, (500_000, 501_200));
    ledger.ended_us = 600_000;
    let owner = stated_owner();
    let (readers, silent) = ledger.stated(owner, ORIGIN_NS);
    let line = |tenure: &str, counts: [u64; 4], refused_by: &[&str], last: (&str, u64, u64)| {
        json!({
            "owner": owner.to_string(),
            "tenure": tenure,
            "answers": counts.iter().sum::<u64>(),
            "hit": counts[0], "miss": counts[1], "refused": counts[2], "handshake": counts[3],
            "refused_by": refused_by,
            "last": { "kind": last.0, "start_boot_ns": last.1, "end_boot_ns": last.2 },
        })
    };
    let told = [
        line(
            "1.2",
            [1, 1, 3, 1],
            &["StoragePressure", "Closed"],
            ("miss", 5_002_100_000, 5_002_500_000),
        ),
        line(
            "1.3",
            [0, 0, 0, 1],
            &[],
            ("handshake", 5_230_000_000, 5_231_000_000),
        ),
        line(
            "unknown",
            [0, 0, 0, 1],
            &[],
            ("handshake", 5_500_000_000, 5_501_200_000),
        ),
    ];
    assert_eq!(readers, told);
    assert_eq!(
        ledger.last_tenure(),
        None,
        "the last answer's tenure is not known"
    );
    assert_eq!(silent["since_boot_ns"], json!(5_501_200_000u64));
    assert_eq!(
        (&silent["reads"], &silent["answered"]),
        (&json!(0), &json!(true))
    );
    // Ahead of the last answer the one read in vain stood in the silent time, and its tenure was known.
    let mut ahead = Ledger::new(100);
    ahead.answered(Gave::Handshake, first, (100, 700));
    ahead.answered(Gave::Handshake, Some((1, 3)), (230_000, 231_000));
    ahead.read_in_vain((231_000, 431_000));
    ahead.ended_us = 431_000;
    let (_, silent) = ahead.stated(owner, ORIGIN_NS);
    assert_eq!(ahead.last_tenure(), Some((1, 3)));
    let counts = (
        &silent["since_boot_ns"],
        &silent["reads"],
        &silent["last_end_boot_ns"],
    );
    assert_eq!(
        counts,
        (
            &json!(5_231_000_000u64),
            &json!(1),
            &json!(5_431_000_000u64)
        )
    );
}

/// A ledger whose last answer ended at `since_us`, with an opening in vain that began at each of
/// `starts`, each 25 ms long, and whose reader ended at `ended_us`.
fn opened_at(since_us: u64, starts: impl Iterator<Item = u64>, ended_us: u64) -> Ledger {
    let mut ledger = Ledger::new(0);
    ledger.answered(
        Gave::Hit,
        Some((1, 2)),
        (since_us.saturating_sub(300), since_us),
    );
    for start_us in starts {
        ledger.opened_in_vain((start_us, start_us + 25_000), true);
    }
    ledger.ended_us = ended_us;
    ledger
}

/// The rule on a reader that asks too seldom. Over a counted time of ten seconds, a hundred openings
/// are ten a second and the reader ends well; ninety-nine are fewer, and it ends by the name of its
/// density with the count and the time. The time is counted whole from the last answer: eighty
/// openings in the last eight seconds of ten are too few, though they are ten a second where they
/// stand. A counted time shorter than two seconds is held to no count, and one of two seconds is held
/// to twenty. A reader that judged no density would end each of these well.
#[test]
fn a_reader_that_opens_fewer_than_ten_times_a_second_over_its_counted_time_ends_by_that_name() {
    let second = 1_000_000;
    let every = |us: u64, count: u64| (0..count).map(move |n| n * us);
    assert_eq!(
        opened_at(0, every(100_000, 100), 10 * second).closed(),
        Ok(())
    );
    let seldom = opened_at(0, every(100_000, 99), 10 * second);
    let line = "reader:density: 99 openings began in the 10000000 microseconds of the counted time, \
                fewer than 10 a second";
    assert_eq!(seldom.closed(), Err(line.to_owned()));
    let late = opened_at(0, every(100_000, 80).map(|us| us + 2 * second), 10 * second);
    assert!(
        late.closed()
            .is_err_and(|line| line.starts_with("reader:density: 80 openings"))
    );
    assert_eq!(opened_at(0, every(1, 0), 2 * second - 1).closed(), Ok(()));
    let two = opened_at(0, every(100_000, 19), 2 * second).closed();
    assert!(two.is_err_and(|line| line.starts_with("reader:density: 19 openings")));
    assert_eq!(
        opened_at(0, every(100_000, 20), 2 * second).closed(),
        Ok(())
    );
    // Nothing answered: the counted time begins at the reader's start.
    let mut unanswered = Ledger::new(7 * second);
    (0..30).for_each(|n| unanswered.opened_in_vain((7 * second + n * 100_000, 0), true));
    unanswered.ended_us = 10 * second;
    assert_eq!(unanswered.closed(), Ok(()));
    unanswered.ended_us = 10 * second + 1;
    assert!(unanswered.closed().is_err());
}

/// The rule on a stretch with too few openings that the average of the whole hides. Forty openings a
/// second for twenty seconds, none for twelve, and forty a second for twenty-eight more are thirty-two
/// a second over the minute, so the reader ends well; its line states that the fewest openings of any
/// ten seconds on end were none and that the longest time with no opening's start was twelve seconds
/// and a fortieth. The same count spread evenly states three hundred and twenty for the fewest. Two
/// small counted times are worked by hand: with openings at 5, 10, 15 and 20 s of 25 s, the first ten
/// seconds hold one and every later window two; with openings at 1, 2, 3, 14 and 24 s, the window that
/// begins right behind the third holds none. A line that gave the average alone would state the same
/// for the sparse minute and for the even one.
#[test]
fn the_fewest_openings_of_any_ten_seconds_stand_in_the_line_though_the_average_hides_them() {
    let second = 1_000_000u64;
    let dense = |from: u64, to: u64| (from * 40..to * 40).map(|n| n * 25_000);
    let sparse = opened_at(0, dense(0, 20).chain(dense(32, 60)), 60 * second);
    let span = sparse.span();
    assert_eq!(sparse.closed(), Ok(()));
    assert_eq!((span.openings, span.fewest), (1_920, Some(0)));
    assert_eq!(span.longest_gap_us, 12 * second + 25_000);
    let even = opened_at(0, (0..1_920).map(|n| n * 31_250), 60 * second);
    let span = even.span();
    assert_eq!((span.openings, span.fewest), (1_920, Some(320)));
    assert_eq!(span.longest_gap_us, 31_250);
    let (_, silent) = sparse.stated(stated_owner(), ORIGIN_NS);
    let counted = json!({
        "from_boot_ns": 5_000_000_000u64, "to_boot_ns": 65_000_000_000u64,
        "span_ns": 60_000_000_000u64, "openings": 1_920,
        "longest_gap_ns": 12_025_000_000u64, "fewest_in_10s": 0,
    });
    assert_eq!(silent["counted"], counted);
    let at = |seconds: &[u64]| seconds.iter().map(|s| s * second).collect::<Vec<_>>();
    let worked = opened_at(0, at(&[5, 10, 15, 20]).into_iter(), 25 * second).span();
    assert_eq!(
        (worked.fewest, worked.longest_gap_us),
        (Some(1), 5 * second)
    );
    let worked = opened_at(0, at(&[1, 2, 3, 14, 24]).into_iter(), 25 * second).span();
    assert_eq!(
        (worked.fewest, worked.longest_gap_us),
        (Some(0), 11 * second)
    );
    // A counted time shorter than ten seconds states no fewest.
    let short = opened_at(0, at(&[1, 2, 3]).into_iter(), 10 * second - 1).span();
    assert_eq!((short.fewest, short.openings), (None, 3));
    let whole = opened_at(0, at(&[1, 2, 3]).into_iter(), 10 * second).span();
    assert_eq!(whole.fewest, Some(3));
}

/// The counts behind the last answer. An ask with no answer is counted where it began at the last
/// answer's end or later: a read that began ahead of an answer and ended in vain behind it is not, and
/// an opening so placed is not either. An opening of which the transport took no datagram is no opening:
/// it is counted apart and begins no gap. What the transport did in a turn is counted at that turn: a
/// send that was turned down begins a run at its turn, a later one lengthens it, and a taken datagram
/// ends it, so a run stands at the end only where no datagram was taken behind its first send. Each
/// datagram heard from the owner behind the last answer is counted with the turn of the last. The
/// `SILENT` line states all of it. A ledger that counted by an ask's end would count the two asks that
/// straddle the answer.
#[test]
fn the_silent_line_counts_what_began_behind_the_last_answer_and_what_the_transport_did_there() {
    let mut ledger = Ledger::new(0);
    ledger.opened_in_vain((0, 25_000), true);
    let sends = |taken, turned_down, run, heard| Sends {
        taken,
        turned_down,
        run,
        heard,
        code: (turned_down > 0).then_some(libc::ENETUNREACH),
        ..Sends::default()
    };
    ledger.carried(30_000, &sends(0, 0, 0, 0), &sends(9, 1, 1, 4));
    ledger.answered(Gave::Hit, Some((1, 2)), (40_000, 50_000));
    assert_eq!(
        ledger.quiet,
        Quiet::default(),
        "an answer empties the silent time"
    );
    // Two asks that began ahead of the answer's end and ended behind it.
    ledger.read_in_vain((49_999, 250_000));
    ledger.opened_in_vain((49_000, 74_000), true);
    ledger.read_in_vain((50_000, 250_000));
    ledger.opened_in_vain((250_000, 275_000), true);
    ledger.opened_in_vain((275_000, 300_000), false);
    ledger.opened_in_vain((300_000, 325_000), true);
    ledger.quiet.unadmitted += 1;
    // The run that stood at 30 ms was ended by the taken datagrams of these turns.
    ledger.carried(260_000, &sends(9, 1, 1, 4), &sends(12, 1, 0, 5));
    assert_eq!(ledger.run, None);
    ledger.carried(280_000, &sends(12, 1, 0, 5), &sends(12, 3, 2, 5));
    assert_eq!(ledger.run, Some((280_000, 2)));
    // A turn that took a datagram and turned a later send down begins the run anew.
    ledger.carried(310_000, &sends(12, 3, 2, 5), &sends(13, 4, 1, 5));
    assert_eq!(ledger.run, Some((310_000, 1)));
    ledger.carried(330_000, &sends(13, 4, 1, 5), &sends(13, 6, 3, 5));
    ledger.ended_us = 400_000;
    assert_eq!(ledger.run, Some((310_000, 3)));
    let (_, silent) = ledger.stated(stated_owner(), ORIGIN_NS);
    let stated = json!({
        "owner": stated_owner().to_string(), "answered": true,
        "since_boot_ns": 5_050_000_000u64, "end_boot_ns": 5_400_000_000u64,
        "reads": 1, "openings": 2,
        "first_start_boot_ns": 5_050_000_000u64, "last_end_boot_ns": 5_325_000_000u64,
        "unadmitted_reads": 1, "turned_down_openings": 1,
        "datagrams_taken": 4, "sends_turned_down": 5, "turned_down_code": libc::ENETUNREACH,
        "heard": 1, "last_heard_boot_ns": 5_260_000_000u64,
        "counted": {
            "from_boot_ns": 5_050_000_000u64, "to_boot_ns": 5_310_000_000u64,
            "span_ns": 260_000_000u64, "openings": 2,
            "longest_gap_ns": 200_000_000u64, "fewest_in_10s": null,
        },
        "closing_run": { "start_boot_ns": 5_310_000_000u64, "sends": 3 },
    });
    assert_eq!(silent, stated);
}

/// What a planted transport does with the reader's calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Each call goes to the transport under it.
    Open,
    /// Each send is turned down with the error of a host that has no route to the owner.
    TurnedDown,
    /// Each frame that is no bootstrap frame is taken and goes nowhere: a path that loses every read.
    ReadsLost,
    /// Each receive fails.
    Deaf,
    /// Each datagram is taken and leaves [`LATE_CALLS`] receive calls later: a path on which the
    /// owner's answer to a HELLO comes behind the client's next one.
    Late,
    /// Each bootstrap frame is taken and goes nowhere, and each DATA frame of a first fragment that
    /// comes from the owner is lost: the owner answers a read, and its first fragment never arrives.
    FirstLost,
}

/// The receive calls, one a turn, that a datagram waits under [`Way::Late`]: 6 ms, one more than the
/// fixture's interval between two bootstrap frames.
const LATE_CALLS: u64 = 60;

/// The kernel's socket with a fault planted above it: what the socket answers where the kernel turned
/// a send down, where the path lost or held a frame it took, and where a receive failed.
struct Planted<'w> {
    under: KernelUdp,
    way: &'w Cell<Way>,
    /// The receive calls so far, and the datagrams that wait for one of them.
    calls: u64,
    held: VecDeque<(u64, Vec<u8>)>,
}

impl<'w> Planted<'w> {
    fn over(under: KernelUdp, way: &'w Cell<Way>) -> Self {
        Self {
            under,
            way,
            calls: 0,
            held: VecDeque::new(),
        }
    }
}

impl<'a> Datagrams<'a> for Planted<'_> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.calls += 1;
        while self.held.front().is_some_and(|(due, _)| *due <= self.calls) {
            let (_, bytes) = self.held.pop_front().expect("the datagram at the front");
            let whole = Outgoing {
                peer: PeerId(0),
                header: &bytes,
                payload: [Payload::EMPTY; 2],
            };
            self.under.send(&[whole])?;
        }
        if self.way.get() == Way::Deaf {
            return Err(DatagramError::Failed {
                code: Some(libc::EBADF),
            });
        }
        let count = self.under.receive(pool, into, meta)?;
        if self.way.get() == Way::FirstLost {
            for (lease, meta) in into[..count].iter().zip(&mut meta[..count]) {
                let bytes = lease.as_ref().map_or(&[][..], |lease| lease.bytes());
                let index = bytes.get(crate::net::INDEX_AT..crate::net::INDEX_AT + 4);
                if stated_kind(bytes) == Some(Kind::Data) && index == Some(&[0; 4][..]) {
                    meta.peer = None;
                }
            }
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        self.under.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.under.rx_drawn()
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let lost = match self.way.get() {
            Way::Open | Way::Deaf => return self.under.send(batch),
            Way::TurnedDown if batch.is_empty() => return Ok(0),
            Way::TurnedDown => {
                return Err(DatagramError::Failed {
                    code: Some(libc::ENETUNREACH),
                });
            }
            Way::Late => {
                for one in batch {
                    let mut bytes = one.header.to_vec();
                    (one.payload.iter()).for_each(|piece| bytes.extend_from_slice(piece.bytes()));
                    self.held.push_back((self.calls + LATE_CALLS, bytes));
                }
                return Ok(batch.len());
            }
            // Whether the path loses a frame: a read's, or a handshake's.
            Way::ReadsLost => false,
            Way::FirstLost => true,
        };
        for one in batch.iter().filter(|one| bootstrap(one) != lost) {
            self.under.send(std::slice::from_ref(one))?;
        }
        Ok(batch.len())
    }
}

/// What a run of the reader over the simulated owner gave: what it tells, what it wrote, the socket
/// behind its run, and the count of its turns.
struct Ran {
    ledger: Ledger,
    out: Vec<u8>,
    udp: KernelUdp,
    turns: u64,
}

/// Runs the reader for `run_us` of the simulated clock against the module's simulated owner behind the
/// relay, over the kernel's socket under a planted transport. The owner holds the first `held` of the
/// three keys that the reader asks for. `script` is called once a turn, ahead of the turn, with the
/// count of the turns behind it, each of which is [`TURN_US`] of the simulated clock; it sets whether
/// the owner is silent, and what the planted transport does.
fn read_through(run_us: u64, held: u32, script: impl Fn(u64, &Cell<bool>, &Cell<Way>)) -> Ran {
    read_through_to(run_us, held, u64::MAX, script)
}

/// [`read_through`] with a reader that is asked to stop at the turn `stop_turn`.
fn read_through_to(
    run_us: u64,
    held: u32,
    stop_turn: u64,
    script: impl Fn(u64, &Cell<bool>, &Cell<Way>),
) -> Ran {
    let (silent, way, turns) = (Cell::new(false), Cell::new(Way::Open), Cell::new(0u64));
    let held = filled(&load_of(0, held));
    let mut ran = None;
    owned(1, &stored(&held), |ends, pump| {
        let mut relay = Relay::on(LOOPBACK, ends.end, ends.spare);
        let (udp, client) = client_of(&[relay.owner()]);
        relay.client = Some(client);
        let owner = relay.owner();
        let mut pump = Relayed {
            owner: pump,
            relay,
            silent: &silent,
        };
        let words = Words {
            listen: SocketAddrV4::new(LOOPBACK, client.port()),
            owner: *owner.ip(),
            load: load_of(0, 3),
            limit_us: SIM_LIMIT_US,
            run_us,
        };
        let stop = || {
            script(turns.get(), &silent, &way);
            turns.set(turns.get() + 1);
            turns.get() > stop_turn
        };
        let (mut out, mut kept) = (Vec::new(), Vec::new());
        let planted = Planted::over(udp, &way);
        let room = (ends.view, ends.releases);
        let lines = (&mut out, &mut kept);
        let (ledger, planted) =
            reader_over(planted, room, &mut pump, (&words, who(1)), stop, lines)
                .expect("a vector takes each line");
        let (turns, udp) = (turns.get(), planted.under);
        ran = Some(Ran {
            ledger,
            out,
            udp,
            turns,
        });
    });
    ran.expect("the reader ran")
}

/// The turn at `ms` of a run's simulated clock.
fn turn_at(ms: u64) -> u64 {
    ms * 1_000 / TURN_US
}

/// The last lines of `ran` as the case writes them, for objects of the cases' 20,000 bytes: the `PATH`
/// line, the `READER` lines and the `SILENT` line.
fn lines_of(ran: &Ran) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let bytes = load_of(0, 1).bytes;
    told_to(&mut out, &ran.ledger, (&ran.udp, bytes), ORIGIN_NS).expect("a vector takes each line");
    tagged(&out)
}

/// The `READER` lines and the `SILENT` line of `ran`, which stand behind its `PATH` line.
fn last_lines(ran: &Ran) -> Vec<(String, Value)> {
    let mut lines = lines_of(ran);
    let (tag, path) = lines.remove(0);
    let stated = (tag.as_str(), &path["case"], &path["role"], &path["out"]);
    let reader_s = (
        "PATH",
        &json!("reader"),
        &json!("former"),
        &json!("unshown"),
    );
    assert_eq!(stated, reader_s);
    lines
}

/// The boot clock's nanoseconds that a line states for `us` of a run's simulated clock.
fn boot_ns(us: u64) -> Value {
    json!(ORIGIN_NS + us * 1_000)
}

/// The reader over the socket against an owner that answers for 200 ms and is silent from there to the
/// reader's end, three seconds behind its start. It opens its session while the owner serves and prints
/// `INSTANT reader`, its two words, behind its first answered read and nothing else ahead of its end.
/// Its `PATH` line, for the role `former`, shows the way home whole by a hit's frame and the way out
/// unshown, since the reader sends no frame of that length.
/// Its one `READER` line holds the owner's one tenure: the handshake, the hits of the two keys the owner
/// holds and the misses of the third, and the last of them, which ended inside the 200 ms. The silent
/// time begins at that answer's end. In it the reads went on, each to its limit, and a fresh opening
/// began as soon as the one ahead of it had ended: ten a second and more over the whole time, so the
/// reader ends well. A reader that opened no fresh session behind a read in vain would count no
/// opening there, and one that stopped its reads would count one read.
#[test]
fn the_reader_prints_its_instant_behind_its_first_answered_read_and_tells_the_silence_behind_the_last()
 {
    let ran = read_through(3_000_000, 2, |turn, silent, _| {
        silent.set(turn >= turn_at(200));
    });
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    assert_eq!(ran.out, b"\nINSTANT reader\n");
    assert_eq!(
        (ran.turns, ledger.ended_us - began_us),
        (turn_at(3_000), 3_000_000)
    );
    // The way home is shown by a hit's whole frame, and the way out by nothing the reader sends.
    let carried = ran.udp.carried(0);
    let path = json!({
        "case": "reader", "role": "former", "owner": ran.udp.owner(0).to_string(),
        "tenure": "1.2", "out": "unshown", "home": "whole",
        "longest_out": carried.longest_out, "longest_home": DATA_WHOLE,
        "cut": 0, "aside": 0, "other_sources": 0, "unsent_bytes": null,
    });
    assert_eq!(lines_of(&ran)[0], ("PATH".to_owned(), path));
    assert!(carried.longest_out < MAX_DATAGRAM, "{carried:?}");
    let lines = last_lines(&ran);
    assert_eq!(tags(&lines), ["READER", "SILENT"]);
    let (reader, silent) = (&lines[0].1, &lines[1].1);
    let told = &ledger.told[0];
    assert_eq!(
        (told.tenure, told.handshake, told.refused),
        (Some(SIM_TENURE), 1, 0)
    );
    assert!(told.hit > told.miss && told.miss > 0, "{told:?}");
    assert_eq!(reader["tenure"], json!("1.2"));
    assert_eq!(reader["answers"], json!(told.hit + told.miss + 1));
    let last_us = ledger.last_us.expect("an answer");
    assert!(
        last_us > began_us && last_us <= began_us + 200_000,
        "{last_us}"
    );
    assert_eq!(reader["last"]["end_boot_ns"], boot_ns(last_us));
    assert!(reader["last"]["kind"] == json!("hit") || reader["last"]["kind"] == json!("miss"));
    assert_eq!(
        (ledger.bytes, ledger.last_tenure()),
        (true, Some(SIM_TENURE))
    );
    assert_eq!(
        (&silent["answered"], &silent["since_boot_ns"]),
        (&json!(true), &boot_ns(last_us))
    );
    assert_eq!(silent["end_boot_ns"], boot_ns(ledger.ended_us));
    let quiet = &ledger.quiet;
    assert!((12..=15).contains(&quiet.reads), "{quiet:?}");
    assert_eq!(silent["reads"], json!(quiet.reads));
    assert!(quiet.starts.iter().all(|start_us| *start_us >= last_us));
    let span = ledger.span();
    assert_eq!(
        (span.from_us, span.to_us, span.fewest),
        (last_us, ledger.ended_us, None)
    );
    assert!(span.openings >= 90 && span.openings * 100_000 >= span.to_us - span.from_us);
    assert!(span.longest_gap_us <= SIM_LIMIT_US + 30_000, "{span:?}");
    assert_eq!(silent["counted"]["openings"], json!(span.openings));
    assert_eq!(silent["closing_run"], Value::Null);
    assert_eq!((quiet.turned_down, quiet.turned_down_openings), (0, 0));
    assert!(quiet.taken > span.openings, "{quiet:?}");
    assert_eq!(ledger.closed(), Ok(()));
}

/// The control of the rule that no answer behind the last printed one goes untold. The owner answers
/// for 300 ms, is silent for a second, answers again for 100 ms and is silent to the reader's end. The
/// answers of the second stretch are told: more answers stand than for the same owner with no second
/// stretch, the last answer of the `READER` line ended in it, the silent time begins at that end, and
/// every ask that `SILENT` counts began there or later, so the openings in vain of the first silence
/// are not among them. A reader that held the first silence for its last would state a last answer a
/// second too early.
#[test]
fn control_an_answer_inside_the_silent_time_is_told_as_the_last_and_the_silence_begins_behind_it() {
    let again = turn_at(1_300)..turn_at(1_400);
    let ran = read_through(2_500_000, 2, |turn, silent, _| {
        silent.set(turn >= turn_at(300) && !again.contains(&turn));
    });
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    // The rule this owner breaks, which the reader answers by telling the answer.
    let rule = "a former owner gives no answer behind the last one that the reader's lines state";
    let last_us = ledger.last_us.expect("an answer");
    let second = began_us + 1_300_000..=began_us + 1_400_000 + SIM_LIMIT_US;
    assert!(second.contains(&last_us), "{rule}: {last_us}");
    let lines = last_lines(&ran);
    assert_eq!(tags(&lines), ["READER", "SILENT"]);
    assert_eq!(
        lines[0].1["last"]["end_boot_ns"],
        boot_ns(last_us),
        "{rule}"
    );
    assert_eq!(lines[1].1["since_boot_ns"], boot_ns(last_us), "{rule}");
    assert_eq!(lines[1].1["counted"]["from_boot_ns"], boot_ns(last_us));
    let told = &ledger.told[0];
    // The same owner with no second stretch answers fewer times.
    let once = read_through(2_500_000, 2, |turn, silent, _| {
        silent.set(turn >= turn_at(300));
    });
    let answers = |told: &Told| told.hit + told.miss + told.refused + told.handshake;
    assert!(
        answers(told) > answers(&once.ledger.told[0]),
        "{rule}: {told:?}"
    );
    assert!(once.ledger.last_us < Some(began_us + 300_000 + SIM_LIMIT_US));
    let quiet = &ledger.quiet;
    assert!(quiet.first_start_us >= Some(last_us), "{quiet:?}");
    assert!(quiet.starts.iter().all(|start_us| *start_us >= last_us));
    // Forty openings a second stood in the first silence; the line counts those behind the last answer.
    let behind = (ledger.ended_us - last_us) / 25_000 + 1;
    assert!(quiet.openings > 0 && quiet.openings <= behind, "{quiet:?}");
}

/// A handshake alone. The path takes every read and carries none, so the owner answers each opening
/// with a session and no read behind it. Each such answer is told under the session's tenure as a
/// `handshake`, with its own time, and ends a silent time as a read does: the silent time begins at
/// the last of them, well behind the reader's first 600 ms. No read was answered, so the reader prints
/// no `INSTANT reader`. A reader that told a read's answers alone would state no answer here, and one
/// that printed its instant at a handshake would print it.
#[test]
fn a_handshake_that_is_answered_with_no_read_behind_it_is_told_as_an_answer_of_its_own_kind() {
    let ran = read_through(1_000_000, 2, |_, _, way| way.set(Way::ReadsLost));
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    assert_eq!(ran.out, b"", "no read was answered");
    let lines = last_lines(&ran);
    assert_eq!(tags(&lines), ["READER", "SILENT"]);
    let told = &ledger.told[0];
    let reads = (told.hit, told.miss, told.refused);
    assert_eq!((told.tenure, reads), (Some(SIM_TENURE), (0, 0, 0)));
    assert!(told.handshake >= 4, "{told:?}");
    let last_us = ledger.last_us.expect("an answered handshake");
    assert!(last_us >= began_us + 600_000, "{last_us}");
    let reader = &lines[0].1;
    assert_eq!(
        (&reader["handshake"], &reader["answers"]),
        (&json!(told.handshake), &json!(told.handshake))
    );
    let last = json!({
        "kind": "handshake",
        "start_boot_ns": boot_ns(told.last.1),
        "end_boot_ns": boot_ns(last_us),
    });
    assert_eq!(reader["last"], last);
    assert_eq!(lines[1].1["since_boot_ns"], boot_ns(last_us));
    assert!(ledger.quiet.reads <= 1, "{:?}", ledger.quiet);
}

/// The script of an owner that answers for 200 ms and is silent from there on, under a kernel that
/// turns every send down from 2.7 s to `until_ms` of the run.
fn turned_down(until_ms: u64) -> impl Fn(u64, &Cell<bool>, &Cell<Way>) {
    move |turn, silent, way| {
        silent.set(turn >= turn_at(200));
        let down = (turn_at(2_700)..turn_at(until_ms)).contains(&turn);
        way.set(match down {
            true => Way::TurnedDown,
            false => Way::Open,
        });
    }
}

/// The rule on a port that closes in the silent time and stays closed, as this socket meets it where
/// the kernel turns each further send down. The owner answers for 200 ms and is silent; from 2.7 s to
/// the reader's end at 15 s the kernel turns every send down. The run of those sends lasted to the
/// end, so the counted time ends at the run's start: the openings of the two and a half seconds ahead
/// of it are ten a second and more, and the reader ends well. The line states the run's start and its
/// count, the error number of the sends, and apart the openings of which the kernel took no datagram,
/// which are no openings. A reader that counted to its own end would hold those ninety openings to
/// fifteen seconds and end by the name of its density.
#[test]
fn a_run_of_turned_down_sends_that_lasts_to_the_end_closes_the_counted_time_at_its_start() {
    let ran = read_through(15_000_000, 2, turned_down(15_000));
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    let (start_us, sends) = ledger.run.expect("a run that lasted to the end");
    let closing = began_us + 2_700_000..=began_us + 2_705_000;
    assert!(
        closing.contains(&start_us) && sends > 1_000,
        "{:?}",
        ledger.run
    );
    let span = ledger.span();
    assert_eq!(
        (span.to_us, span.from_us),
        (start_us, ledger.last_us.unwrap())
    );
    assert!((80..=100).contains(&span.openings), "{span:?}");
    assert_eq!(ledger.closed(), Ok(()));
    let silent = &last_lines(&ran)[1].1;
    let run = json!({ "start_boot_ns": boot_ns(start_us), "sends": sends });
    assert_eq!(silent["closing_run"], run);
    assert_eq!(silent["counted"]["to_boot_ns"], boot_ns(start_us));
    assert_eq!(silent["turned_down_code"], json!(libc::ENETUNREACH));
    let quiet = &ledger.quiet;
    assert_eq!((quiet.openings, quiet.turned_down), (span.openings, sends));
    assert!(quiet.turned_down_openings > 400, "{quiet:?}");
}

/// The rule on turned-down sends with a taken datagram behind them. The kernel turns every send down
/// from 2.7 s to 20 s and takes the sends again for the last second, with the owner silent throughout.
/// No run lasted to the end, so the counted time runs to the reader's end and holds the seventeen
/// seconds in which no opening left: the sends turned down and the openings that were none are counted
/// apart, and the density is held over all of it, so the reader ends by the name of its density. A
/// reader that closed its counted time at the first send that was turned down would end well.
#[test]
fn turned_down_sends_with_a_taken_datagram_behind_them_stay_inside_the_counted_time() {
    let ran = read_through(21_000_000, 2, turned_down(20_000));
    let ledger = &ran.ledger;
    assert_eq!(ledger.run, None);
    let span = ledger.span();
    assert_eq!((span.to_us, span.fewest), (ledger.ended_us, Some(0)));
    assert!(span.longest_gap_us >= 17_000_000, "{span:?}");
    let quiet = &ledger.quiet;
    assert!(
        quiet.turned_down > 1_000 && quiet.turned_down_openings > 600,
        "{quiet:?}"
    );
    assert!((110..=140).contains(&span.openings), "{span:?}");
    let end = ledger.closed().expect_err("a density that was not kept");
    assert!(end.starts_with("reader:density: "), "{end}");
    let silent = &last_lines(&ran)[1].1;
    assert_eq!(silent["closing_run"], Value::Null);
    assert_eq!(silent["sends_turned_down"], json!(quiet.turned_down));
}

/// A reader that is asked to stop ends at that turn, ahead of its stated time, and tells what it has:
/// here behind 150 ms of an owner that answers, so its instant stands, its one `READER` line holds the
/// answers, and the silent time is shorter than one read's limit, which is held to no density. A reader
/// that read no request to stop would run its ten seconds out.
#[test]
fn a_reader_that_is_asked_to_stop_ends_at_that_turn_with_its_lines() {
    let ran = read_through_to(10_000_000, 2, turn_at(150), |_, _, _| {});
    let ledger = &ran.ledger;
    assert_eq!(
        (ran.turns, ledger.ended_us - ledger.began_us),
        (turn_at(150) + 1, 150_000)
    );
    assert_eq!(ran.out, b"\nINSTANT reader\n");
    let lines = last_lines(&ran);
    assert_eq!(tags(&lines), ["READER", "SILENT"]);
    assert_eq!(lines[1].1["end_boot_ns"], boot_ns(ledger.ended_us));
    let span = ledger.span();
    assert!(span.to_us - span.from_us < SIM_LIMIT_US, "{span:?}");
    assert_eq!(ledger.closed(), Ok(()));
}

/// A socket whose receive fails ends the reader at its next turn, ahead of its stated time, and by the
/// name of its socket with the error. A reader that went on would end in a silence that is the
/// socket's own.
#[test]
fn a_receive_that_fails_ends_the_reader_by_the_name_of_its_socket() {
    let ran = read_through(3_000_000, 2, |turn, _, way| {
        if turn >= turn_at(500) {
            way.set(Way::Deaf);
        }
    });
    let ledger = &ran.ledger;
    let deaf = DatagramError::Failed {
        code: Some(libc::EBADF),
    };
    assert_eq!(ledger.deaf, Some(deaf));
    assert!(ledger.ended_us - ledger.began_us <= 500_000 + 2 * TURN_US);
    let end = ledger.closed().expect_err("a socket that failed");
    assert!(end.starts_with("reader:socket: "), "{end}");
}

/// The rule on a late CHALLENGE. Each datagram of the reader reaches the owner 6 ms behind its send, so
/// the owner's CHALLENGE to a HELLO comes behind the client's next HELLO, which the client draws 5 ms
/// behind the one ahead of it, and the client takes it for none: no session opens. The owner is not
/// silent, and the reader does not tell it so. Each opening in which a frame of a handshake came from
/// the owner is told as a `handshake` of no known tenure, in a `READER` line of its own, with the turn
/// of its last frame for its end, and the silent time begins behind the last of them. A reader that
/// told a session's opening alone would print no `READER` line and a silent time from its start.
#[test]
fn an_owner_whose_challenge_comes_behind_the_next_hello_is_told_as_a_handshake_of_no_known_tenure()
{
    let ran = read_through(1_000_000, 2, |_, _, way| way.set(Way::Late));
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    assert_eq!(ran.out, b"", "no read was answered");
    assert_eq!(ledger.told.len(), 1, "{:?}", ledger.told);
    let told = &ledger.told[0];
    assert_eq!(
        (told.tenure, told.hit + told.miss + told.refused),
        (None, 0)
    );
    assert!(told.handshake >= 20, "{told:?}");
    let last_us = ledger.last_us.expect("a frame of a handshake");
    assert!(last_us >= began_us + 900_000, "{last_us}");
    let lines = last_lines(&ran);
    assert_eq!(tags(&lines), ["READER", "SILENT"]);
    let (reader, silent) = (&lines[0].1, &lines[1].1);
    assert_eq!(reader["tenure"], json!("unknown"));
    assert_eq!(reader["last"]["kind"], json!("handshake"));
    assert_eq!(reader["last"]["end_boot_ns"], boot_ns(last_us));
    assert_eq!(silent["answered"], json!(true));
    assert_eq!(silent["since_boot_ns"], boot_ns(last_us));
}

/// The rule on a read that the owner answered and whose first fragment is lost. From 20 ms on the path
/// loses the first fragment of each object that the owner sends, and every opening. The owner answers
/// each read with its frames; the client hands out no fragment ahead of the first and ends the read at
/// its limit. Such a read is no answer, and it is no silence either: the frames that came stand in
/// `heard` with the turn of the last, which lies inside one read's limit of the reader's end, so the
/// line shows no silence ahead of it. A reader that counted by an ask's end alone would state a
/// silence of the whole time with nothing heard.
#[test]
fn a_read_that_the_owner_answered_and_whose_first_fragment_is_lost_stands_in_what_was_heard() {
    let ran = read_through(1_500_000, 3, |turn, _, way| {
        if turn >= turn_at(20) {
            way.set(Way::FirstLost);
        }
    });
    let (ledger, began_us) = (&ran.ledger, ran.ledger.began_us);
    let last_us = ledger.last_us.expect("an answer of the first 20 ms");
    assert!(last_us < began_us + 20_000 + SIM_LIMIT_US, "{last_us}");
    let quiet = &ledger.quiet;
    assert!(quiet.reads >= 4, "{quiet:?}");
    assert!(quiet.heard >= 2 * quiet.reads, "{quiet:?}");
    let last_heard_us = quiet.last_heard_us.expect("a frame of the owner");
    assert!(
        last_heard_us + SIM_LIMIT_US + 10_000 >= ledger.ended_us,
        "{quiet:?}"
    );
    let silent = &last_lines(&ran)[1].1;
    assert_eq!(silent["heard"], json!(quiet.heard));
    assert_eq!(silent["last_heard_boot_ns"], boot_ns(last_heard_us));
    assert_eq!(silent["reads"], json!(quiet.reads));
    assert_eq!(ledger.closed(), Ok(()));
}

/// The rule on a read for which the client has no slot free. Two requests that ended and were not
/// retired hold the client's two slots, so no GET of the reader is admitted and no datagram leaves for
/// one. Such a read is no ask and ends nothing: the reader counts one for each limit it waited, apart
/// from the reads that got no answer, of which there are none, and the handshake that opened its
/// session stays its one answer. A reader that took a key with no free slot for a read with no answer
/// would count asks that the owner was never sent.
#[test]
fn a_read_for_which_no_slot_is_free_is_no_ask_and_is_counted_apart() {
    let (silent, way) = (Cell::new(false), Cell::new(Way::Open));
    owned(1, &[], |ends, pump| {
        let mut relay = Relay::on(LOOPBACK, ends.end, ends.spare);
        let (udp, local) = client_of(&[relay.owner()]);
        relay.client = Some(local);
        let owner = relay.owner();
        let mut pump = Relayed {
            owner: pump,
            relay,
            silent: &silent,
        };
        let words = Words {
            listen: SocketAddrV4::new(LOOPBACK, local.port()),
            owner: *owner.ip(),
            load: load_of(0, 3),
            limit_us: SIM_LIMIT_US,
            run_us: 1_500_000,
        };
        let counted = Counted::over(Planted::over(udp, &way));
        let room = (ends.view, ends.releases);
        let mut client = waiting_client(who(1), room.0, room.1, counted, SIM_LIMIT_US);
        assert!(session_inside(&mut client, &mut pump, SIM_LIMIT_US));
        let held: Vec<_> = (5..7)
            .map(|n| {
                let now_us = pump.owner.turn * TURN_US;
                let asked = client.get(key(n), 0, BODY_CAP as u32, now_us, SIM_LIMIT_US);
                asked.expect("a free slot")
            })
            .collect();
        while held.iter().any(|id| client.terminal(*id).is_none()) {
            pump.turn(&mut client);
        }
        let ledger = read_until(
            &mut client,
            &mut pump,
            &words,
            || false,
            || panic!("no read was admitted, so none was answered"),
        );
        let told = &ledger.told[0];
        let reads = told.hit + told.miss + told.refused;
        assert_eq!((ledger.told.len(), told.tenure), (1, Some(SIM_TENURE)));
        assert_eq!((told.handshake, reads), (1, 0), "{told:?}");
        let quiet = &ledger.quiet;
        assert!((6..=7).contains(&quiet.unadmitted), "{quiet:?}");
        assert_eq!((quiet.reads, quiet.openings), (0, 0), "{quiet:?}");
        assert_eq!(quiet.taken, 0, "no datagram left behind the handshake");
        let (_, silent) = ledger.stated(owner, ORIGIN_NS);
        assert_eq!(silent["unadmitted_reads"], json!(quiet.unadmitted));
        assert_eq!(silent["reads"], json!(0));
        drop(client.close(pump.owner.turn * TURN_US));
    });
}
