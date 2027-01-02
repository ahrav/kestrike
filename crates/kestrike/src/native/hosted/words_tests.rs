//! The request words over a loopback and over scripted lines: the objects a seed gives, each word's line, the steps through the public handle beside an owner on the simulated link, the check over a status this file forms itself, the loaded stop behind a proven stop, the one reply of a contained runtime, and the channel over a socket of a private directory.
//!
//! Every expected reading is formed here from the content generator and SHA-256 directly, and from none of the module's own functions.

use std::collections::VecDeque;
use std::io::Read as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use super::super::Runtime;
use super::super::runtime_tests::{
    Custody, Gate, Order, link_config, link_start, link_up_over, ordered, stop_returned,
};
use super::*;
use crate::bind::fixture::Live;
use crate::host::config::tests::Scratch;
use crate::native::hosted_tests::reaches;
use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

/// The seed of every case, the cycle of its puts, and the limit of its steps, far above a case's own run time.
const SEED: u32 = 7;
const CYCLE: u32 = 3;
const LIMIT: Duration = Duration::from_secs(30);

/// The time a case's wakes must arrive within.
const PROMPT: Duration = Duration::from_secs(30);

/// The fill set's body lengths, stated here apart from the module's own table.
const BODIES: [usize; 4] = [8_192, 15_743, 200_000, 241_011];

/// The object of `number` and `generation` with `body` bytes of body, by the content generator alone: its key, and its 48 bytes of metadata with its body.
fn derived(number: u8, generation: u32, body: usize) -> ([u8; 32], Vec<u8>) {
    let bytes = crate::soak::content(number, generation, 32 + 48 + body);
    (bytes[..32].try_into().unwrap(), bytes[32..].to_vec())
}

/// The fact of a complete get of that object: its name, `Complete`, and the SHA-256 of the metadata's length and the bytes.
fn reading(number: u8, generation: u32, body: usize) -> String {
    let mut hash = Sha256::new();
    hash.update(48_u32.to_be_bytes());
    hash.update(derived(number, generation, body).1);
    let digits: String = (hash.finalize().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{number}.{generation}:Complete:{digits}")
}

/// The readings of the fill set of [`SEED`], in the set's order.
fn filled() -> Vec<String> {
    let numbered = BODIES.iter().zip(1_u8..);
    numbered
        .map(|(body, number)| reading(number, SEED, *body))
        .collect()
}

/// The status of a service that ran every step of [`SEED`] with one put of [`CYCLE`] and `gets` gets from `threads` threads, each as it passes: the pairs by their fact.
fn status(threads: u32, gets: u32) -> BTreeMap<&'static str, String> {
    let (filled, put) = (filled(), reading(100, SEED + CYCLE, 30_000));
    let mut counted = BTreeMap::new();
    for get in 0..gets as usize {
        *counted.entry(filled[get % 4].clone()).or_insert(0) += 1;
    }
    let counted: Vec<String> = (counted.iter())
        .map(|(reading, count)| format!("{reading}:{count}"))
        .collect();
    BTreeMap::from([
        (
            "fill",
            format!("1.{SEED}:Published,2.{SEED}:Published,3.{SEED}:Published,4.{SEED}:Published"),
        ),
        ("put", format!("100.{}:Published", SEED + CYCLE)),
        ("get", format!("{},{put}", filled.join(","))),
        ("miss", format!("255.{SEED}:Missing")),
        (
            "concurrent",
            format!("{threads}/{gets};{}", counted.join(",")),
        ),
    ])
}

/// A status as the service's `ok` line.
fn line(status: &BTreeMap<&'static str, String>) -> String {
    let pairs = status.iter().map(|(fact, text)| format!(" {fact}={text}"));
    format!("ok{}", pairs.collect::<String>())
}

/// THE SEED GIVES EVERY BYTE: the fill set of a seed is four objects of the stated body lengths, numbered from 1 at the seed's generation, a put's object is numbered from 100 by its place at the seed plus its cycle, and the absent object is number 255; each key is the generator's first 32 bytes and each object the bytes behind them, 48 of metadata and the body. No two objects of a seed share a key, another seed gives other keys, and a fact's name gives its object back.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn a_seed_gives_each_object_its_key_and_its_bytes_through_the_content_generator() {
    let fill = Object::fill(SEED);
    for ((object, body), number) in fill.iter().zip(BODIES).zip(1_u8..) {
        let (key, bytes) = derived(number, SEED, body);
        assert_eq!((object.key(), object.bytes().len()), (key, 48 + body));
        assert!(object.bytes() == bytes, "object {number} of the fill set");
        assert_eq!(Object::named(&format!("{number}.{SEED}")), Some(*object));
    }
    let put = Object::put(SEED, CYCLE, 2);
    let (key, bytes) = derived(102, SEED + CYCLE, 30_000);
    assert!(put.key() == key && put.bytes() == bytes);
    assert_eq!(Object::absent(SEED).key(), derived(255, SEED, 0).0);
    let mut keys: Vec<[u8; 32]> = fill.iter().map(|object| object.key()).collect();
    keys.extend([put.key(), Object::absent(SEED).key()]);
    keys.extend(Object::fill(SEED + 1).iter().map(|object| object.key()));
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 10, "ten objects, ten keys");
    for name in ["0.7", "5.7", "255.7", "01.7", "1.07", "1", "1.7.7"] {
        assert_eq!(Object::named(name), None, "{name}");
    }
}

/// ONE LINE EACH WAY: each step's line, its word and its own words as a command line gives them, reads as its request, and a line whose word names no request, that lacks a word, repeats one or gives a value outside its range is refused.
#[test]
fn each_word_s_line_reads_as_its_request_and_a_line_outside_the_words_is_refused() {
    let limit = Duration::from_secs(5);
    let seed = SEED;
    let read = [
        ("fill --seed 7 --limit-ms 5000", Ask::Fill { seed, limit }),
        ("get --limit-ms 5000 --seed 7", Ask::Get { seed, limit }),
        ("miss --seed 7 --limit-ms 5000", Ask::Miss { seed, limit }),
        (
            "put --seed 7 --cycle 3 --place 154 --limit-ms 5000",
            Ask::Put {
                seed,
                cycle: 3,
                place: 154,
                limit,
            },
        ),
        (
            "concurrent-gets --seed 7 --threads 8 --gets 100 --limit-ms 5000",
            Ask::Concurrent {
                seed,
                threads: 8,
                gets: 100,
                limit,
            },
        ),
        (
            "loaded-stop --seed 7 --gets 7 --limit-ms 5000",
            Ask::LoadedStop {
                seed,
                gets: 7,
                limit,
            },
        ),
        ("status", Ask::Status),
    ];
    for (line, ask) in read {
        assert_eq!(Ask::of(line), Ok(ask), "{line}");
        assert_eq!(
            ask.wait(),
            BEYOND
                + if ask == Ask::Status {
                    Duration::ZERO
                } else {
                    limit
                }
        );
    }
    let refused = [
        "",
        "serve",
        "check",
        "status --seed 7",
        "fill --seed 7",
        "fill --limit-ms 5000",
        "fill --seed 7 --limit-ms 0",
        "fill --seed 7 --seed 7 --limit-ms 5000",
        "fill  --seed 7 --limit-ms 5000",
        "fill --seed -1 --limit-ms 5000",
        "put --seed 7 --cycle 3 --place 155 --limit-ms 5000",
        "put --seed 7 --place 0 --limit-ms 5000",
        "concurrent-gets --seed 7 --threads 0 --gets 100 --limit-ms 5000",
        "concurrent-gets --seed 7 --threads 9 --gets 100 --limit-ms 5000",
        "concurrent-gets --seed 7 --threads 4 --gets 0 --limit-ms 5000",
        "concurrent-gets --seed 7 --threads 4 --gets 3 --limit-ms 5000",
        "fill --seed 7 --limit-ms 5000 -- extra",
        "status --",
        "loaded-stop --seed 7 --gets 0 --limit-ms 5000",
        "loaded-stop --seed 7 --gets 8 --limit-ms 5000",
    ];
    for line in refused {
        assert!(Ask::of(line).is_err(), "{line:?} is refused");
    }
}

/// `check requests` over a scripted status: a status in which every fact holds gives no code, and each planted fault gives the code of its fact, the first in the facts' order where two fail. The wrong digest, the missing put and the short thread count are the three the exercise names; a status of another seed fails at its first fact.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn the_check_names_the_first_fact_that_was_not_read_or_does_not_hold() {
    let whole = status(4, 100);
    let checked = |status: &BTreeMap<&'static str, String>| {
        check(Some(&line(status)), SEED, CYCLE, (4, 100), Arm::Control)
    };
    assert_eq!(checked(&whole), None);
    let changed = |fact: &'static str, change: &dyn Fn(&str) -> String| {
        let mut status = whole.clone();
        let text = change(&status[fact]);
        status.insert(fact, text);
        status
    };
    // The last digit of the last get's digest, which stands for another byte of the object.
    let flipped = |text: &str| {
        let last = if text.ends_with('0') { "1" } else { "0" };
        format!("{}{last}", &text[..text.len() - 1])
    };
    let faults: [(&str, BTreeMap<&'static str, String>); 10] = [
        ("check:get", changed("get", &flipped)),
        (
            "check:get",
            changed("get", &|text| text.replacen("Complete", "Missing", 1)),
        ),
        (
            "check:put",
            changed("put", &|text| text.replace("Published", "Unknown")),
        ),
        (
            "check:put",
            changed("put", &|_| format!("100.{}:Published", SEED + CYCLE + 1)),
        ),
        (
            "check:fill",
            changed("fill", &|text| text.replacen("Published", "Expired", 1)),
        ),
        (
            "check:miss",
            changed("miss", &|_| format!("255.{SEED}:Expired")),
        ),
        // A miss of another seed's absent key is no miss of this seed's.
        (
            "check:miss",
            changed("miss", &|_| format!("255.{}:Missing", SEED + 1)),
        ),
        ("check:concurrent", status(3, 100)),
        (
            "check:concurrent",
            changed("concurrent", &|text| text.replacen(":25", ":24", 1)),
        ),
        (
            "check:fill",
            changed("fill", &|text| text.replace(".7:", ".8:")),
        ),
    ];
    for (code, status) in &faults {
        assert_eq!(checked(status), Some(*code), "{status:?}");
    }
    for fact in ["fill", "put", "get", "miss", "concurrent"] {
        let mut lacking = whole.clone();
        lacking.remove(fact);
        let code = format!("check:{fact}");
        assert_eq!(
            checked(&lacking),
            Some(code.as_str()),
            "a status with no {fact}"
        );
    }
    // Two faults give the code of the first in the facts' order.
    let both = changed("miss", &|_| "Expired".to_owned());
    let mut both = both;
    both.insert("get", flipped(&whole["get"]));
    assert_eq!(checked(&both), Some("check:get"));
    // A reply that is no `ok` line, and none, is a status that was not read.
    let failed = "failed code=check:words";
    for unread in [Some(failed), Some(""), None] {
        assert_eq!(
            check(unread, SEED, CYCLE, (4, 100), Arm::Control),
            Some("check:status")
        );
    }
    // So is a line whose first word only begins with `ok`, one that holds a word that is no pair, one that holds a pair with no key, and one that gives a key twice, a wrong value first and the right one last. Each is written here as a line, since a map holds a key once.
    let good = line(&whole);
    let tagged = good.replacen("ok", "okay", 1);
    let stray = good.replacen(" miss=", " stray miss=", 1);
    let keyless = good.replacen(" miss=", " =x miss=", 1);
    let twice = good.replacen(" miss=", " miss=255.7:Expired miss=", 1);
    for unread in [&tagged, &stray, &keyless, &twice] {
        assert_ne!(unread, &good);
        let read = check(Some(unread), SEED, CYCLE, (4, 100), Arm::Control);
        assert_eq!(read, Some("check:status"), "{unread}");
    }
    // A bare `ok` is a status that was read: it holds no fact, and the first fact fails.
    assert_eq!(
        check(Some("ok"), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:fill")
    );
    // The words of another seed, another cycle and another count each fail a whole status.
    let whole = line(&whole);
    assert_eq!(
        check(Some(&whole), SEED + 1, CYCLE, (4, 100), Arm::Control),
        Some("check:fill")
    );
    assert_eq!(
        check(Some(&whole), SEED, CYCLE + 1, (4, 100), Arm::Control),
        Some("check:put")
    );
    assert_eq!(
        check(Some(&whole), SEED, CYCLE, (4, 99), Arm::Control),
        Some("check:concurrent")
    );
    assert_eq!(
        check(Some(&whole), SEED, CYCLE, (2, 100), Arm::Control),
        Some("check:concurrent")
    );
}

/// An owner that no start can state is not read. A start states the endpoint whose reply decided a put, which is an index among a driver's clients and so 65,534 at the most, and it states a session only of an endpoint it read: of that endpoint's active session, the tenure that the session's READY named and the owner boot nonce of its CHALLENGE. NOT KEPT on the input that native::hosted::words::tests::an_owner_that_no_start_can_state_is_not_read plays. That is a generation of 1 to 4,294,967,294, since a session is activated at no generation of 4,294,967,295, an epoch that an attempt activated, which is even and stands from 2 to 4,294,967,292, and a nonce that is not zero, since a HELLO alone bears an owner nonce of zero. A start's words name two endpoints at the most and number them from 0, so the endpoint a start states is 0 or 1. The owner `0:a0..a0:1.2` reads whole. Each other text is that owner with one value that no start states, which is an odd epoch, the first value beyond an end of a range, a generation of 2^32, the first that its type does not hold, or the largest number its place takes; or endpoint 65,535 or 65,536 with no session; or, last, that owner's session with no endpoint. NOT KEPT on the input that native::hosted::words::tests::an_owner_that_no_start_can_state_is_not_read plays. Six texts more stand among them: endpoint 2, the first that no start numbers, and endpoint 65,534, the last that a driver holds, each with that owner's session and with none; and that owner at a generation of 4,294,967,297 and at an epoch of 4,294,967,298, whose low 32 bits are the generation 1 and the epoch 2.
///
/// The case rejects a reader that takes the tenure as two numbers, the nonce as any 32 digits and the endpoint as any number, and that reads the endpoint and the session apart: under it a later tenure of `1.3` stands above `1.2`, and an event arm of the check passes a status that no run wrote. It rejects as well a reader that holds the endpoint to the driver's bound, and one that narrows a generation or an epoch to 32 bits ahead of its check.
#[test]
fn an_owner_that_no_start_can_state_is_not_read() {
    let nonce = "a0".repeat(16);
    let whole = Publisher {
        endpoint: Some(0),
        session: Some((0xa0a0_a0a0_a0a0_a0a0_a0a0_a0a0_a0a0_a0a0, (1, 2))),
    };
    assert_eq!(Publisher::read(&format!("0:{nonce}:1.2")), Some(whole));
    let unstated = [
        // An odd epoch is a candidate's, and 4,294,967,294 is even and above the largest.
        format!("0:{nonce}:1.1"),
        format!("0:{nonce}:1.3"),
        format!("0:{nonce}:1.4294967293"),
        format!("0:{nonce}:1.4294967294"),
        format!("0:{nonce}:1.4294967295"),
        // A generation of zero, of 4,294,967,295, at which no session is activated, of 2^32, and of the largest number its place takes.
        format!("0:{nonce}:0.2"),
        format!("0:{nonce}:4294967295.2"),
        format!("0:{nonce}:4294967296.2"),
        format!("0:{nonce}:18446744073709551615.2"),
        // An owner boot nonce of zero.
        format!("0:{}:1.2", "0".repeat(32)),
        // An epoch of zero names a tenure whose attempt has not activated, and no READY names one.
        format!("0:{nonce}:1.0"),
        // The first index that no driver holds, with a session and with none, the first that sixteen bits do not hold, and the largest number its place takes.
        format!("65535:{nonce}:1.2"),
        "65535:-:-".to_owned(),
        "65536:-:-".to_owned(),
        format!("4294967295:{nonce}:1.2"),
        // The first index that no start numbers, and the last that a driver holds, each with a session and with none.
        format!("2:{nonce}:1.2"),
        "2:-:-".to_owned(),
        format!("65534:{nonce}:1.2"),
        "65534:-:-".to_owned(),
        // A generation and an epoch that stand past 32 bits and whose low 32 bits are the generation 1 and the epoch 2: a reader that narrows a number ahead of its check reads the owner above.
        format!("0:{nonce}:4294967297.2"),
        format!("0:{nonce}:1.4294967298"),
        // A session of no endpoint.
        format!("-:{nonce}:1.2"),
    ];
    let read: Vec<&String> = (unstated.iter())
        .filter(|text| Publisher::read(text).is_some())
        .collect();
    assert!(read.is_empty(), "read as an owner: {read:#?}");
}

/// Each owner that a start can state reads back from its text, at the ends of what a start states: each text here reads back as the owner written beside it. No owner here was made by [`Publisher::of`]. A start states an endpoint of 0 or 1, the two that its words name at the most ([`PEERS`]), or none; and beside an endpoint a session or none, which is an owner boot nonce of 1 to the largest, a [`ShardGeneration`] of 1 to 4,294,967,294, the last at which a session is activated, and an [`ActivatedEpoch`] that an attempt activated, of 2 to 4,294,967,292. The owners here stand at both ends of each of those ranges and in each form of absence: neither an endpoint nor a session, and an endpoint with no session. Two more bear a nonce of which one half is zero, the low half and then the high one: a nonce is zero only where all of its 16 bytes are. Each text is written out beside its owner, so the case holds the writer to that text as well.
///
/// The case rejects a reader that is narrower than those bounds: one that takes the generation or the epoch into a shorter number, or holds the endpoint to the two of the program's own words, refuses a text here. NOT KEPT on the input that native::hosted::words::tests::each_owner_a_start_can_state_reads_back_from_its_text plays. The case rejects a reader that takes the generation or the epoch into a shorter number, one that takes endpoint 0 alone, and one that reads a nonce as zero by its low half.
#[test]
fn each_owner_a_start_can_state_reads_back_from_its_text() {
    // Each tenure is one its types admit: a generation, and an epoch that an attempt activated.
    let tenure = |generation: u64, epoch: u32| {
        let generation = ShardGeneration::new(generation).expect("premise: a generation");
        let epoch = ActivatedEpoch::new(epoch).expect("premise: an epoch");
        assert!(epoch.is_activated(), "premise: an activated epoch");
        (generation.get(), epoch.get())
    };
    let stated = |endpoint, session| Publisher { endpoint, session };
    let (low, high) = (tenure(1, 2), tenure(4_294_967_294, 4_294_967_292));
    let (narrow, wide) = (tenure(4_294_967_294, 2), tenure(1, 4_294_967_292));
    let owners = [
        ("-:-:-", stated(None, None)),
        ("0:-:-", stated(Some(0), None)),
        ("1:-:-", stated(Some(1), None)),
        (
            "0:00000000000000000000000000000001:1.2",
            stated(Some(0), Some((1, low))),
        ),
        (
            "1:ffffffffffffffffffffffffffffffff:4294967294.4294967292",
            stated(Some(1), Some((u128::MAX, high))),
        ),
        (
            "1:00000000000000000000000000000001:4294967294.2",
            stated(Some(1), Some((1, narrow))),
        ),
        (
            "1:ffffffffffffffffffffffffffffffff:1.4294967292",
            stated(Some(1), Some((u128::MAX, wide))),
        ),
        // A nonce whose low half alone is zero, and one whose high half alone is: the nonce is zero only where all of its 16 bytes are.
        (
            "0:00000000000000010000000000000000:1.2",
            stated(Some(0), Some((1 << 64, low))),
        ),
        (
            "0:0000000000000000ffffffffffffffff:1.2",
            stated(Some(0), Some((u128::from(u64::MAX), low))),
        ),
    ];
    for (text, owner) in owners {
        assert_eq!(owner.text(), text);
        assert_eq!(Publisher::read(text), Some(owner), "{text}");
    }
}

/// An owner's text as the reader took it while it held an endpoint to the bound of the library's driver and to no lower one: an index below [`MAX_PEERS`](crate::net::MAX_PEERS), and every other value as [`Publisher::read`] takes it.
fn read_before(text: &str) -> Option<Publisher> {
    use crate::net::ownership::session_of;
    use crate::storage::Session;
    let mut values = text.split(':');
    let (endpoint, nonce, tenure) = (values.next()?, values.next()?, values.next()?);
    if values.next().is_some() {
        return None;
    }
    let endpoint = match endpoint {
        "-" => None,
        endpoint => {
            let held = |endpoint: &u32| (*endpoint as usize) < crate::net::MAX_PEERS;
            Some(number(endpoint).filter(held)?)
        }
    };
    let session = match (nonce, tenure) {
        ("-", "-") => None,
        (nonce, tenure) => {
            let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
            let digits = nonce.len() == 32 && nonce.bytes().all(digit);
            let nonce = digits.then(|| u128::from_str_radix(nonce, 16).ok())??;
            let (generation, epoch) = tenure.split_once('.')?;
            let generation = ShardGeneration::new(number(generation)?)?;
            let epoch = ActivatedEpoch::new(number(epoch)?)?;
            let session = session_of(generation.get() as u32, epoch.get());
            if endpoint.is_none() || !Session::is_activated(session) || nonce == 0 {
                return None;
            }
            Some((nonce, (generation.get(), epoch.get())))
        }
    };
    Some(Publisher { endpoint, session })
}

/// The check's answer to a status whose fill, get, miss and concurrent facts hold, by the rule for its put fact and its pair `session` as that rule stood while the reader was [`read_before`] and an entry's name was read under an event arm alone: an event arm asks two puts, a control holds a status that states no owner, one entry, or two owners that show no change, and an event arm holds two entries that name the last two puts in their order, each owner read whole, as the arm asks them, the later tenure above the earlier one. A first hit beside the pair, and a key that no program states, changed no answer.
fn judged_before(told: &str, arm: Arm) -> Option<&'static str> {
    let facts = pairs(told);
    let puts: Vec<&str> = facts["put"].split(',').collect();
    if arm != Arm::Control && puts.len() < 2 {
        return Some("check:put");
    }
    let refused = Some("check:session");
    let control = refused.filter(|_| arm != Arm::Control);
    let Some(session) = facts.get("session") else {
        return control;
    };
    let stated = |entry: &str| {
        let (put, owner) = entry.split_once(':')?;
        Some((format!("{put}:Published"), read_before(owner)?))
    };
    let stated: Option<Vec<(String, Publisher)>> = session.split(',').map(stated).collect();
    let (before, later) = match stated.as_deref() {
        Some([_]) => return control,
        Some([before, later]) => (before, later),
        _ => return refused,
    };
    let unchanged = !before.1.changed(later.1);
    let Some((was, now)) = before.1.whole().zip(later.1.whole()) else {
        return (arm != Arm::Control || !unchanged).then_some("check:session");
    };
    let named = puts.ends_with(&[before.0.as_str(), later.0.as_str()]);
    let (held, above) = match arm {
        Arm::Control => (unchanged, true),
        Arm::Restart => (named && now.0 == was.0 && now.1 != was.1, now.2 > was.2),
        Arm::Takeover => (named && now.0 != was.0, now.2 > was.2),
    };
    match (held, above) {
        (false, _) => refused,
        (true, false) => Some("check:tenure"),
        (true, true) => None,
    }
}

/// The check over a table of statuses, each read by the rule for the put fact and the pair `session` as it stood ([`judged_before`]) and by the rule as it is. The rule as it is reads an endpoint only below the two that a start's words name at the most; holds the entries of the pair to the puts under every arm, so that they number the puts, two at the most, and name the last puts in their order; passes a first hit only beside two owners that show a change; and reads no status that holds a key outside the ones a program states. No status that the earlier rule refuses passes. A row that the table does not mark gets the answer it got, under each arm, and a marked one that passed before answers the code beside it, `check:session`, or `check:status` for a key: the case holds the statuses that passed and fail now to the list written at its end, each with the arm it passed under.
///
/// The statuses are formed here over one put or two of the seed's cycle, `100.10` and `101.10`, with the owner boot nonces `a0..a0` and `a1..a1`. The unmarked rows: no owner stated; one owner twice; a restart, at endpoint 0 and at endpoint 1; a takeover, to the next generation and, inside the generation `1`, from `1.2` to `1.4`; the same takeover to `1.3`, which no READY names; a restart to a lower tenure; endpoints with no session read, two that differ, one twice, and none; the last put's entry alone over one put; a takeover by endpoint 65,535; three entries; two pairs that an event arm refused before for their names, a takeover that names another put and a restart in the other order; a restart, a takeover and two endpoints with no session read, each with a first hit beside it; and one owner twice beside the rows of `peers`. The marked rows, by their names first: the last put's entry alone over two puts; one owner twice in the other order, with a first entry that bears no name, and over one put; one entry with no name, one of a put the status does not hold, and one of the put before the last; and one endpoint twice with no session read, in the other order. Then by their endpoint: a takeover by endpoint 2 and by endpoint 65,534, and from endpoint 2; a restart at endpoint 2; one owner twice at endpoint 2, with its session and with none; one put at endpoint 65,534, and one at endpoint 2 with no session; and a restart at endpoint 65,534 to a lower tenure, which answered `check:tenure` and answers `check:session`. Then by a first hit beside owners that show no change: one owner twice, one endpoint twice with no session read, one put, and no owner stated. Last, by a key that no program states, beside one owner twice and beside a restart.
///
/// The case rejects the rule as it stood, a judge that reads the names under an event arm alone or counts no entries against the puts, one that takes the later tenure above the earlier one only at a higher generation, one that passes a first hit wherever a control holds, a reader that holds an endpoint to the driver's bound, and one that takes any key.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn the_check_holds_each_entry_of_a_session_to_a_put_and_an_endpoint_to_a_start_s_two_and_passes_nothing_it_refused_before()
 {
    let (a, b) = ("a0".repeat(16), "a1".repeat(16));
    let (first, second) = (
        reading(100, SEED + CYCLE, 30_000),
        reading(101, SEED + CYCLE, 30_000),
    );
    // A status of `puts` puts, one or two, each object read whole, with `session` as its pair where the row states one, and with the pairs of `beside`.
    let told = |puts: usize, session: Option<String>, beside: &[(&'static str, &'static str)]| {
        let mut status = status(4, 100);
        if puts == 2 {
            status.insert("put", "100.10:Published,101.10:Published".to_owned());
            status.insert("get", format!("{},{first},{second}", filled().join(",")));
        }
        if let Some(session) = session {
            status.insert("session", session);
        }
        for (key, value) in beside {
            status.insert(*key, (*value).to_owned());
        }
        line(&status)
    };
    let pair = |before: &str, later: &str| Some(format!("100.10:{before},101.10:{later}"));
    let turned = |before: &str, later: &str| Some(format!("101.10:{before},100.10:{later}"));
    let (was, third) = (format!("0:{a}:1.2"), format!("2:{a}:1.2"));
    let (restarted, taken) = (format!("0:{b}:2.2"), format!("1:{b}:2.2"));
    // A row: its label, its count of puts, its pair, and whether the rule as it is turns it down where the earlier one passed it.
    let rows: Vec<(&str, usize, Option<String>, bool)> = vec![
        ("no owner stated", 2, None, false),
        ("one owner twice", 2, pair(&was, &was), false),
        ("a restart", 2, pair(&was, &restarted), false),
        (
            "a restart at endpoint 1",
            2,
            pair(&format!("1:{a}:1.2"), &taken),
            false,
        ),
        ("a takeover", 2, pair(&was, &taken), false),
        (
            "a takeover inside one generation",
            2,
            pair(&was, &format!("1:{b}:1.4")),
            false,
        ),
        (
            "a takeover to an odd epoch",
            2,
            pair(&was, &format!("1:{b}:1.3")),
            false,
        ),
        (
            "a restart to a lower tenure",
            2,
            pair(&restarted, &was),
            false,
        ),
        (
            "two endpoints, no session read",
            2,
            pair("0:-:-", "1:-:-"),
            false,
        ),
        (
            "one endpoint twice, no session read",
            2,
            pair("0:-:-", "0:-:-"),
            false,
        ),
        ("nothing read", 2, pair("-:-:-", "-:-:-"), false),
        (
            "the last put alone, over one put",
            1,
            Some(format!("100.10:{was}")),
            false,
        ),
        (
            "the last put alone, over two puts",
            2,
            Some(format!("101.10:{was}")),
            true,
        ),
        (
            "a takeover by endpoint 65535",
            2,
            pair(&was, &format!("65535:{b}:2.2")),
            false,
        ),
        (
            "three entries",
            2,
            Some(format!("100.10:{was},101.10:{was},101.10:{was}")),
            false,
        ),
        (
            "a takeover that names another put",
            2,
            Some(format!("100.10:{was},102.10:{taken}")),
            false,
        ),
        (
            "a restart in the other order",
            2,
            turned(&was, &restarted),
            false,
        ),
        (
            "one owner twice in the other order",
            2,
            turned(&was, &was),
            true,
        ),
        (
            "one owner twice, the first entry with no name",
            2,
            Some(format!(":{was},101.10:{was}")),
            true,
        ),
        ("one owner twice over one put", 1, pair(&was, &was), true),
        ("one entry with no name", 1, Some(format!(":{was}")), true),
        (
            "one entry of a put the status does not hold",
            1,
            Some(format!("101.10:{was}")),
            true,
        ),
        (
            "one entry of the put before the last",
            2,
            Some(format!("100.10:{was}")),
            true,
        ),
        (
            "one endpoint twice, no session read, in the other order",
            2,
            turned("0:-:-", "0:-:-"),
            true,
        ),
        (
            "a takeover by endpoint 2",
            2,
            pair(&was, &format!("2:{b}:2.2")),
            true,
        ),
        (
            "a takeover by endpoint 65534",
            2,
            pair(&was, &format!("65534:{b}:2.2")),
            true,
        ),
        ("a takeover from endpoint 2", 2, pair(&third, &taken), true),
        (
            "a restart at endpoint 2",
            2,
            pair(&third, &format!("2:{b}:2.2")),
            true,
        ),
        (
            "one owner twice at endpoint 2",
            2,
            pair(&third, &third),
            true,
        ),
        (
            "endpoint 2 twice, no session read",
            2,
            pair("2:-:-", "2:-:-"),
            true,
        ),
        (
            "one put at endpoint 65534",
            1,
            Some(format!("100.10:65534:{a}:1.2")),
            true,
        ),
        (
            "one put at endpoint 2, no session read",
            1,
            Some("100.10:2:-:-".to_owned()),
            true,
        ),
        (
            "a restart at endpoint 65534 to a lower tenure",
            2,
            pair(&format!("65534:{b}:2.2"), &format!("65534:{a}:1.2")),
            true,
        ),
    ];
    // The rows above state no pair beside their owners, and a marked one answers `check:session`. The rows below state one: a first hit, the rows of `peers`, which the C program's start states, or a key that no program states. Each names the code it answers where the earlier rule passed it, or none where it is answered as before.
    type Beside = &'static [(&'static str, &'static str)];
    let plain = |(label, puts, session, marked): (&'static str, usize, Option<String>, bool)| {
        let none: Beside = &[];
        (
            label,
            puts,
            session,
            none,
            marked.then_some("check:session"),
        )
    };
    let (hit, stray, rows_of_peers): (Beside, Beside, Beside) =
        (&[("first_hit_us", "1500")], &[("x", "1")], &[("peers", "")]);
    let (by_session, by_status) = (Some("check:session"), Some("check:status"));
    type Stating = (
        &'static str,
        usize,
        Option<String>,
        Beside,
        Option<&'static str>,
    );
    let stating: Vec<Stating> = vec![
        (
            "a restart, with a first hit",
            2,
            pair(&was, &restarted),
            hit,
            None,
        ),
        (
            "a takeover, with a first hit",
            2,
            pair(&was, &taken),
            hit,
            None,
        ),
        (
            "two endpoints, no session read, with a first hit",
            2,
            pair("0:-:-", "1:-:-"),
            hit,
            None,
        ),
        (
            "one owner twice, with a first hit",
            2,
            pair(&was, &was),
            hit,
            by_session,
        ),
        (
            "one endpoint twice, no session read, with a first hit",
            2,
            pair("0:-:-", "0:-:-"),
            hit,
            by_session,
        ),
        (
            "the last put alone, over one put, with a first hit",
            1,
            Some(format!("100.10:{was}")),
            hit,
            by_session,
        ),
        (
            "no owner stated, with a first hit",
            2,
            None,
            hit,
            by_session,
        ),
        (
            "one owner twice, with the rows of peers",
            2,
            pair(&was, &was),
            rows_of_peers,
            None,
        ),
        (
            "one owner twice, with a key that no program states",
            2,
            pair(&was, &was),
            stray,
            by_status,
        ),
        (
            "a restart, with a key that no program states",
            2,
            pair(&was, &restarted),
            stray,
            by_status,
        ),
    ];
    let mut narrowed = Vec::new();
    for (label, puts, session, beside, mark) in rows.into_iter().map(plain).chain(stating) {
        let text = told(puts, session, beside);
        for arm in [Arm::Control, Arm::Restart, Arm::Takeover] {
            let earlier = judged_before(&text, arm);
            let checked = check(Some(&text), SEED, CYCLE, (4, 100), arm);
            assert!(
                earlier.is_none() || checked.is_some(),
                "a status refused before passes under {arm:?}: {label}, {text}"
            );
            if mark.is_none() {
                assert_eq!(checked, earlier, "as before under {arm:?}: {label}");
            } else if earlier.is_none() {
                assert_eq!(checked, mark, "{arm:?}: {label}");
                narrowed.push((label, arm));
            }
        }
    }
    // The answers of the unmarked rows that the two arms of an owner change rest on, written out: a control, a restart and a takeover each pass their own status and fail the two others', and the takeover inside one generation passes.
    let own = |session: Option<String>, arm: Arm| {
        check(Some(&told(2, session, &[])), SEED, CYCLE, (4, 100), arm)
    };
    for arm in [Arm::Control, Arm::Restart, Arm::Takeover] {
        let refused = |held: Arm| (arm != held).then_some("check:session");
        assert_eq!(own(pair(&was, &was), arm), refused(Arm::Control));
        assert_eq!(own(pair(&was, &restarted), arm), refused(Arm::Restart));
        assert_eq!(own(pair(&was, &taken), arm), refused(Arm::Takeover));
        let within = pair(&was, &format!("1:{b}:1.4"));
        assert_eq!(own(within, arm), refused(Arm::Takeover));
    }
    // Each status that passed and fails now, with the arm it passed under.
    let (control, restart, takeover) = (Arm::Control, Arm::Restart, Arm::Takeover);
    let expected = [
        ("the last put alone, over two puts", control),
        ("one owner twice in the other order", control),
        ("one owner twice, the first entry with no name", control),
        ("one owner twice over one put", control),
        ("one entry with no name", control),
        ("one entry of a put the status does not hold", control),
        ("one entry of the put before the last", control),
        (
            "one endpoint twice, no session read, in the other order",
            control,
        ),
        ("a takeover by endpoint 2", takeover),
        ("a takeover by endpoint 65534", takeover),
        ("a takeover from endpoint 2", takeover),
        ("a restart at endpoint 2", restart),
        ("one owner twice at endpoint 2", control),
        ("endpoint 2 twice, no session read", control),
        ("one put at endpoint 65534", control),
        ("one put at endpoint 2, no session read", control),
        ("one owner twice, with a first hit", control),
        (
            "one endpoint twice, no session read, with a first hit",
            control,
        ),
        (
            "the last put alone, over one put, with a first hit",
            control,
        ),
        ("no owner stated, with a first hit", control),
        (
            "one owner twice, with a key that no program states",
            control,
        ),
        ("a restart, with a key that no program states", restart),
    ];
    assert_eq!(narrowed, expected);
}

/// A runtime over the simulated link whose session serves, with a table and an owner's store that hold the fill set's largest object.
fn roomy(gate: &Arc<Gate>) -> Runtime {
    let mut config = link_config();
    (config.metadata_cap, config.body_cap) = (METADATA, BODY_CAP);
    // The client states a session slot cap of two, inside the share the link's owner gives one peer, so at most two requests are live at the owner at once and further requests wait in the runtime's entries.
    config.clients[0].caps.slots = 2;
    link_up_over(config, None, gate, Custody::Lent)
}

/// Drops `runtime` on a thread and waits for the drop's return inside the bound of [`stop_returned`]: the end of a case that left a request a turn had started without its owner's answer, by an owner that takes no turn or by a step's limit that cut the request. The case holds no completion there, and an entry of the table can still be in use. Where a wait ended the request at its limit behind the turn that started it, the table wrote the terminal, and the polling thread owes the terminal and the retirement until a turn behind the limit reports them; a request that expired in its entry, ahead of any turn that would start it, leaves the polling thread nothing to report. Where the driver ended the request, the retirement stands for a later turn while the engine keeps the request: a get until its CANCEL has left, and a put while the device holds one of its source slots. The drop joins the polling thread, so a stop that met such an entry and did not return would hang a case that dropped its runtime on its own thread, and with it the test program ahead of its report of the failed cases; on this thread it fails the case at the bound.
fn dropped(gate: &Gate, runtime: Runtime) {
    stop_returned(gate, thread::spawn(move || drop(runtime)));
}

/// The reply of `service` to the step `line` names.
fn step(service: &mut Service, handle: &Handle, line: &str) -> String {
    match service.answer(Ask::of(line).expect("a request's line"), handle) {
        Answer::Reply(reply) => reply,
        Answer::Stop(_) => panic!("{line} asks for no stop"),
    }
}

/// The state directory `state`, held open as a start holds its own.
fn held(state: &Path) -> HeldDirectory {
    HeldDirectory::open(state).expect("the state directory opens")
}

/// The rule of owner a word holds its socket to: root and the user of the case's thread.
fn rule() -> Trusted {
    super::super::trust().expect("the rule of owner")
}

fn asked(state: &Path, trusted: Trusted, line: &str, wait: Duration) -> Result<String, String> {
    super::asked(&held(state), state, trusted, line, wait)
}

/// What a case of this module that dials, through [`asked`] or [`dialed`], holds from its first line to its end. A dial leaves its connect thread's handle in [`CONNECTS`] for a later dial to join, so the last dials of a process leave threads that are ended and unjoined at the process's exit; the guard's drop waits for the connect threads in the list to end and joins them. Without it the ThreadSanitizer step of `scripts/rust-lane.sh`, which runs the cases under `native::hosted::` and fails on any report, reports such a thread as leaked.
///
/// The guard is declared first, so it drops last, behind the case's listener: a connect its dials left waiting has ended or is ending by then. The wait ends at the cases' deadline all the same, a thread still inside its connect then stays in the list unjoined, and the drop does not panic, so a case that failed reports its own failure.
struct Dials;

impl Drop for Dials {
    fn drop(&mut self) {
        let _ = reaches(|| CONNECTS.unfinished() == 0);
        CONNECTS.join_finished(forget_payload);
    }
}

/// Sets a service's stop flag as it goes. A scope's body holds one, so a body that fails stops its service ahead of the scope's join and the case reports its failure.
struct Stops<'a>(&'a AtomicBool);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The pairs of a reply's line behind its first word, by their key.
fn pairs(reply: &str) -> BTreeMap<&str, &str> {
    let pairs = reply.split(' ').skip(1);
    pairs.filter_map(|pair| pair.split_once('=')).collect()
}

/// The entry of the pair `session` for a put of the object `name` that endpoint 0 published under the session its row holds at this call, formed here from the row: the name, the endpoint, the owner boot nonce as 32 hexadecimal digits, and the tenure's generation and epoch.
fn stated(handle: &Handle, name: &str) -> String {
    let active = handle.peer().and_then(|row| row.session.active);
    let active = active.expect("endpoint 0 holds a session");
    let nonce: String = (active.owner_nonce.iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let tenure = active.tenure;
    format!(
        "{name}:0:{nonce}:{}.{}",
        tenure.generation.get(),
        tenure.epoch.get()
    )
}

/// A service that ran each step of the sequence through `handle`, beside the link's owner, each with a reply of `ok`: a served start as it stands ahead of an owner change.
fn warmed(handle: &Handle) -> Service {
    let mut service = Service::default();
    let steps = [
        "fill --seed 7 --limit-ms 30000",
        "put --seed 7 --cycle 3 --place 0 --limit-ms 30000",
        "get --seed 7 --limit-ms 30000",
        "miss --seed 7 --limit-ms 30000",
        "concurrent-gets --seed 7 --threads 4 --gets 100 --limit-ms 30000",
    ];
    for line in steps {
        let reply = step(&mut service, handle, line);
        assert!(reply.starts_with("ok "), "{line}: {reply}");
    }
    service
}

/// Arms, for the calling thread's next put that ends `Published`, the act of an owner replaced behind that put's reply and ahead of the word's second read of the rows: the owner is relaunched at shard generation 2, and gets of a key nothing holds draw the READY of its successor, until endpoint 0's row counts an activation beyond the one it counts at this call. With no `limit` the act ends there. With one it waits until `limit` has passed on the runtime's clock since it began, so that a put of that limit has no time left behind it, and then arms [`READ`] to fail the case on any further read of the rows: a word that makes a further attempt behind its limit reads them.
fn replaced_behind_the_reply(gate: &Arc<Gate>, handle: &Handle, limit: Option<Duration>) {
    let row = handle.peer().expect("a turn has finished");
    let (taken, shard) = (row.session.activations, row.session.active.unwrap().shard);
    let (relaunched, asking) = (Arc::clone(gate), handle.clone());
    PUBLISHED.set(Some(Box::new(move || {
        let began_us = asking.now_us();
        ordered(&relaunched, Order::Relaunch(shard.get(), 2));
        let began = Instant::now();
        while asking.peer().map(|row| row.session.activations) == Some(taken) {
            assert!(began.elapsed() < PROMPT, "the successor's READY comes");
            let deadline_us = asking.now_us() + 1_000_000;
            if let Ok(get) = asking.get([0xEE; 32], asking.now_us(), deadline_us) {
                drop(asking.wait(get.ticket));
            }
        }
        let Some(limit) = limit else {
            return;
        };
        while asking.now_us() < began_us + limit.as_micros() as u64 {
            thread::sleep(Duration::from_millis(1));
        }
        let further = || panic!("the word reads its rows behind its put's limit");
        READ.set(Some(Box::new(further)));
    })));
}

/// The sequence over a loopback, through the service's steps and the public handle beside an owner on the simulated link: the fill set and one further object are published, a get returns each object's exact bytes, the absent key is missing, and 100 gets from 4 threads each complete; every step's reply reads `ok` with the fact this file derives, and the check holds the service's status, which states the put's owner beside the five facts: endpoint 0 under the boot nonce and the tenure of the link's owner, as that endpoint's row holds them. The threaded step runs with real threads over clones of the handle.
///
/// Then a wrong read is planted: other bytes are put under the second object's key, the next `get` fails with `check:get`, and the check of the status gives the same code.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_steps_pass_over_a_loopback_and_a_planted_wrong_read_fails_the_get_and_the_check() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let mut expected = status(4, 100);
    let steps = [
        ("fill --seed 7 --limit-ms 30000", "fill"),
        ("put --seed 7 --cycle 3 --place 0 --limit-ms 30000", "put"),
        ("get --seed 7 --limit-ms 30000", "get"),
        ("miss --seed 7 --limit-ms 30000", "miss"),
        (
            "concurrent-gets --seed 7 --threads 4 --gets 100 --limit-ms 30000",
            "concurrent",
        ),
    ];
    for (line, fact) in steps {
        let reply = step(&mut service, &handle, line);
        assert!(reply.starts_with("ok "), "{line}: {reply}");
        assert_eq!(pairs(&reply)[fact], expected[fact], "{line}");
        assert!(pairs(&reply).contains_key("us"), "{line}: {reply}");
    }
    expected.insert("session", stated(&handle, "100.10"));
    let told = step(&mut service, &handle, "status");
    assert_eq!(told, self::line(&expected));
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        None
    );

    // The plant: the third object's bytes under the second object's key, at a later version.
    let (key, _) = derived(2, SEED, BODIES[1]);
    let (_, other) = derived(3, SEED, BODIES[1]);
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(&other), "the planted object fits");
    let deadline_us = handle.now_us() + 30_000_000;
    let put = lent.put(key, 2, 48, BODIES[1] as u32, 60_000, 0, deadline_us);
    let Taken::Done(put) = handle.wait(put.expect("the table takes the put").ticket) else {
        panic!("the planted put ends");
    };
    assert_eq!(put.outcome(), Outcome::Published, "the plant is published");
    drop(put);
    let reply = step(&mut service, &handle, "get --seed 7 --limit-ms 30000");
    assert!(reply.starts_with("failed code=check:get "), "{reply}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:get")
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// THE WORDS HOLD NO REQUEST LOGIC and WHAT A STEP PASSES ON, behind an owner change: the word `put` puts again until an owner publishes, the `get` behind it passes over what a cold owner misses, and the check's arm `restart` holds the status. A service runs every step beside the link's owner; that owner is then relaunched at its address, from another boot nonce, at shard generation 2 and over an empty store; and the same service over the same runtime runs a second `put` and a `get`.
///
/// No owner holds the session that the second put's first attempt goes out on, so that attempt publishes nothing: the reply reads `ok` with two attempts or more, where a word that ends at its first ending reads `failed`. The `get` reads `ok` though the relaunched owner misses the fill set and the first put's object, where a `get` that asks every object exact fails, and its last reading is the second put's object, whole. The status states both puts' owners, each formed here from endpoint 0's row, as it read ahead of the relaunch and as it reads behind the second put, and a first hit no shorter than the one rest that stands between its two attempts and no longer than the case's own clock reads around the two steps. The check holds that status under `restart` alone: `takeover` asks another endpoint, and a control refuses two owners that differ. A third `put` clears the first hit, and the status then states none.
///
/// The status states the second put's owner wherever the successor's READY falls, since the step's limit of 30 s leaves time for a later attempt under the successor's session. Where that READY falls between one of the word's reads of the rows and the table's taking of that read's submit, the attempt that publishes holds two readings that differ, and the word puts again until one attempt holds the successor's session at both: the case below plants that READY.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_behind_a_relaunched_owner_is_put_again_until_it_publishes_and_the_restart_arm_holds_the_status()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    let active = handle.peer().and_then(|row| row.session.active);
    let shard = active.expect("endpoint 0 holds a session").shard;
    ordered(&gate, Order::Relaunch(shard.get(), 2));

    let began_us = handle.now_us();
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 1 --limit-ms 30000",
    );
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 2, "the first attempt found no owner: {put}");
    let get = step(&mut service, &handle, "get --seed 7 --limit-ms 30000");
    let ended_us = handle.now_us();
    assert!(get.starts_with("ok "), "{get}");
    let last = pairs(&get)["get"].rsplit(',').next();
    assert_eq!(last, Some(reading(101, SEED + CYCLE, 30_000).as_str()));

    let told = step(&mut service, &handle, "status");
    let both = format!("{before},{}", stated(&handle, "101.10"));
    assert_eq!(pairs(&told)["session"], both);
    let first_hit_us: u64 = pairs(&told)["first_hit_us"].parse().expect("a time");
    // Two attempts stand in the first hit, and one rest between them.
    assert!(
        (5_000..=ended_us - began_us).contains(&first_hit_us),
        "{first_hit_us} against {began_us} to {ended_us}"
    );
    let checked = |arm| check(Some(&told), SEED, CYCLE, (4, 100), arm);
    assert_eq!(checked(Arm::Restart), None, "{told}");
    assert_eq!(checked(Arm::Takeover), Some("check:session"));
    assert_eq!(checked(Arm::Control), Some("check:session"));
    // A further put clears the first hit: the status then holds none.
    let further = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 2 --limit-ms 30000",
    );
    assert!(further.starts_with("ok put=102.10:Published "), "{further}");
    let told = step(&mut service, &handle, "status");
    assert!(!pairs(&told).contains_key("first_hit_us"), "{told}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// THE WORDS HOLD NO REQUEST LOGIC, where a session is activated inside a submit of the word `put`: the word puts again behind an attempt that published under a session it did not read, and states the owner of the attempt that holds one session at both of its reads, so the start sees the owner change. The owner is relaunched as in the case above, and its successor takes no turn: the word's first attempt draws no answer, and no READY comes ahead of the word's next read of the rows. Behind that read and ahead of its submit the successor takes its turns, and the case waits until endpoint 0's row holds its READY. The submit is then taken under the successor's session and published, behind a read of the rows that holds no activation beyond the first owner's.
///
/// The `get` behind the put reads `ok` over the five objects that the cold successor misses, the status states both puts' owners, each formed here from endpoint 0's row, and the check holds that status under `restart`. The put's reply counts three attempts or more: the one that no owner answered, the one whose session was not read, and one behind it.
///
/// The case rejects a word that ends at its first attempt that published, whatever it read of that attempt's session: its status states `101.10:0:-:-`, its service saw no owner change, and its `get` reads `failed` with `check:get` over five objects `Missing` of six.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_whose_session_was_activated_between_the_read_of_its_row_and_its_submit_is_put_again_and_the_restart_arm_holds_the_status()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    let row = handle.peer().expect("a turn has finished");
    let (taken, shard) = (row.session.activations, row.session.active.unwrap().shard);
    ordered(&gate, Order::Relaunch(shard.get(), 2));
    // The successor takes no turn from here to the plant, so it sends no READY.
    gate.silent.store(true, Ordering::SeqCst);
    // The word's first read of the rows is of the attempt that no owner answers, whose silence opens a session. Behind its next read, once: the successor's turns, and the wait until the client took its READY.
    let (owner, asking, mut first) = (Arc::clone(&gate), handle.clone(), true);
    READ.set(Some(Box::new(move || {
        if std::mem::take(&mut first) || !owner.silent.load(Ordering::SeqCst) {
            return;
        }
        // The premise, read while the successor still takes no turn: the row counts no activation beyond the first owner's behind the word's read of it, so that read counted none.
        let activations = || asking.peer().map(|row| row.session.activations);
        assert_eq!(activations(), Some(taken), "a silent owner sends no READY");
        owner.silent.store(false, Ordering::SeqCst);
        let began = Instant::now();
        while activations() == Some(taken) {
            assert!(began.elapsed() < PROMPT, "the successor's READY comes");
            thread::yield_now();
        }
    })));
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 1 --limit-ms 30000",
    );
    drop(READ.take());
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let silent = gate.silent.load(Ordering::SeqCst);
    assert!(!silent, "the activation fell behind a read of the word");
    let get = step(&mut service, &handle, "get --seed 7 --limit-ms 30000");
    assert!(get.starts_with("ok "), "{get}");
    let last = pairs(&get)["get"].rsplit(',').next();
    assert_eq!(last, Some(reading(101, SEED + CYCLE, 30_000).as_str()));
    let told = step(&mut service, &handle, "status");
    let both = format!("{before},{}", stated(&handle, "101.10"));
    assert_eq!(pairs(&told)["session"], both);
    let checked = check(Some(&told), SEED, CYCLE, (4, 100), Arm::Restart);
    assert_eq!(checked, None, "{told}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 3, "{put}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// THE WORDS HOLD NO REQUEST LOGIC: which endings the word `put` submits again behind by the ending alone, each of the thirteen outcomes written out, in the order of their numbers. By its ending it ends on `Published`, which is its pass and behind which it puts again only where it did not read the attempt's session, and on `Stopped` and `Contained`, behind which the runtime takes no request, and it submits again behind every other one. The case rejects a word that submits behind a stop or a containment.
#[test]
fn the_put_word_submits_again_behind_each_ending_but_published_stopped_and_contained() {
    let endings = [
        (Outcome::Complete, true),
        (Outcome::Missing, true),
        (Outcome::Published, false),
        (Outcome::Acknowledged, true),
        (Outcome::NotStarted, true),
        (Outcome::Failed, true),
        (Outcome::Pressure, true),
        (Outcome::Unknown, true),
        (Outcome::OwnerUnavailable, true),
        (Outcome::Expired, true),
        (Outcome::Cancelled, true),
        (Outcome::Stopped, false),
        (Outcome::Contained, false),
    ];
    for (number, (outcome, submitted_again)) in (1_u8..).zip(endings) {
        assert_eq!(outcome as u8, number, "each outcome once, by its number");
        assert_eq!(again(outcome), submitted_again, "{outcome:?}");
    }
}

/// The session is read ahead of the submit of the request that published and behind its completion, and a status states a session for a put only where that session's owner published it. The link's first owner publishes a second put, and behind its reply, ahead of the word's second read of the rows, that owner is relaunched and a get of the case draws the READY of its successor: the row then holds the session of an owner that published nothing of the put. The put's limit of 1,500 ms ends inside that act, so the word makes no further attempt behind it: from the act's end on, a further read of the rows fails the case. The status states the put's endpoint and no session, so the start saw no change and no arm takes the run for a restart: the check reads `check:session` under `restart`.
///
/// The case rejects a word that states a put's owner from the row behind the reply alone: its status names the successor for a put the first owner published, and its check under `restart` passes the session and the tenure. It rejects as well a word that submits once more behind its limit and then returns the put it kept: that word reads the rows again.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_states_no_session() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    // Behind the second put's reply: the relaunch, gets of a key nothing holds until the client took the successor's READY, the rest of the put's limit, and a failure armed for any further read of the rows.
    replaced_behind_the_reply(&gate, &handle, Some(Duration::from_millis(1_500)));
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 1 --limit-ms 1500",
    );
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    // The premise: the row holds another session than the one that published.
    let behind = stated(&handle, "101.10");
    assert_ne!(behind, before.replacen("100.10", "101.10", 1));
    let told = step(&mut service, &handle, "status");
    let unread = format!("{before},101.10:0:-:-");
    assert_eq!(pairs(&told)["session"], unread, "the row reads {behind}");
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Restart),
        Some("check:session")
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The scene of the case above with time left behind the act: the word `put` puts again behind an attempt that published under a session it did not read, and its status states a session for the put only as the owner of an attempt that this session's owner published. The first owner publishes the second put and is replaced behind its reply, under a limit of 30 s. The reply reads `ok` with two attempts or more. The `get` behind it reads `ok` and returns the put's object whole, since the successor holds what it published, the status states the successor for the put, formed here from endpoint 0's row, and the check holds that status under `restart`.
///
/// The case rejects a word that names the successor from the row behind the reply with no second put: its reply counts one attempt, and the cold successor misses the object, so its `get` reads `failed` with `check:get`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_whose_owner_was_replaced_ahead_of_the_second_read_of_its_row_is_put_again_and_states_the_successor_that_published_it()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    replaced_behind_the_reply(&gate, &handle, None);
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 1 --limit-ms 30000",
    );
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 2, "the first owner's put is put again: {put}");
    let get = step(&mut service, &handle, "get --seed 7 --limit-ms 30000");
    assert!(get.starts_with("ok "), "{get}");
    let last = pairs(&get)["get"].rsplit(',').next();
    assert_eq!(last, Some(reading(101, SEED + CYCLE, 30_000).as_str()));
    // The premise: the row holds another session than the first owner's.
    let successor = stated(&handle, "101.10");
    assert_ne!(successor, before.replacen("100.10", "101.10", 1));
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["session"], format!("{before},{successor}"));
    let checked = check(Some(&told), SEED, CYCLE, (4, 100), Arm::Restart);
    assert_eq!(checked, None, "{told}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The word `put` ends with its last attempt that ended `Published`: an attempt that published stands ahead of each later one that did not. The first owner publishes the second put and is replaced behind its reply, as in the two cases above, and from the word's next read of the rows on the successor takes no turn. The word puts again, no attempt behind the first draws an answer, and the word ends at its limit of 3 s. The reply reads `ok` with the put `Published`, two attempts or more and no `refused` pair, and the status states the put's endpoint and no session.
///
/// The case rejects a word that ends with its last attempt's ending: its reply reads `failed` with `check:put` for a put that an owner published.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_that_published_unread_and_was_then_left_unanswered_replies_with_its_published_attempt() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    let taken = handle.peer().map(|row| row.session.activations);
    replaced_behind_the_reply(&gate, &handle, None);
    // Behind the first read of the rows that counts the successor's READY, the successor takes no turn.
    let (owner, asking) = (Arc::clone(&gate), handle.clone());
    READ.set(Some(Box::new(move || {
        if asking.peer().map(|row| row.session.activations) != taken {
            owner.silent.store(true, Ordering::SeqCst);
        }
    })));
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 1 --limit-ms 3000",
    );
    drop(READ.take());
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    // The premise: the word put again, to a successor that answers nothing.
    assert!(attempts >= 2, "{put}");
    assert!(gate.silent.load(Ordering::SeqCst), "{put}");
    assert!(!pairs(&put).contains_key("refused"), "{put}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["session"], format!("{before},101.10:0:-:-"));
    dropped(&gate, runtime);
}

/// The session is read ahead of the submit of the request that published and behind its completion, and that request can be a later submit than its attempt's first. The runtime starts beside an owner that takes no turn, so no session opens, and the case lends itself every entry of the table: the word's first submit is refused `Busy`, with no session standing. The owner then takes its turns, the client's session becomes active, and the case returns its entries once one more submit was refused behind that activation, so that each submit the table then takes read its rows with the session standing: a later submit of the same attempt is sent under that session and published. The status states the session the put was published under, endpoint 0 with the boot nonce and the tenure of its row, and the reply counts one attempt: the submits that the table refused stand inside it.
///
/// The case rejects a word that reads the rows once, ahead of the first submit alone: that reading holds no session and the reading behind the completion holds one, so that word states `100.10:0:-:-` for a put whose owner the client can name, or puts the object a second time to read its owner and counts two attempts. Behind a takeover an attempt begins so in the gap in which no endpoint of the slot admits a request.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_whose_attempt_began_with_no_session_states_the_session_it_published_under() {
    let gate: Arc<Gate> = Arc::default();
    let mut config = link_config();
    (config.metadata_cap, config.body_cap) = (METADATA, BODY_CAP);
    let entries = config.entries;
    // The owner takes no turn, so the client's opening draws no answer.
    gate.silent.store(true, Ordering::SeqCst);
    let runtime = link_start(config, None, &gate, Custody::Lent).expect("the link starts");
    let handle = runtime.handle();
    let lent: Vec<_> = (0..entries).map(|_| handle.lend()).collect();
    assert!(lent.iter().all(Result::is_ok), "every entry is lent");
    let refused = handle.counters().busy;
    let (put, told) = thread::scope(|scope| {
        let word = scope.spawn(|| {
            let mut service = Service::default();
            let line = "put --seed 7 --cycle 3 --place 0 --limit-ms 30000";
            let put = step(&mut service, &handle, line);
            (put, step(&mut service, &handle, "status"))
        });
        let began = Instant::now();
        // The word's first submit was refused with no session standing.
        while handle.counters().busy == refused {
            assert!(began.elapsed() < PROMPT, "the word's submit is refused");
            thread::yield_now();
        }
        assert_eq!(handle.peer().and_then(|row| row.session.active), None);
        gate.silent.store(false, Ordering::SeqCst);
        while handle.peer().and_then(|row| row.session.active).is_none() {
            assert!(began.elapsed() < PROMPT, "the session becomes active");
            thread::yield_now();
        }
        let refused = handle.counters().busy;
        while handle.counters().busy == refused {
            assert!(began.elapsed() < PROMPT, "a submit is refused again");
            thread::yield_now();
        }
        drop(lent);
        word.join().expect("the word returns")
    });
    assert!(put.starts_with("ok put=100.10:Published "), "{put}");
    assert_eq!(pairs(&put)["attempts"], "1", "{put}");
    assert_eq!(pairs(&told)["session"], stated(&handle, "100.10"), "{told}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// THE WORDS HOLD NO REQUEST LOGIC: a put the owner refuses is submitted again inside the step's limit, and the reply of a word that did not publish names as `refused` the owner's status of its latest attempt that ended `Failed`. The case fences the put's version first, by an acknowledged invalidate of versions 1 to 1 of the object's key, behind which the owner refuses each put of version 1 with status 30, the wire status of a version that an interval of the key holds. Under a limit of 200 ms the word reads `failed` with `check:put`, two attempts or more, and `refused=30`. The case holds the put fact to no ending: the limit can fall inside the last attempt, which then ends undecided and not `Failed`. The case rejects a reply that states no status, and a word that ends at its first refusal.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_the_owner_refuses_is_put_again_and_its_reply_names_the_last_status() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let (key, _) = derived(100, SEED + CYCLE, 30_000);
    let deadline_us = handle.now_us() + 30_000_000;
    let fenced = handle.invalidate(key, 1, 1, handle.now_us(), deadline_us);
    let Taken::Done(fenced) = handle.wait(fenced.expect("the table takes it").ticket) else {
        panic!("the invalidate ends");
    };
    assert_eq!(fenced.outcome(), Outcome::Acknowledged);
    drop(fenced);
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 0 --limit-ms 200",
    );
    assert!(
        put.starts_with("failed code=check:put put=100.10:"),
        "{put}"
    );
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 2, "{put}");
    assert_eq!(pairs(&put).get("refused"), Some(&"30"), "{put}");
    // The limit can fall inside the word's last attempt, whose entry can then still be in use here, as `dropped` states, so the stop runs on a thread and its return is bounded.
    let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
    assert_eq!(report.outcome, Outcome::Stopped);
}

/// THE WORDS HOLD NO REQUEST LOGIC: the reply of a put that did not publish names as `refused` the owner's status of the latest attempt that ended `Failed`, also where an attempt behind it ended undecided. The case fences the put's version as the case above does and holds the polling thread between two turns, so the link moves by the case's steps alone. It steps until the link has taken the word's first put, then submits the same put itself and steps until the owner has refused that one with status 30: the word's put went out first on the same road, so its refusal has come back. With the thread still held the case has the owner take no further turn, and opens the gate. No attempt behind the refused ones draws an answer, and the word ends at its limit of 1,500 ms with an ending the owner did not decide. Its reply reads `failed` with `check:put`, a put fact that is no `Failed`, two attempts or more, and `refused=30`.
///
/// The case rejects a word that names the last attempt's status alone: its reply holds no `refused` pair here.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_refused_and_then_left_unanswered_names_the_status_of_its_latest_refusal() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let (key, _) = derived(100, SEED + CYCLE, 30_000);
    let deadline_us = handle.now_us() + 30_000_000;
    let fence = || handle.invalidate(key, 1, 1, handle.now_us(), deadline_us);
    let Taken::Done(fenced) = handle.wait(fence().expect("the table takes it").ticket) else {
        panic!("the invalidate ends");
    };
    assert_eq!(fenced.outcome(), Outcome::Acknowledged);
    drop(fenced);
    let asked = gate.requests.load(Ordering::SeqCst);
    let shut = gate.stall();
    let put = thread::scope(|scope| {
        let word = scope.spawn(|| {
            let line = "put --seed 7 --cycle 3 --place 0 --limit-ms 1500";
            step(&mut Service::default(), &handle, line)
        });
        let began = Instant::now();
        // The link takes the word's first put: no other request is under way.
        while gate.requests.load(Ordering::SeqCst) == asked {
            assert!(began.elapsed() < PROMPT, "the link takes the word's put");
            gate.step();
        }
        let object = Object::put(SEED, CYCLE, 0);
        let own = lend_put(&handle, object, deadline_us).expect("the table takes it");
        loop {
            gate.step();
            if let Taken::Done(own) = handle.take(own.ticket) {
                assert_eq!((own.outcome(), own.status()), (Outcome::Failed, Some(30)));
                break;
            }
            assert!(began.elapsed() < PROMPT, "the owner refuses the case's put");
        }
        gate.silent.store(true, Ordering::SeqCst);
        drop(shut);
        word.join().expect("the word returns")
    });
    assert!(
        put.starts_with("failed code=check:put put=100.10:"),
        "{put}"
    );
    assert!(!put.contains("put=100.10:Failed "), "{put}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 2, "{put}");
    assert_eq!(pairs(&put).get("refused"), Some(&"30"), "{put}");
    dropped(&gate, runtime);
}

/// WHAT A STEP PASSES ON: the service takes a put published by another endpoint than the put before it as the first from an owner change on, whatever was read of the two sessions, as the check does. Over a loopback the owner holds the second of two put objects, as a standby holds what was put behind its takeover. First the fixture of before, a fill set that nobody filled: a service that kept the first put under an owner read whole at endpoint 0 and then the second with no session read, at endpoint 1 or at endpoint 0, misses the whole set in its `get` and fails with `check:get`. While a service kept no fills, the `get` behind the put at endpoint 1 passed there. Then each service fills the set first, by its step `fill`, and the miss of the first put's object tells the two apart. A service that kept the second put at endpoint 1 passes the `Missing` of the first object in its `get`, and its status states `first_hit_us`. At one endpoint a session that was not read shows no change: a service that kept the second at endpoint 0 with no session read fails the same `get` with `check:get` and states no first hit. The change that the first service saw leaves the fill set its miss: the set's first object is then taken away, and the `get` passes, since the session of its last put was not read and the order of the steps then decides, in which the fill stands ahead of that put.
///
/// The case rejects a service that sees a change only between two owners read whole, whose `get` reads `check:get` behind a takeover whose session was not read; one that takes any two owners that differ as a change; one that passes a miss of a fill set that it never put; and one that holds a fill object to exact reads behind a put whose session it did not read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_at_another_endpoint_is_kept_as_an_owner_change_whatever_was_read_of_its_session() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let (first, second) = (Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1));
    let deadline_us = handle.now_us() + 30_000_000;
    let published = settled(&handle, deadline_us, || {
        lend_put(&handle, second, deadline_us)
    });
    assert!(is(&published, Outcome::Published), "the owner holds it");
    drop(published);
    let whole = Publisher {
        endpoint: Some(0),
        session: Some((0xa0, (1, 2))),
    };
    // A service that kept the two puts, the second at `endpoint` with no session read, behind its own `fill` where `filled` says so, with the reply of its `get` and its status.
    let served = |filled: bool, endpoint: u32| {
        let unread = Publisher {
            endpoint: Some(endpoint),
            session: None,
        };
        let mut service = Service::default();
        if filled {
            let filled = step(&mut service, &handle, FILLS);
            assert!(filled.starts_with("ok "), "endpoint {endpoint}: {filled}");
        }
        service.kept(first, whole, handle.now_us());
        service.kept(second, unread, handle.now_us());
        let got = step(&mut service, &handle, "get --seed 7 --limit-ms 30000");
        let told = step(&mut service, &handle, "status");
        (service, got, told)
    };
    // The fixture of before: a set that nobody filled.
    for endpoint in [1, 0] {
        let (_, got, _) = served(false, endpoint);
        let unfilled = "failed code=check:get get=1.7:Missing:-,2.7:Missing:-,3.7:Missing:-,4.7:Missing:-,100.10:Missing:-,101.10:Complete:";
        assert!(got.starts_with(unfilled), "endpoint {endpoint}: {got}");
    }
    for (endpoint, passes) in [(0, false), (1, true)] {
        let (mut service, got, told) = served(true, endpoint);
        let code = if passes {
            "ok "
        } else {
            "failed code=check:get "
        };
        assert!(got.starts_with(code), "endpoint {endpoint}: {got}");
        let hit = pairs(&told).contains_key("first_hit_us");
        assert_eq!(hit, passes, "endpoint {endpoint}: {told}");
        if passes {
            // The put that shows the change states no session, so the order of the steps decides: the fill stands ahead of it.
            lost(&handle, 1, SEED);
            let got = step(&mut service, &handle, GETS);
            let missed = "ok get=1.7:Missing:-,2.7:Complete:";
            assert!(got.starts_with(missed), "a put not read: {got}");
        }
    }
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: which gets of the puts a `get` walks may end `Missing` behind an owner change. A put ahead of the change may, where its object stands at no place from the change on. An object that was put ahead of the change and again behind it stands twice in the walk and may miss at neither place: the owner behind the change holds it. The case rejects a rule by place alone, under which `Missing` at the first place and `Complete` at the second pass for one key.
#[test]
fn an_object_put_again_behind_an_owner_change_may_miss_at_no_place_of_the_walk() {
    let (first, second) = (Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1));
    // Two objects and the change at the second: the first may miss.
    assert!(spared(&[first, second], 1, 0));
    assert!(!spared(&[first, second], 1, 1));
    // One object ahead of the change and behind it.
    assert!(!spared(&[first, first], 1, 0));
    assert!(!spared(&[first, first], 1, 1));
    // The first object again behind a change at the third place: the second alone may miss.
    assert!(!spared(&[first, second, first], 2, 0));
    assert!(spared(&[first, second, first], 2, 1));
    assert!(!spared(&[first, second, first], 2, 2));
}

/// The steps `fill` and `get` of [`SEED`], and its `put` at a place.
const FILLS: &str = "fill --seed 7 --limit-ms 30000";
const GETS: &str = "get --seed 7 --limit-ms 30000";

fn puts(place: u8) -> String {
    format!("put --seed 7 --cycle 3 --place {place} --limit-ms 30000")
}

/// Ends the link's owner and starts another at its address over an empty store, at shard generation `generation`, and draws the successor's READY: gets of a key that nothing holds, until endpoint 0's row counts an activation beyond the one it counts at this call.
fn relaunched(gate: &Gate, handle: &Handle, generation: u64) {
    let row = handle.peer().expect("a turn has finished");
    let active = row.session.active.expect("endpoint 0 holds a session");
    ordered(gate, Order::Relaunch(active.shard.get(), generation));
    let began = Instant::now();
    while handle.peer().map(|row| row.session.activations) == Some(row.session.activations) {
        assert!(began.elapsed() < PROMPT, "the successor's READY comes");
        let deadline_us = handle.now_us() + 1_000_000;
        if let Ok(get) = handle.get([0xEE; 32], handle.now_us(), deadline_us) {
            drop(handle.wait(get.ticket));
        }
    }
}

/// Takes object `number` of the fill set of `seed` away from the link's owner, by an invalidate of the one version each put asks, which the owner acknowledges: a get of the object then ends `Missing`, and the owner refuses each later put of it.
fn lost(handle: &Handle, number: u8, seed: u32) {
    let (key, _) = derived(number, seed, BODIES[usize::from(number) - 1]);
    let deadline_us = handle.now_us() + 30_000_000;
    let lost = handle.invalidate(key, 1, 1, handle.now_us(), deadline_us);
    let Taken::Done(lost) = handle.wait(lost.expect("the table takes it").ticket) else {
        panic!("the invalidate ends");
    };
    assert_eq!(lost.outcome(), Outcome::Acknowledged);
}

/// The get fact of a walk of [`SEED`] in which each fill object whose number `missing` holds ended `Missing` and each other returned its bytes, and behind them `puts`, each put's reading as written.
fn walked(missing: &[u8], puts: &[&str]) -> String {
    let read = |(number, whole): (u8, String)| {
        if missing.contains(&number) {
            format!("{number}.{SEED}:Missing:-")
        } else {
            whole
        }
    };
    let fill = (1..).zip(filled()).map(read);
    let puts = puts.iter().map(|put| (*put).to_owned());
    fill.chain(puts).collect::<Vec<_>>().join(",")
}

/// WHAT A STEP PASSES ON, over two owner changes with a `fill` between them: an object of the fill set may end `Missing` where it was put ahead of the latest change the start saw, and must read exact where it was put from that change on. Each step runs through the service beside the link's owner, which is relaunched twice over an empty store, and the check reads the service's own status.
///
/// Behind the first change the one fill stands ahead of it: the cold owner misses the whole set, the word and the check under `restart` pass, and the status states no `fill_exact`, so it is the status of before that fact. A `fill` then publishes the set at that owner, the status names the four objects, and the set's second object is taken away: the `get` fails with `check:get`, and so does the check under `restart`, and under `takeover` over the same status with the last put at endpoint 1. The same status with the fact taken out passes the check, as a status of before does. Behind the second change a `put` shows it, that fill stands ahead of the latest change, the cold owner misses the whole set, both pass, and the fact is gone.
///
/// The case rejects a rule that passes each miss of the fill set once the start saw a change, in the word and in the check; a start that states the fact from its first fill on; and one that holds a fill set exact behind a later change than its fill.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fill_object_may_miss_ahead_of_the_latest_change_the_start_saw_and_not_from_it_on() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let checked = |told: &str, arm| check(Some(told), SEED, CYCLE, (4, 100), arm);
    let (second_put, third_put) = (
        reading(101, SEED + CYCLE, 30_000),
        reading(102, SEED + CYCLE, 30_000),
    );
    let told = step(&mut service, &handle, "status");
    assert!(!pairs(&told).contains_key("fill_exact"), "{told}");

    relaunched(&gate, &handle, 2);
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let cold = step(&mut service, &handle, GETS);
    let missed = walked(&[1, 2, 3, 4], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&cold)["get"], missed);
    assert!(
        cold.starts_with("ok "),
        "a fill ahead of the change: {cold}"
    );
    let told = step(&mut service, &handle, "status");
    assert!(!pairs(&told).contains_key("fill_exact"), "{told}");
    assert_eq!(checked(&told, Arm::Restart), None, "{told}");

    let refill = step(&mut service, &handle, FILLS);
    assert!(refill.starts_with("ok "), "{refill}");
    let warm = step(&mut service, &handle, GETS);
    let whole = walked(&[], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&warm)["get"], whole);
    assert!(warm.starts_with("ok "), "{warm}");
    lost(&handle, 2, SEED);
    let after = step(&mut service, &handle, GETS);
    let lacking = walked(&[2], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&after)["get"], lacking);
    assert!(
        after.starts_with("failed code=check:get "),
        "a fill behind the change: {after}"
    );
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["fill_exact"], "1.7,2.7,3.7,4.7");
    assert_eq!(checked(&told, Arm::Restart), Some("check:get"), "{told}");
    let moved = told.replacen(",101.10:0:", ",101.10:1:", 1);
    assert_ne!(moved, told);
    assert_eq!(checked(&moved, Arm::Takeover), Some("check:get"), "{moved}");
    assert_eq!(checked(&told, Arm::Control), Some("check:session"));
    let unnamed = told.replacen(" fill_exact=1.7,2.7,3.7,4.7", "", 1);
    assert_ne!(unnamed, told);
    assert_eq!(checked(&unnamed, Arm::Restart), None, "{unnamed}");

    relaunched(&gate, &handle, 3);
    let put = step(&mut service, &handle, &puts(2));
    assert!(put.starts_with("ok put=102.10:Published "), "{put}");
    let again = step(&mut service, &handle, GETS);
    let behind = ["100.10:Missing:-", "101.10:Missing:-", &third_put];
    assert_eq!(pairs(&again)["get"], walked(&[1, 2, 3, 4], &behind));
    assert!(again.starts_with("ok "), "behind a later change: {again}");
    let told = step(&mut service, &handle, "status");
    assert!(!pairs(&told).contains_key("fill_exact"), "{told}");
    assert_eq!(checked(&told, Arm::Restart), None, "{told}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: a `fill` that ran at the new owner ahead of the `put` which shows the start the change stands ahead of that put in the order of the steps, and the word `get` passes a miss of its objects, as the program's text grants it. Both owners were read, and the fill's tenure is the put's, so the status names the four objects, and the check refuses the miss. The owner is relaunched, a `fill` publishes the set at its successor, and the status states no `fill_exact`, since the start has seen no change. A `put` there shows the change, and the status names the four objects. The `get` reads the set whole. The set's second object is then taken away: the `get` misses it and passes, and the check under `restart` answers `check:get`. A further `fill`, which the owner refuses the object that was taken away, puts the three others from the change on: the `get` still misses the second object and passes, the set's third object is taken away, and the `get` fails with `check:get`.
///
/// The case rejects a start that reads the order of its steps alone, which names no object of this fill; a word that refuses the miss of an object it put ahead of the put that shows the change; and a start whose `fill` leaves an object that it published as an earlier fill put it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fill_at_the_new_owner_ahead_of_the_put_that_shows_the_change_passes_the_word_and_is_named_for_the_check()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    relaunched(&gate, &handle, 2);
    let refill = step(&mut service, &handle, FILLS);
    assert!(refill.starts_with("ok "), "{refill}");
    let told = step(&mut service, &handle, "status");
    assert!(!pairs(&told).contains_key("fill_exact"), "{told}");
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let second_put = reading(101, SEED + CYCLE, 30_000);
    let warm = step(&mut service, &handle, GETS);
    let whole = walked(&[], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&warm)["get"], whole);
    assert!(warm.starts_with("ok "), "{warm}");

    lost(&handle, 2, SEED);
    let after = step(&mut service, &handle, GETS);
    let lacking = walked(&[2], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&after)["get"], lacking);
    assert!(
        after.starts_with("ok "),
        "a fill ahead of the put that shows the change: {after}"
    );
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["fill_exact"], "1.7,2.7,3.7,4.7");
    let checked = check(Some(&told), SEED, CYCLE, (4, 100), Arm::Restart);
    assert_eq!(checked, Some("check:get"), "{told}");

    let refused = step(&mut service, &handle, FILLS);
    let partly =
        "failed code=check:fill fill=1.7:Published,2.7:Failed,3.7:Published,4.7:Published ";
    assert!(refused.starts_with(partly), "{refused}");
    let got = step(&mut service, &handle, GETS);
    assert_eq!(pairs(&got)["get"], lacking);
    assert!(got.starts_with("ok "), "behind a fill that failed: {got}");
    lost(&handle, 3, SEED);
    let got = step(&mut service, &handle, GETS);
    let both = walked(&[2, 3], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], both);
    assert!(
        got.starts_with("failed code=check:get "),
        "a fill from the change on: {got}"
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: a fill that was put from the change on stays held to exact reads through the steps behind it that show no change. Behind an owner change that a `put` showed, a `fill` publishes the set at the successor, and the set's second object is taken away: the `get` fails with `check:get`. It goes on failing behind a further `put` at the unchanged owner, behind a `fill` that fails on the object that was taken away, and behind a `fill` of another seed that fails.
///
/// The case rejects a start that keeps a mark of its last whole fill, and not each object: each of the three steps is one at which such a start changes its answer.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fill_from_the_change_on_stays_held_behind_a_put_a_fill_that_failed_and_another_seed_s_fill() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    relaunched(&gate, &handle, 2);
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let refill = step(&mut service, &handle, FILLS);
    assert!(refill.starts_with("ok "), "{refill}");
    lost(&handle, 2, SEED);
    let (second_put, third_put) = (
        reading(101, SEED + CYCLE, 30_000),
        reading(102, SEED + CYCLE, 30_000),
    );
    let held = |behind: &str, service: &mut Service, puts: &[&str]| {
        let after = step(service, &handle, GETS);
        assert_eq!(pairs(&after)["get"], walked(&[2], puts), "{behind}");
        assert!(
            after.starts_with("failed code=check:get "),
            "{behind}: {after}"
        );
    };
    let two = ["100.10:Missing:-", second_put.as_str()];
    let three = ["100.10:Missing:-", second_put.as_str(), third_put.as_str()];
    held("behind the fill", &mut service, &two);
    let unmoved = step(&mut service, &handle, &puts(2));
    assert!(unmoved.starts_with("ok put=102.10:Published "), "{unmoved}");
    held("behind a put at the unchanged owner", &mut service, &three);
    let refused = step(&mut service, &handle, FILLS);
    let partly = "failed code=check:fill fill=1.7:Published,2.7:Failed,";
    assert!(refused.starts_with(partly), "{refused}");
    held("behind a fill that failed", &mut service, &three);
    lost(&handle, 1, SEED + 1);
    let another = step(&mut service, &handle, "fill --seed 8 --limit-ms 30000");
    let partly = "failed code=check:fill fill=1.8:Failed,2.8:Published,";
    assert!(another.starts_with(partly), "{another}");
    held(
        "behind another seed's fill that failed",
        &mut service,
        &three,
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: an owner that was not read decides nothing, and the order of the steps does. The owner is relaunched between the read of the rows that a `fill` makes ahead of its first submit and that submit, so the fill publishes its four objects at the successor, the first under a session that its two reads of the row state unlike and the three behind it under the successor's. A `put` there shows the start the change. The status names the three objects whose owner was read, under the put's tenure, and not the first. The first object is taken away: the `get` passes, and so does the check under `restart`, which is the limit that one attempt of a fill leaves. The second is taken away: the `get` passes, since the fill stands ahead of the put that shows the change, and the check answers `check:get`, since the status names that object.
///
/// The case rejects a start that names an object whose owner it did not read, which asks more than its record says, and one that names no object of a fill ahead of the put that shows the change, whatever it read of the owners.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_owner_that_was_not_read_decides_nothing_and_the_order_of_the_steps_does() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let (relaunching, asking, mut first) = (Arc::clone(&gate), handle.clone(), true);
    READ.set(Some(Box::new(move || {
        if std::mem::take(&mut first) {
            relaunched(&relaunching, &asking, 2);
        }
    })));
    let refill = step(&mut service, &handle, FILLS);
    drop(READ.take());
    assert!(refill.starts_with("ok "), "{refill}");
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let second_put = reading(101, SEED + CYCLE, 30_000);
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["fill_exact"], "2.7,3.7,4.7", "{told}");

    lost(&handle, 1, SEED);
    let got = step(&mut service, &handle, GETS);
    let first_missed = walked(&[1], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], first_missed);
    assert!(got.starts_with("ok "), "an owner not read: {got}");
    let told = step(&mut service, &handle, "status");
    let checked = |told: &str| check(Some(told), SEED, CYCLE, (4, 100), Arm::Restart);
    assert_eq!(checked(&told), None, "{told}");
    lost(&handle, 2, SEED);
    let got = step(&mut service, &handle, GETS);
    let both = walked(&[1, 2], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], both);
    assert!(got.starts_with("ok "), "an owner read: {got}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(checked(&told), Some("check:get"), "{told}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: a `fill` whose object failed leaves that object as the fill ahead of it put it, and one of its objects that published may not miss. Behind an owner change the successor refuses the set's fourth object, whose one version the case invalidates there, so the `fill` behind the change publishes three objects and fails. The `get` then misses the fourth object and passes: the first owner's fill put it ahead of the change. The status names the three that were published. The second object is taken away, and the `get` fails with `check:get`.
///
/// The case rejects a start whose failed `fill` forgets the fill ahead of it, which fails the first `get` on the fourth object; one that names each object of its last fill; and one that holds a fill whole or not at all, which passes the second `get`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fill_object_that_failed_stays_as_the_fill_ahead_of_it_put_it_and_one_that_published_may_not_miss()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    relaunched(&gate, &handle, 2);
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    lost(&handle, 4, SEED);
    let refill = step(&mut service, &handle, FILLS);
    let partly =
        "failed code=check:fill fill=1.7:Published,2.7:Published,3.7:Published,4.7:Failed ";
    assert!(refill.starts_with(partly), "{refill}");

    let second_put = reading(101, SEED + CYCLE, 30_000);
    let got = step(&mut service, &handle, GETS);
    let fourth = walked(&[4], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], fourth);
    assert!(got.starts_with("ok "), "the failed object: {got}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["fill_exact"], "1.7,2.7,3.7", "{told}");
    lost(&handle, 2, SEED);
    let got = step(&mut service, &handle, GETS);
    let both = walked(&[2, 4], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], both);
    assert!(
        got.starts_with("failed code=check:get "),
        "the published object: {got}"
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: a `get` of a seed that the start never filled passes no miss of a fill object, each seed it filled is kept, and a seed that fell out of the kept ones is read as before the start kept any. The first owner holds the fill sets of seeds 7 and 8, it is relaunched, and a `put` shows the change. The `get` of each of the two seeds misses its whole set and passes. The `get` of seed 9, which no step filled, fails with `check:get`. Six further seeds take a place each, by the service's own record of a `fill` that published nothing, and the three answers stand: eight seeds are kept. A ninth seed takes the place of seed 7, which falls out: its `get` passes as before, and from then on the `get` of seed 9 passes too, since the start cannot tell a seed it never filled from one that fell out.
///
/// The case rejects a start that passes a miss of a fill set it never put while it keeps every seed it filled, one that keeps the seed of its last fill alone, and one that refuses a seed that fell out.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_of_a_seed_the_start_never_filled_passes_no_miss_while_each_seed_it_filled_is_kept() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let of = |word: &str, seed: u32| format!("{word} --seed {seed} --limit-ms 30000");
    let other = step(&mut service, &handle, &of("fill", SEED + 1));
    assert!(other.starts_with("ok "), "{other}");
    relaunched(&gate, &handle, 2);
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let missing = |seed: u32| {
        let missing = (1..=4).map(|number| format!("{number}.{seed}:Missing:-,"));
        format!(
            "get={}100.10:Missing:-,101.10:Complete:",
            missing.collect::<String>()
        )
    };
    let passed = |service: &mut Service, seed: u32| {
        let got = step(service, &handle, &of("get", seed));
        let text = missing(seed);
        assert!(got.contains(&text), "{got}");
        got.starts_with("ok ")
    };
    let answers =
        |service: &mut Service| [SEED, SEED + 1, SEED + 2].map(|seed| passed(service, seed));
    assert_eq!(answers(&mut service), [true, true, false]);
    for seed in 100..106 {
        service.filled(seed, [None; 4]);
    }
    assert_eq!(answers(&mut service), [true, true, false], "eight seeds");
    service.filled(106, [None; 4]);
    assert_eq!(answers(&mut service), [true, true, true], "a ninth seed");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON: an object of a fill set that no `fill` of the start published may not miss. The first owner refuses the set's first object, whose one version the case invalidates there ahead of the start's one `fill`, so that fill publishes three objects and fails. Behind an owner change the status names the first object alone, the cold owner misses the whole set, and the `get` fails with `check:get`. The case then puts the first object at the successor by its own put, and the `get` passes: it reads that object exact and misses the three that the first owner's fill put.
///
/// The case rejects a rule that takes an object that nobody put for one that was put ahead of the change.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_fill_object_that_no_fill_published_may_not_miss() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    // The first owner's session stands once a get of a key that nothing holds ended `Missing`.
    let absent = step(&mut service, &handle, "miss --seed 7 --limit-ms 30000");
    assert!(absent.starts_with("ok "), "{absent}");
    lost(&handle, 1, SEED);
    let partly = step(&mut service, &handle, FILLS);
    let refused =
        "failed code=check:fill fill=1.7:Failed,2.7:Published,3.7:Published,4.7:Published ";
    assert!(partly.starts_with(refused), "{partly}");
    let put = step(&mut service, &handle, &puts(0));
    assert!(put.starts_with("ok put=100.10:Published "), "{put}");
    relaunched(&gate, &handle, 2);
    let put = step(&mut service, &handle, &puts(1));
    assert!(put.starts_with("ok put=101.10:Published "), "{put}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(pairs(&told)["fill_exact"], "1.7", "{told}");

    let second_put = reading(101, SEED + CYCLE, 30_000);
    let cold = step(&mut service, &handle, GETS);
    let missed = walked(&[1, 2, 3, 4], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&cold)["get"], missed);
    assert!(
        cold.starts_with("failed code=check:get "),
        "an object no fill published: {cold}"
    );
    let deadline_us = handle.now_us() + 30_000_000;
    let [held, ..] = Object::fill(SEED);
    let published = settled(&handle, deadline_us, || {
        lend_put(&handle, held, deadline_us)
    });
    assert!(is(&published, Outcome::Published), "the successor holds it");
    drop(published);
    let got = step(&mut service, &handle, GETS);
    let three = walked(&[2, 3, 4], &["100.10:Missing:-", &second_put]);
    assert_eq!(pairs(&got)["get"], three);
    assert!(got.starts_with("ok "), "{got}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// WHAT A STEP PASSES ON, by the service's own record alone and with no runtime: on which ground the status names an object of a fill set, and whether the word passes its miss, by the order of the steps and by the two owners. Each row gives a service one `fill` of seed 7 under an owner, ahead of its two puts or behind them, and two puts whose owners show a change, and asks the ground for the set's first object, whether its miss passes, and what the status names.
///
/// Ahead of the change the word passes the object's miss, whatever the owners. The status names the object there where both owners were read and its tenure is the put's, though the owner boot nonce is another, or a later one; it names none under an earlier tenure, generation first and then epoch, nor where its owner or the put's was not read. From the change on the word refuses the miss and the status names the object, whatever was read. An object that the `fill` did not publish may not miss, and neither may one of a seed that the service never filled. With no change seen no object may miss and no fact is stated.
///
/// The case rejects a status by the order alone, a word that refuses by the owners, a rule that compares two tenures as text or by their epochs first, one that takes two owners that differ for an earlier and a later one, and one that takes an object that nobody put for one put ahead of the change.
#[test]
fn the_order_of_the_steps_excuses_a_fill_object_and_two_owners_read_whole_can_end_the_excuse() {
    let owner = |nonce: u128, tenure: (u64, u32)| Publisher {
        endpoint: Some(0),
        session: Some((nonce, tenure)),
    };
    let unread = Publisher {
        endpoint: Some(0),
        session: None,
    };
    let moved = Publisher {
        endpoint: Some(1),
        session: None,
    };
    let (first, second) = (Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1));
    let (was, last) = (owner(0xa0, (1, 8)), owner(0xa1, (2, 2)));
    let (tenure, since) = (Some(Held::Tenure), Some(Held::Since));
    // The fill's owner, whether the fill stands ahead of the two puts, the last put's owner, the ground on which the status names the object, and whether the word passes its miss.
    let rows = [
        (was, true, last, None, true),
        (owner(0xa0, (1, 4)), true, last, None, true),
        (owner(0xa0, (1, 2)), true, owner(0xa1, (1, 10)), None, true),
        (last, true, last, tenure, true),
        (owner(0xa2, (2, 2)), true, last, tenure, true),
        (owner(0xa2, (3, 2)), true, last, tenure, true),
        (owner(0xa2, (10, 2)), true, last, tenure, true),
        (owner(0xa2, (2, 4)), true, last, tenure, true),
        (unread, true, last, None, true),
        (was, true, moved, None, true),
        (unread, true, moved, None, true),
        (was, false, last, since, false),
        (unread, false, last, since, false),
        (was, false, moved, since, false),
    ];
    for (at, (filled, ahead, last, ground, may)) in rows.into_iter().enumerate() {
        let mut service = Service::default();
        if ahead {
            service.filled(SEED, [Some(filled); 4]);
        }
        service.kept(first, was, 0);
        assert!(!service.excused(SEED, 0), "row {at}: no change is seen");
        assert!(!service.facts.contains_key("fill_exact"), "row {at}");
        service.kept(second, last, 0);
        if !ahead {
            service.filled(SEED, [Some(filled); 4]);
        }
        assert_eq!(service.held(SEED, 0), ground, "row {at}");
        assert_eq!(service.excused(SEED, 0), may, "row {at}");
        let named = service.facts.get("fill_exact").map(String::as_str);
        let names = ground.map(|_| "1.7,2.7,3.7,4.7");
        assert_eq!(named, names, "row {at}");
    }
    // An object that the fill did not publish, beside three that it did, and a seed that was never filled.
    let mut service = Service::default();
    service.filled(SEED, [None, Some(was), Some(was), Some(was)]);
    service.kept(first, was, 0);
    service.kept(second, last, 0);
    let unpublished = Some(Held::Unpublished);
    assert_eq!(service.held(SEED, 0), unpublished);
    assert_eq!(service.held(SEED, 1), None);
    assert_eq!(service.held(SEED + 1, 0), unpublished);
    assert!(!service.excused(SEED, 0) && service.excused(SEED, 1));
    assert!(!service.excused(SEED + 1, 0));
    assert_eq!(service.facts["fill_exact"], "1.7");
}

/// The check's rule for the get fact as it stood while no status named an object of the fill set, over a status of two puts whose every other fact holds: each object `Complete` with its digest, and under an event arm `Missing` with no object at a place of the fill set and at the first put's. `exact` is the walk with each object `Complete`.
fn before(told: &str, arm: Arm, exact: &str) -> Option<&'static str> {
    let names = ["1.7", "2.7", "3.7", "4.7", "100.10"];
    let gets: Vec<&str> = pairs(told)["get"].split(',').collect();
    let holds = |(at, (read, exact)): (usize, (&&str, &str))| {
        let missed = |name: &&str| *read == format!("{name}:Missing:-");
        *read == exact || (arm != Arm::Control && names.get(at).is_some_and(missed))
    };
    let mut walk = gets.iter().zip(exact.split(',')).enumerate();
    let passed = gets.len() == 6 && walk.all(holds);
    (!passed).then_some("check:get")
}

/// The check over a table of statuses, each read by the rule as it stood and by the rule as it is: under an event arm a `Missing` of a fill object passes where the status names the object in no `fill_exact`. A status with no such fact gets the verdict it got before, under each arm and over each walk. A fact of another form than names of the fill set, in the set's order and each once, passes no miss of a fill object. No status that the earlier rule refuses passes, and a control answers each status as before.
///
/// The statuses are formed here: two puts, the first owner at tenure 1.2 and the last put's at 2.2, under `restart` at endpoint 0 and under `takeover` at endpoint 1, and for `control` both puts under the first owner. Each form of the fact stands beside the objects whose miss it leaves: no fact; one name, two, three and four; and the broken forms, which are an empty fact, two names out of their order, a name twice, a name of another seed, a put's name, a fifth name, a name the set does not hold, and a name with an owner behind it. Each stands over seven walks of the fill set: whole, each one object missed, two missed, and all four.
///
/// The case rejects the rule as it stood, a reader that takes a fact it cannot read whole for no fact, and one that reads a name anywhere in the fact's text.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn the_check_passes_a_miss_of_a_fill_object_that_the_status_does_not_name_and_nothing_it_refused_before()
 {
    let (was, new) = ("a0".repeat(16), "a1".repeat(16));
    let early = format!("0:{was}:1.2");
    let (none, each) = ([false; 4], [true; 4]);
    // The fact, and for each object of the set whether its miss passes under an event arm.
    let forms: [(Option<&str>, [bool; 4]); 14] = [
        (None, each),
        (Some("2.7"), [true, false, true, true]),
        (Some("1.7,4.7"), [false, true, true, false]),
        (Some("1.7,2.7,3.7"), [false, false, false, true]),
        (Some("1.7,2.7,3.7,4.7"), none),
        (Some(""), none),
        (Some("2.7,1.7"), none),
        (Some("3.7,3.7"), none),
        (Some("1.8"), none),
        (Some("100.10"), none),
        (Some("1.7,2.7,3.7,4.7,4.7"), none),
        (Some("5.7"), none),
        (Some("1.7:0:a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0:1.2"), none),
        (Some("11.7"), none),
    ];
    let walks: [&[u8]; 7] = [&[], &[1], &[2], &[3], &[4], &[1, 3], &[1, 2, 3, 4]];
    let (first, second) = (
        reading(100, SEED + CYCLE, 30_000),
        reading(101, SEED + CYCLE, 30_000),
    );
    let exact = walked(&[], &[&first, &second]);
    let arms = [
        (Arm::Restart, 0, &new, "2.2", "100.10:Missing:-"),
        (Arm::Takeover, 1, &new, "2.2", "100.10:Missing:-"),
        (Arm::Control, 0, &was, "1.2", first.as_str()),
    ];
    let (mut rows, mut narrowed) = (0, 0);
    for (arm, endpoint, nonce, tenure, put) in arms {
        for (form, excused) in &forms {
            for missing in walks {
                let mut status = status(4, 100);
                status.insert("put", "100.10:Published,101.10:Published".to_owned());
                status.insert("get", walked(missing, &[put, &second]));
                let session = format!("100.10:{early},101.10:{endpoint}:{nonce}:{tenure}");
                status.insert("session", session);
                if let Some(form) = form {
                    status.insert("fill_exact", (*form).to_owned());
                }
                let told = line(&status);
                let earlier = before(&told, arm, &exact);
                let passes = match arm {
                    Arm::Control => missing.is_empty(),
                    _ => (missing.iter()).all(|number| excused[usize::from(*number) - 1]),
                };
                let expected = (!passes).then_some("check:get");
                let checked = check(Some(&told), SEED, CYCLE, (4, 100), arm);
                assert_eq!(checked, expected, "{arm:?} over {told}");
                assert!(
                    earlier.is_none() || checked.is_some(),
                    "a status refused before passes under {arm:?}: {told}"
                );
                if arm == Arm::Control || form.is_none() {
                    assert_eq!(checked, earlier, "as before over {told}");
                }
                rows += 1;
                narrowed += u32::from(earlier.is_none() && checked.is_some());
            }
        }
    }
    // Under an event arm the earlier rule passes each of the 98 statuses. The rule as it is refuses each whose walk misses an object that its fact names: the ten forms that leave no miss over six walks each, the form of one name over two, the form of two names over four, and the form of three names over five, which are 71 under each event arm.
    assert_eq!(rows, 3 * 14 * 7);
    assert_eq!(narrowed, 2 * 71);
}

/// WHAT A STEP PASSES ON: an ending the owner did not decide passes no step. Over a runtime whose owner goes silent, a `put` ends as `failed` with `check:put` and no `Published`, a `miss` ends by the engine's wait or at its limit as `failed` with `check:miss` and a fact that is no `Missing`, a second `put` behind the miss ends as the first, and the check of that status fails at its first fact.
///
/// THE WORDS HOLD NO REQUEST LOGIC: the first `put` goes ahead of the miss, while the client still holds the session its owner went silent on, so its first attempt is sent and ends within the upload's resends, far ahead of the limit of 1,500 ms. The word then puts again until the limit leaves no time for a further attempt: its reply counts two attempts or more, and on the runtime's clock it ends no sooner than its limit less one rest of 5 ms. The case rejects a word that ends at its first ending. The second `put` stands behind the miss, where the owner has been silent for a whole step: it ends as `failed` with `check:put` and no `Published`, whatever its attempts ended as.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_request_no_owner_answered_passes_as_no_miss_and_no_put() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    // The owner answers nothing from here on, and the session ends in silence.
    gate.silent.store(true, Ordering::SeqCst);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let began = Instant::now();
    let began_us = handle.now_us();
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 0 --limit-ms 1500",
    );
    let took_us = handle.now_us() - began_us;
    assert!(
        put.starts_with("failed code=check:put put=100.10:"),
        "{put}"
    );
    assert!(!put.contains("Published"), "{put}");
    let attempts: u32 = pairs(&put)["attempts"].parse().expect("a count");
    assert!(attempts >= 2, "{put}");
    assert!(
        took_us >= 1_500_000 - 5_000,
        "the word ended {took_us} microseconds in: {put}"
    );
    let missed = step(&mut service, &handle, "miss --seed 7 --limit-ms 1500");
    assert!(
        missed.starts_with("failed code=check:miss miss="),
        "{missed}"
    );
    let read = pairs(&missed)["miss"];
    assert!(
        read.starts_with("255.7:") && !read.ends_with(":Missing"),
        "{missed}"
    );
    let put = step(
        &mut service,
        &handle,
        "put --seed 7 --cycle 3 --place 0 --limit-ms 1500",
    );
    assert!(
        put.starts_with("failed code=check:put put=100.10:"),
        "{put}"
    );
    assert!(!put.contains("Published"), "{put}");
    assert!(began.elapsed() < PROMPT, "each step ends at its limit");
    let status = step(&mut service, &handle, "status");
    assert_eq!(
        check(Some(&status), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:fill")
    );
    dropped(&gate, runtime);
}

/// The gets whose first frame the transport took, as the engine's counters of the last finished turn hold them.
fn first_sends(handle: &Handle) -> u64 {
    let fetch = handle.counters().fetch;
    fetch.map_or(0, |fetch| fetch.first_sends.iter().sum())
}

/// A loaded stop over the link, turn by turn: the object the gets read is published, as [`Loaded::begin`] publishes it, the load's put and its get are submitted with no turn made between them, the polling thread is then let through one turn at a time until the engine counted the get's first send, and the runtime is stopped with the owner's answers still on the link, so no reply settles a request of the load. Returns the load, behind the proven stop.
fn loaded() -> Loaded {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let before = first_sends(&handle);
    let _shut = gate.stall();
    let [.., read, object] = Object::fill(SEED);
    let deadline_us = deadline(&handle, LIMIT);
    let loaded = thread::scope(|scope| {
        let began = Instant::now();
        let put = scope.spawn(|| {
            outcome(&settled(&handle, deadline_us, || {
                lend_put(&handle, read, deadline_us)
            }))
        });
        while !put.is_finished() || handle.counters().entries_in_use > 0 {
            assert!(began.elapsed() < PROMPT, "the gets' object is published");
            gate.step();
        }
        let prepared = put.join().expect("the put ahead of the load ends");
        let load = scope.spawn(|| Loaded::load(&handle, prepared, (object, read), 1, deadline_us));
        // The table holds the load's put and its get once both are submitted. No turn runs until then, so the put cannot end ahead of the get's submit.
        while handle.counters().entries_in_use < 2 {
            assert!(began.elapsed() < PROMPT, "the load is submitted");
            thread::yield_now();
        }
        while first_sends(&handle) < before + 1 {
            assert!(began.elapsed() < PROMPT, "the load's get is sent");
            gate.step();
        }
        load.join().expect("the load is submitted")
    });
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped, "a proven stop");
    loaded
}

/// An end record's three counts of 2 MiB pages and its share of them.
fn counts(first: u64, second: u64, third: u64, share: u64) -> Record {
    let count = |pages: u64| format!("2048kB:{pages}");
    Record::default()
        .with("first", count(first))
        .with("share", count(share))
        .with("second", count(second))
        .with("third", count(third))
}

/// A LOADED STOP REPLIES BEHIND THE END RECORD: a put and a get that the stop met in flight each end `Stopped` with their admission published, and over counts that fell while the start was up and returned to the first, or to one page below it under a share of one page, the reply reads `ok` with each outcome and the three counts. The same load fails by its counts where the second is not lower than the first (`check:held`), where the third is short of the first by one page under a share of no page (`check:freed`), and where the end record does not stand (`check:end`).
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_loaded_stop_s_reply_holds_each_stopped_request_and_the_three_counts() {
    let stopped = "prepared=Published put=Stopped:admitted gets=Stopped:admitted";
    let replies = [
        (
            counts(8, 3, 8, 0),
            true,
            format!("ok {stopped} first=2048kB:8 second=2048kB:3 third=2048kB:8"),
        ),
        (
            counts(8, 3, 7, 1),
            true,
            format!("ok {stopped} first=2048kB:8 second=2048kB:3 third=2048kB:7"),
        ),
        (
            counts(8, 8, 8, 0),
            true,
            format!(
                "failed code=check:held {stopped} first=2048kB:8 second=2048kB:8 third=2048kB:8"
            ),
        ),
        (
            counts(8, 3, 7, 0),
            true,
            format!(
                "failed code=check:freed {stopped} first=2048kB:8 second=2048kB:3 third=2048kB:7"
            ),
        ),
        (
            counts(8, 3, 8, 0),
            false,
            format!(
                "failed code=check:end {stopped} first=2048kB:8 second=2048kB:3 third=2048kB:8"
            ),
        ),
    ];
    for (end, ended, reply) in replies {
        assert_eq!(loaded().reply(&end, ended), reply);
    }
}

/// The control of the loaded stop's reply: a load the stop met ahead of every turn is no load in flight. The put still waits in its entry and ends `NotStarted`, the get ends `Stopped` with no admission, and the reply fails with `check:put` over counts that pass. A load whose put ahead of it was not published fails with `check:prepared`, whatever its requests read.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn negative_control_a_load_the_stop_met_ahead_of_its_first_turn_fails_the_reply() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let _shut = gate.stall();
    let object = Object::fill(SEED)[3];
    let deadline_us = handle.now_us() + 30_000_000;
    let put = lend_put(&handle, object, deadline_us).expect("the table takes the put");
    let get = handle.get(object.key(), handle.now_us(), deadline_us);
    let unturned = Loaded {
        handle: handle.clone(),
        prepared: "Published".to_owned(),
        put: Ok(put.ticket),
        gets: vec![Ok(get.expect("the table takes the get").ticket)],
        sent: false,
    };
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    assert_eq!(stop_returned(&gate, stopper).outcome, Outcome::Stopped);
    let reply = unturned.reply(&counts(8, 3, 8, 0), true);
    let expected = "failed code=check:put prepared=Published put=NotStarted:unadmitted gets=Stopped:unadmitted first=2048kB:8 second=2048kB:3 third=2048kB:8";
    assert_eq!(reply, expected);
    let unprepared = Loaded {
        handle,
        prepared: "Expired".to_owned(),
        put: Err(Refusal::Busy),
        gets: Vec::new(),
        sent: true,
    };
    let reply = unprepared.reply(&counts(8, 3, 8, 0), true);
    let expected = "failed code=check:prepared prepared=Expired put=RefusedBusy:unadmitted gets= ";
    assert!(reply.starts_with(expected), "{reply}");
}

/// ONE LINE EACH WAY over the socket of a private directory, which its owner alone may use: a word's line reaches the service and its reply comes back, a status holds the step that ran, words the step's reader refuses get `check:words`, and a frame with no line feed gets no reply. A `loaded-stop` ends the service with its requests and the connection that awaits them, and the reply written behind the stop reaches its asker with the put, its get and the three counts.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_word_s_line_reaches_the_service_over_the_socket_and_its_reply_comes_back() {
    let _dials = Dials;
    // A child another case forks while the listener is open here would keep its socket listening until it executes, and the word behind the listener's drop would connect.
    let _live = Live::enter();
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    let mode = std::fs::metadata(state.join(SOCKET)).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    assert!(
        listening(&held(&state)).is_err(),
        "a second service binds no socket there"
    );
    // The case's own connection goes through the held directory, so its path fits a socket address whatever the scratch root's length.
    let through = held(&state);
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        assert_eq!(asked(&state, rule(), "status", LIMIT).as_deref(), Ok("ok"));
        let missed = asked(&state, rule(), "miss --seed 7 --limit-ms 30000", LIMIT).unwrap();
        assert!(missed.starts_with("ok miss=255.7:Missing us="), "{missed}");
        let status = asked(&state, rule(), "status", LIMIT);
        assert_eq!(status.as_deref(), Ok("ok miss=255.7:Missing"));
        for refused in [
            "serve",
            "miss --seed 7",
            "status --seed 7",
            "status -- extra",
        ] {
            let reply = asked(&state, rule(), refused, LIMIT);
            assert_eq!(reply.as_deref(), Ok("failed code=check:words"), "{refused}");
        }
        let mut cut = UnixStream::connect(through.anchored().join(SOCKET)).unwrap();
        cut.write_all(b"status").unwrap();
        cut.shutdown(std::net::Shutdown::Write).unwrap();
        let mut reply = Vec::new();
        cut.read_to_end(&mut reply).unwrap();
        assert!(reply.is_empty(), "a frame that was cut gets no reply");
        let stop = "loaded-stop --seed 7 --gets 1 --limit-ms 30000";
        // The asker ends the service once it has its answer, whatever that reads: a reply reaches it only behind the service's return, so a service that answered the loaded stop itself, or gave no reply, returns with no load and the case fails there and waits for no stop that never comes.
        let asker = scope.spawn(|| {
            let reply = asked(&state, rule(), stop, LIMIT);
            stopped.store(true, Ordering::SeqCst);
            reply
        });
        let ended = service.join().expect("the service returns");
        let Served::Loaded(loaded, stream) = ended else {
            panic!("the loaded stop ends the service");
        };
        let report = stop_returned(&gate, thread::spawn(move || runtime.stop()));
        assert_eq!(report.outcome, Outcome::Stopped);
        told(&stream, &loaded.reply(&counts(8, 3, 8, 0), true)).unwrap();
        let reply = asker.join().unwrap().expect("the reply reaches its asker");
        let pairs = pairs(&reply);
        let keys: Vec<&str> = pairs.keys().copied().filter(|key| *key != "code").collect();
        assert_eq!(
            keys,
            ["first", "gets", "prepared", "put", "second", "third"],
            "{reply}"
        );
        assert_eq!(pairs["gets"].split(',').count(), 1, "{reply}");
    });
    // The case's own listener goes first, so the word meets a refused connect and no socket that stays silent.
    drop(listener);
    let unserved =
        asked(&state, rule(), "status", LIMIT).expect_err("no service listens behind the stop");
    let refused = std::io::Error::from_raw_os_error(libc::ECONNREFUSED).to_string();
    assert!(
        unserved.contains("requests") && unserved.contains(&refused),
        "{unserved}"
    );
}

/// The service ends between two connections once its stop reads true, with no requests to hand on.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_service_ends_between_two_connections_once_its_stop_reads_true() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        assert_eq!(asked(&state, rule(), "status", LIMIT).as_deref(), Ok("ok"));
        stopped.store(true, Ordering::SeqCst);
        let ended = service.join().expect("the service returns");
        assert!(matches!(ended, Served::Stopped));
    });
    drop(runtime);
}

/// A step ends at its deadline: a `concurrent-gets` of 4,000 gets under a limit of one millisecond makes no get behind that limit, so its fact counts fewer gets than were asked and its reply reads `failed` with `check:concurrent`.
///
/// The case rejects workers that walk every get behind the deadline, each refused and each with its expected bytes formed anew, which holds the service, and a stop that waits for it, far past the step's limit.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_concurrent_step_makes_no_get_behind_its_deadline() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let line = "concurrent-gets --seed 7 --threads 4 --gets 4000 --limit-ms 1";
    let reply = step(&mut service, &handle, line);
    assert!(
        reply.starts_with("failed code=check:concurrent "),
        "{reply}"
    );
    let fact = pairs(&reply)["concurrent"];
    let readings = fact.strip_prefix("4/4000;").expect("the fact's two counts");
    let counts = readings.split(',').filter(|reading| !reading.is_empty());
    let made: u32 = counts
        .map(|reading| reading.rsplit_once(':').expect("a count").1)
        .map(|count| count.parse::<u32>().expect("a number of gets"))
        .sum();
    assert!(
        made < 4000,
        "{made} gets were made under a limit of one millisecond"
    );
    dropped(&gate, runtime);
}

/// The loaded stop's rule on its third count, with no runtime under it and every other fact passing: behind the release the count stands between the first less the end record's own share and the first, at each of the first count's page sizes. A third count one page short passes under a share of one page and fails under a share of none; one below that level, and one above the first, fail. A record with no share, a share that reads `unread`, `unasked` or a text that is no count, a share above the first, and a share or a third count that names one page size more or one less than the first, each fail. Every failure reads `check:freed`.
///
/// The case rejects a rule that asks the third count equal to the first, which fails each stop on a host whose environment keeps a page to its process's exit; one that takes a share it did not read as a share of no page; and one that compares only the page sizes two counts share.
#[test]
fn a_loaded_stop_s_third_count_stands_between_the_first_less_the_record_s_share_and_the_first() {
    let met = Met {
        stopped: true,
        admitted: true,
        fact: "Stopped:admitted".to_owned(),
    };
    let code = |(first, second, third, share): (&str, &str, &str, Option<&str>)| {
        let end = Record::default()
            .with("first", first)
            .with("second", second)
            .with("third", third);
        let end = share.map_or(end.clone(), |share| end.with("share", share));
        let gets = std::slice::from_ref(&met);
        let line = graded("Published", &met, gets, true, &end, true);
        let mut words = line.split(' ').map(str::to_owned);
        (words.next() == Some("failed".to_owned())).then(|| words.next().unwrap_or_default())
    };
    let (one, two) = ("2048kB:8", "2048kB:8,1048576kB:2");
    let (held, both) = ("2048kB:3", "2048kB:3,1048576kB:2");
    let passes = [
        (one, held, "2048kB:7", Some("2048kB:1")),
        (one, held, "2048kB:8", Some("2048kB:1")),
        (one, held, "2048kB:8", Some("2048kB:0")),
        (
            two,
            both,
            "2048kB:7,1048576kB:2",
            Some("2048kB:1,1048576kB:0"),
        ),
    ];
    for end in passes {
        assert_eq!(code(end), None, "{end:?}");
    }
    let fails = [
        (one, held, "2048kB:6", Some("2048kB:1")),
        (one, held, "2048kB:9", Some("2048kB:1")),
        (one, held, "2048kB:7", Some("2048kB:0")),
        (one, held, "2048kB:8", None),
        (one, held, "2048kB:8", Some("unread")),
        (one, held, "2048kB:8", Some("unasked")),
        (one, held, "2048kB:8", Some("one page")),
        (one, held, "2048kB:8", Some("2048kB:9")),
        (one, held, "2048kB:8", Some("2048kB:0,1048576kB:0")),
        (one, held, "2048kB:8,1048576kB:0", Some("2048kB:0")),
        (two, both, two, Some("2048kB:0")),
        (two, both, "2048kB:8", Some("2048kB:0,1048576kB:0")),
    ];
    for end in fails {
        assert_eq!(code(end), Some("code=check:freed".to_owned()), "{end:?}");
    }
}

/// The loaded stop's rule over what each request read behind the stop, with no runtime under it: the reply reads `ok` only where the put and each get ended `Stopped` with its admission published. Its two controls change one bit each: a put that read `Stopped` with no admission, beside an admitted get and counts that pass, fails with `check:put`, since a put the engine never admitted was never in flight; and a get that read `Stopped` with no admission, beside an admitted put, fails with `check:get`.
#[test]
fn a_loaded_stop_s_reply_asks_an_admission_of_the_put_and_of_each_get() {
    let met = |admitted: bool| Met {
        stopped: true,
        admitted,
        fact: format!(
            "Stopped:{}",
            if admitted { "admitted" } else { "unadmitted" }
        ),
    };
    let counted = "first=2048kB:8 second=2048kB:3 third=2048kB:8";
    let rows = [
        (
            (true, true),
            format!("ok prepared=Published put=Stopped:admitted gets=Stopped:admitted {counted}"),
        ),
        (
            (false, true),
            format!(
                "failed code=check:put prepared=Published put=Stopped:unadmitted gets=Stopped:admitted {counted}"
            ),
        ),
        (
            (true, false),
            format!(
                "failed code=check:get prepared=Published put=Stopped:admitted gets=Stopped:unadmitted {counted}"
            ),
        ),
    ];
    for ((put, get), reply) in rows {
        let line = graded(
            "Published",
            &met(put),
            &[met(get)],
            true,
            &counts(8, 3, 8, 0),
            true,
        );
        assert_eq!(line, reply);
    }
}

/// ONE LINE EACH WAY holds a reply to the frame its reader takes: a status that grew past the frame's bytes is answered by a short line that reads `failed` with `check:frame`, so the asker gets that reason and no cut frame. Each of 320 puts has a limit of one millisecond. A put that is answered while the fact still fits a frame joins the start's put fact, whatever it ends as; once the fact fills a frame by itself, each further put, the last among them, is refused with the same line and joins nothing. The puts go sixteen at a time, each batch read to its end inside a bound and dropped ahead of the next, so the case holds sixteen streams at the most.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_reply_that_passes_the_frame_is_answered_by_a_short_failed_line() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    // The askers connect through the held directory, so their path fits a socket address whatever the scratch root's length.
    let through = held(&state);
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        let mut replies = Vec::new();
        for batch in 0..20 {
            let asking = |put| {
                let mut asker = UnixStream::connect(through.anchored().join(SOCKET)).unwrap();
                asker.set_read_timeout(Some(LIMIT)).unwrap();
                let place = (batch * 16 + put) % 155;
                let line = format!("put --seed 7 --cycle 3 --place {place} --limit-ms 1\n");
                asker.write_all(line.as_bytes()).unwrap();
                asker
            };
            let askers: Vec<UnixStream> = (0..16).map(asking).collect();
            for mut asker in askers {
                let mut reply = String::new();
                let read = asker.read_to_string(&mut reply);
                replies.push((read.is_ok(), reply));
            }
        }
        let status = asked(&state, rule(), "status", LIMIT);
        stopped.store(true, Ordering::SeqCst);
        let ended = service.join().expect("the service returns");
        assert!(matches!(ended, Served::Stopped));
        let answered = |(read, reply): &(bool, String)| *read && reply.ends_with('\n');
        assert_eq!(replies.len(), 320);
        assert!(replies.iter().all(answered), "each put is answered");
        let last = replies.last().map(|(_, reply)| reply.as_str());
        assert_eq!(last, Some("failed code=check:frame\n"));
        assert_eq!(status.as_deref(), Ok("failed code=check:frame"));
    });
    // A put whose limit of one millisecond cut it behind the turn that started it can still hold its entry here.
    dropped(&gate, runtime);
}

/// ONE LINE EACH WAY bounds what a start keeps: puts are answered until the fact that keeps them stands at the frame's length, and each put behind that is refused with `check:frame` ahead of its submit. The refused put, one the owner would publish, leaves the fact and the published objects at their size and its object out of the cache, and the status reads `check:frame`.
///
/// The case rejects a service that goes on taking puts behind a status that no longer reads, whose kept history then grows with every put an asker sends.
///
/// The object's absence is read on each side of the refused put, by a get that is asked afresh while one ends `Pressure`. The owner holds a put that ended at its limit until that put's own deadline passes there, and until then it refuses a get in that put's wire slot under pressure, which is a get's result and no fault. Every get of one read stands under one deadline, 30 seconds from the read's start, and a read that is still refused there fails the case. Both reads end `Missing`: the one ahead of the refused put shows the object absent once the owner answers a get again, and the one behind it shows the object still absent.
///
/// That the refused put was not submitted is read from the table: a submitted put holds an entry until its completion is dropped, so the case waits, inside a bound of 30 seconds, until no entry is in use ahead of the refused put, and requires none in use behind its reply. This rejects a service that queues the refused put and lets its ticket go unawaited, which the reads alone pass, since such a put need not be published when the second read is answered.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_put_behind_a_history_that_fills_the_frame_is_refused_ahead_of_its_submit() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let put = |service: &mut Service, cycle: u32, place: u32, limit_ms: u32| {
        let line = format!("put --seed 7 --cycle {cycle} --place {place} --limit-ms {limit_ms}");
        step(service, &handle, &line)
    };
    let first = put(&mut service, 3, 0, 30_000);
    assert!(first.starts_with("ok put=100.10:Published "), "{first}");
    // Each put that is answered, published or ended at its limit, stands in the fact, so a bounded count of them fills the frame.
    let refused = "failed code=check:frame";
    let answered = (1..1_000).take_while(|sent| put(&mut service, 3, sent % 155, 1) != refused);
    assert!(
        answered.count() < 999,
        "a put is refused once the fact fills the frame"
    );
    let kept = (service.facts["put"].len(), service.published.len());
    assert!((FRAME..FRAME + 64).contains(&kept.0), "{kept:?}");
    assert!((1..=kept.0 / 16).contains(&kept.1), "{kept:?}");
    // An object of another cycle, which no put above named.
    let unput = Object::put(SEED, 9, 0);
    let read = || {
        let deadline_us = handle.now_us() + 30_000_000;
        loop {
            assert!(
                handle.now_us() < deadline_us,
                "the owner's pressure ends inside the read's bound"
            );
            let get = handle.get(unput.key(), handle.now_us(), deadline_us);
            let Taken::Done(get) = handle.wait(get.expect("the table takes the get").ticket) else {
                panic!("the get ends");
            };
            if get.outcome() != Outcome::Pressure {
                break get.outcome();
            }
        }
    };
    assert_eq!(read(), Outcome::Missing, "no put above named the object");
    // A submitted put holds an entry of the table until its completion is dropped, so the table is read empty ahead of the refused put.
    let deadline_us = handle.now_us() + 30_000_000;
    let mut in_use = handle.counters().entries_in_use;
    while in_use > 0 {
        assert!(
            handle.now_us() < deadline_us,
            "the table's count of entries in use still reads {in_use} ahead of the refused put"
        );
        thread::yield_now();
        in_use = handle.counters().entries_in_use;
    }
    // Refused, the put takes no entry of the table and leaves its object out of the cache.
    assert_eq!(put(&mut service, 9, 0, 30_000), refused);
    assert_eq!(
        handle.counters().entries_in_use,
        0,
        "the refused put was not submitted"
    );
    assert_eq!((service.facts["put"].len(), service.published.len()), kept);
    assert_eq!(read(), Outcome::Missing, "the refused put was not sent");
    assert_eq!(framed(step(&mut service, &handle, "status")), refused);
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A step whose asker left is not run: a word's line that stands queued ahead of the service's first accept, from an asker that closed its end, is read and skipped, so the status behind it holds no fact of that step. The case rejects a service that runs the step of a word that has already ended at 1 for want of its reply.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_step_whose_asker_left_is_not_run() {
    let _dials = Dials;
    // A child another case forks while the asker's end is open here would keep that end open until it executes, and the service would read an asker that waits.
    let _live = Live::enter();
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    // The asker that leaves connects through the held directory, so its path fits a socket address whatever the scratch root's length.
    let through = held(&state);
    let mut gone = UnixStream::connect(through.anchored().join(SOCKET)).unwrap();
    gone.write_all(b"miss --seed 7 --limit-ms 30000\n").unwrap();
    drop(gone);
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        let status = asked(&state, rule(), "status", LIMIT);
        stopped.store(true, Ordering::SeqCst);
        let ended = service.join().expect("the service returns");
        assert!(matches!(ended, Served::Stopped));
        assert_eq!(
            status.as_deref(),
            Ok("ok"),
            "the miss of the asker that left"
        );
    });
    drop(runtime);
}

/// The listing of a staging directory is read no further than its second entry: a listing of none, of one and of more each read as such, a listing of five entries is asked for two, and an entry that cannot be read is the listing's error and no end of it.
///
/// The case rejects a start that takes every name of its staging directory to learn that it holds more than the one socket.
#[test]
fn a_listing_is_asked_for_no_third_entry_and_an_entry_it_cannot_read_is_its_error() {
    let entry = |name: u32| -> std::io::Result<u32> { Ok(name) };
    let unread = || Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let none = std::iter::empty::<std::io::Result<u32>>();
    assert_eq!(sole(none).unwrap(), Listed::Empty);
    assert_eq!(sole([entry(7)].into_iter()).unwrap(), Listed::One(7));
    let mut asked = 0;
    let counting = (0..5).map(|name| {
        asked += 1;
        entry(name)
    });
    assert_eq!(sole(counting).unwrap(), Listed::More);
    assert_eq!(asked, 2, "the entries asked for");
    let kind = |listed: std::io::Result<Listed<u32>>| listed.map_err(|error| error.kind());
    let denied = Err(std::io::ErrorKind::PermissionDenied);
    assert_eq!(kind(sole([unread()].into_iter())), denied);
    assert_eq!(kind(sole([entry(7), unread()].into_iter())), denied);
}

/// An accept that a signal cut, and one whose connection was lost ahead of it, are each tried again: the word behind them is answered, and the service ends by its stop with every accept the case gave it taken.
///
/// The case rejects a service that ends on every error of its accept, which a signal's arrival at the starter would then stop.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn an_accept_that_was_cut_or_lost_its_connection_is_tried_again_and_the_next_word_is_answered() {
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    let (mut asker, accepted) = UnixStream::pair().expect("a pair of streams");
    asker.write_all(b"status\n").unwrap();
    asker.set_read_timeout(Some(LIMIT)).unwrap();
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let (listener, handle, stopped) = (&listener, &handle, &stopped);
        let service = scope.spawn(move || {
            let cut = std::io::Error::from(std::io::ErrorKind::Interrupted);
            let lost = std::io::Error::from(std::io::ErrorKind::ConnectionAborted);
            ACCEPTS.set(VecDeque::from([Err(cut), Err(lost), Ok(accepted)]));
            let ended = served(listener, handle, || stopped.load(Ordering::SeqCst));
            (ended, ACCEPTS.take().len())
        });
        let _stops = Stops(stopped);
        let mut reply = String::new();
        let read = asker.read_to_string(&mut reply);
        stopped.store(true, Ordering::SeqCst);
        let (ended, untaken) = service.join().expect("the service returns");
        assert_eq!((read.ok(), reply.as_str()), (Some(3), "ok\n"));
        assert!(matches!(ended, Served::Stopped));
        assert_eq!(untaken, 0, "each accept the case gave was taken");
    });
    drop(runtime);
}

/// The socket is bound and reached through the held state directory, so a state directory whose path passes a socket address's length serves its words, and the directory holds the socket alone, at its owner's mode, once the service listens. The case rejects a bind and a connect by the directory's path, which such a path fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_state_directory_whose_path_passes_a_socket_address_serves_a_word() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path(&"d".repeat(120));
    let mut private = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
    private.create(&state).unwrap();
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds through the held directory");
    let entries: Vec<_> = std::fs::read_dir(&state).unwrap().collect();
    assert_eq!(entries.len(), 1, "the socket alone: {entries:?}");
    let mode = std::fs::metadata(state.join(SOCKET)).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        let status = asked(&state, rule(), "status", LIMIT);
        stopped.store(true, Ordering::SeqCst);
        let ended = service.join().expect("the service returns");
        assert!(matches!(ended, Served::Stopped));
        assert_eq!(status.as_deref(), Ok("ok"));
    });
    drop(runtime);
}

/// A LOADED STOP REPLIES BEHIND THE END RECORD, the count of first sends: a load whose get the engine admitted and whose first frame the transport never took fails the reply with `check:sent`, beside a put and a get that each read `Stopped` with its admission published and beside counts that pass. The polling thread makes one turn behind the load's submit, which publishes both admissions and takes no frame of the get; the load's wait then ends at its limit, and the stop comes ahead of another turn.
///
/// The case rejects a reply that takes `Stopped` with an admission as a get in flight: such a get reached no transport, and a stop that met it shows no stop under load.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_load_whose_get_the_transport_never_took_fails_the_reply_beside_its_admission() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let before = first_sends(&handle);
    let _shut = gate.stall();
    let [.., read, object] = Object::fill(SEED);
    let deadline_us = handle.now_us() + 300_000;
    let unsent = thread::scope(|scope| {
        let prepared = "Published".to_owned();
        let load = scope.spawn(|| Loaded::load(&handle, prepared, (object, read), 1, deadline_us));
        // The table holds the put and the get once both are submitted; no turn was made.
        let began = Instant::now();
        while handle.counters().entries_in_use < 2 {
            assert!(began.elapsed() < PROMPT, "the load is submitted");
            thread::yield_now();
        }
        gate.step();
        load.join().expect("the load's wait ends at its limit")
    });
    assert_eq!(first_sends(&handle), before, "no frame of the get left");
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    gate.open();
    assert_eq!(stop_returned(&gate, stopper).outcome, Outcome::Stopped);
    let reply = unsent.reply(&counts(8, 3, 8, 0), true);
    let expected = "failed code=check:sent prepared=Published put=Stopped:admitted gets=Stopped:admitted first=2048kB:8 second=2048kB:3 third=2048kB:8";
    assert_eq!(reply, expected);
}

/// A worker of `concurrent-gets` whose thread the system refuses makes no get: the step fails with `check:concurrent` by its count, the workers that started are joined and their gets stand in the fact, and the service answers the next word and stops in order. The refusal is the system's own: the worker asks for a stack no address space holds. It is set ahead of the first worker and then ahead of the third of four.
///
/// The case rejects a step that unwinds out of the service where a thread is refused, which would end the start with no release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_worker_the_system_refuses_a_thread_fails_the_step_and_the_service_answers_on() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let filled = step(&mut service, &handle, "fill --seed 7 --limit-ms 30000");
    assert!(filled.starts_with("ok "), "{filled}");
    let line = "concurrent-gets --seed 7 --threads 4 --gets 8 --limit-ms 30000";
    for (first, made) in [(0_u32, 0_u32), (2, 4)] {
        UNSTARTED.set(Some(first));
        let reply = step(&mut service, &handle, line);
        UNSTARTED.set(None);
        assert!(
            reply.starts_with("failed code=check:concurrent concurrent=4/8;"),
            "{reply}"
        );
        let fact = pairs(&reply)["concurrent"];
        let counts = fact["4/8;".len()..].split(',');
        let counted: u32 = counts
            .filter(|reading| !reading.is_empty())
            .map(|reading| reading.rsplit_once(':').expect("a count").1)
            .map(|count| count.parse::<u32>().expect("a number of gets"))
            .sum();
        assert_eq!(counted, made, "workers from {first} on did not start");
        let status = step(&mut service, &handle, "status");
        assert_eq!(pairs(&status)["concurrent"], fact, "{status}");
    }
    let whole = step(&mut service, &handle, line);
    assert!(whole.starts_with("ok concurrent=4/8;"), "{whole}");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// ONE LINE EACH WAY bounds a request's frame from its accept: a peer that sends one byte each 200 ms and no line feed gets no reply, and the service takes the next connection about [`TOLD`] behind that accept, though each of its reads met a byte in time.
///
/// The case rejects a bound that each read begins anew, under which the status waits until the slow peer ends, eight seconds on.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_frame_sent_a_byte_at_a_time_ends_at_its_bound_and_the_service_takes_the_next_word() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let listener = listening(&held(&state)).expect("the socket binds");
    let stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let service = scope.spawn(|| served(&listener, &handle, || stopped.load(Ordering::SeqCst)));
        let _stops = Stops(&stopped);
        let began = Instant::now();
        // The slow peer connects through the held directory, so its path fits a socket address whatever the scratch root's length.
        let through = held(&state);
        let mut slow = UnixStream::connect(through.anchored().join(SOCKET)).unwrap();
        let trickle = scope.spawn(move || {
            for _ in 0..40 {
                if slow.write_all(b"s").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
            let mut reply = Vec::new();
            let _ = slow.read_to_end(&mut reply);
            reply
        });
        let status = asked(&state, rule(), "status", LIMIT);
        let waited = began.elapsed();
        stopped.store(true, Ordering::SeqCst);
        let ended = service.join().expect("the service returns");
        assert!(matches!(ended, Served::Stopped));
        assert_eq!(status.as_deref(), Ok("ok"));
        assert!(
            waited < TOLD + Duration::from_secs(3),
            "the status came {waited:?} behind the slow peer's accept"
        );
        let reply = trickle.join().expect("the slow peer ends");
        assert!(
            reply.is_empty(),
            "a frame that was not whole in time gets no reply"
        );
    });
    drop(runtime);
}

/// The asking side reads its reply inside one wait, and a line leaves inside one bound: a reply that arrives a byte each 100 ms with no line feed ends the word about its wait of 400 ms behind its request, and a line of eight megabytes that its reader takes a kilobyte at a time ends about its bound of 300 ms behind its first write, though each read and each write made progress in time.
///
/// The case rejects a wait and a bound that each call begins anew, under which the word ends with the peer, three seconds on, and the write with its reader, five seconds on.
#[test]
fn a_reply_and_a_line_that_move_in_parts_end_at_their_one_bound() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let listener = listening(&held(&state)).expect("the socket binds");
    thread::scope(|scope| {
        let slow = scope.spawn(|| {
            let began = Instant::now();
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(accepted) => break accepted,
                    Err(_) => assert!(began.elapsed() < PROMPT, "the word connects"),
                }
                thread::yield_now();
            };
            stream.set_nonblocking(false).expect("a stream that waits");
            let mut line = [0; 7];
            stream.read_exact(&mut line).expect("the request's line");
            for _ in 0..30 {
                if stream.write_all(b"o").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            line
        });
        let began = Instant::now();
        let reply = asked(&state, rule(), "status", Duration::from_millis(400));
        let waited = began.elapsed();
        assert_eq!(
            reply,
            Err("the service sent no whole reply in time".to_owned())
        );
        assert!(
            waited < Duration::from_secs(2),
            "the word waited {waited:?}"
        );
        assert_eq!(&slow.join().expect("the slow service ends"), b"status\n");
    });
    let (writer, mut reader) = UnixStream::pair().expect("a pair of streams");
    // The reader's reads are bounded, so a writer that sent no byte leaves it no read to stay in: every schedule ends with a verdict.
    let bounded = reader.set_read_timeout(Some(Duration::from_millis(50)));
    bounded.expect("a read that waits no longer than its bound");
    let written = AtomicBool::new(false);
    thread::scope(|scope| {
        let taken = scope.spawn(|| {
            let (began, mut taken, mut part) = (Instant::now(), 0, [0; 1024]);
            while !written.load(Ordering::SeqCst) && began.elapsed() < Duration::from_secs(5) {
                match reader.read(&mut part) {
                    Ok(0) => break,
                    Ok(count) => taken += count,
                    // A read that met no byte inside its bound looks at the writer's end again.
                    Err(_) => {}
                }
                thread::sleep(Duration::from_millis(20));
            }
            taken
        });
        let line = vec![b'x'; 8 * 1024 * 1024];
        let began = Instant::now();
        let bound = began + Duration::from_millis(300);
        let left = Within(&writer, bound).write_all(&line);
        let waited = began.elapsed();
        written.store(true, Ordering::SeqCst);
        assert!(left.is_err(), "eight megabytes do not leave in the bound");
        assert!(
            waited < Duration::from_secs(2),
            "the write waited {waited:?}"
        );
        let taken = taken.join().expect("the reader ends");
        assert!(
            taken > 0 && taken < line.len(),
            "the line left in part: {taken} bytes"
        );
    });
}

/// A word reaches the entry `requests` it read and no other: the entry is pinned with no link followed and held to the rule of owner, and the connect runs through the pin. A socket a start bound is reached, also where a link to another listener took its name behind the pin; a link, a regular file and a socket that others can write are each refused ahead of any byte sent, and the link's listener gets no connection.
///
/// The case rejects a connect by the entry's name, which follows a link at that name to whatever listens behind it.
#[test]
fn a_word_reaches_the_socket_it_read_and_neither_a_link_nor_an_entry_of_another_kind() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let (state, other) = (scratch.path("state"), scratch.path("other"));
    for directory in [&state, &other] {
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(directory).unwrap();
    }
    let ours = listening(&held(&state)).expect("the socket binds");
    let theirs = listening(&held(&other)).expect("the other socket binds");
    let entry = state.join(SOCKET);
    let pin = pinned(&held(&state), rule()).expect("the socket a start bound");
    std::fs::remove_file(&entry).unwrap();
    std::os::unix::fs::symlink(other.join(SOCKET), &entry).unwrap();
    let through = dialed(pin, Instant::now() + LIMIT).expect("the pinned socket listens");
    assert!(
        ours.accept().is_ok(),
        "the connect reaches the socket that was read"
    );
    assert!(
        theirs.accept().is_err(),
        "the link's listener gets no connection"
    );
    drop(through);
    let refused = |what: &str| {
        let refused = asked(&state, rule(), "status", LIMIT).expect_err(what);
        assert!(
            refused.contains("requests") && refused.contains("no socket"),
            "{what}: {refused}"
        );
        assert!(theirs.accept().is_err(), "{what}: the other listener");
    };
    refused("a link to another listener");
    std::fs::remove_file(&entry).unwrap();
    std::fs::write(&entry, b"").unwrap();
    refused("a regular file");
    std::fs::remove_file(&entry).unwrap();
    drop(ours);
    let open = listening(&held(&state)).expect("the socket binds again");
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o666)).unwrap();
    refused("a socket that others can write");
    assert!(open.accept().is_err(), "the open socket gets no connection");
}

/// A step ends at its deadline, the serial gets among them: with the polling thread held, the first get of `get` ends at the step's limit of 200 ms and no further get is started, so the fact holds that one get and the reply reads `failed` with `check:get`.
///
/// The case rejects a walk that goes on behind the deadline and submits a get for each further object, each refused, which over a start's whole history holds the service and a stop that waits on it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_serial_get_starts_no_read_behind_its_deadline() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    let shut = gate.stall();
    let reply = step(&mut service, &handle, "get --seed 7 --limit-ms 200");
    drop(shut);
    assert!(reply.starts_with("failed code=check:get get="), "{reply}");
    let fact = pairs(&reply)["get"];
    assert!(
        fact.starts_with("1.7:") && !fact.contains(','),
        "one get, of the first object: {fact}"
    );
    // The gate stood shut from ahead of the get's submit until the step returned, so no turn started the get: its wait ended it in its entry and the step gave its completion back, and nothing is in use.
    drop(runtime);
}

/// A word's whole exchange has one bound, its connect included: against a listener whose queue of connections is full, where a connect waits for as long as the system has it, the asking side ends as timed out about its wait of 400 ms behind its call. The queue holds no place beyond the one connection the case put there. Where the word still waits behind five seconds, the case ends it by closing the listener and fails.
///
/// The case rejects a connect outside the bound, under which a word waits for as long as its service accepts nothing.
#[test]
fn a_word_whose_connect_finds_the_queue_full_ends_at_its_bound() {
    let _dials = Dials;
    let scratch = Scratch::new("words");
    let state = scratch.path("");
    let listener = listening(&held(&state)).expect("the socket binds");
    // SAFETY: `listener` keeps the socket's descriptor open through the call, which takes integers alone.
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    // The queue's one connection goes through the held directory, so its path fits a socket address whatever the scratch root's length.
    let through = held(&state);
    let queued = UnixStream::connect(through.anchored().join(SOCKET));
    let _queued = queued.expect("the queue's one place");
    let (refused, waited) = thread::scope(|scope| {
        let asking = scope.spawn(|| {
            let began = Instant::now();
            let reply = asked(&state, rule(), "status", Duration::from_millis(400));
            (reply, began.elapsed())
        });
        let began = Instant::now();
        while !asking.is_finished() && began.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(10));
        }
        drop(listener);
        asking.join().expect("the word ends")
    });
    let refused = refused.expect_err("no connection was taken");
    assert!(
        refused.contains("requests") && refused.contains("timed out"),
        "{refused}"
    );
    assert!(
        waited >= Duration::from_millis(400) && waited < Duration::from_secs(2),
        "the word waited {waited:?}"
    );
}

/// The libtest ID of the case that reads the list of the connect threads' handles, under which a child process runs its body, so the list holds that case's threads alone.
const KEPT_CONNECTS: &str = "native::hosted::words::tests::a_connect_thread_s_handle_is_kept_from_its_start_and_no_dial_joins_a_thread_inside_its_connect";

/// In a process of its own, whose list of connect threads' handles holds this case's threads alone: the handle of a dial's connect thread stands in the list behind the dial, for a thread whose connect has returned and for one that still stands inside its connect, against a listener whose queue is full. No dial joins a thread inside its connect: the dial that started it returns at its bound and a later dial, of another listener, returns as well, each while the queue stays full. Once the full listener is closed, which ends that connect, a join takes both handles the list still holds.
///
/// The case rejects a handle dropped where its thread starts, which detaches a thread that may be exiting, and a dial that joins every handle it holds.
#[test]
fn a_connect_thread_s_handle_is_kept_from_its_start_and_no_dial_joins_a_thread_inside_its_connect()
{
    crate::exact_child::run(KEPT_CONNECTS, 2 * PROMPT, || {
        let scratch = Scratch::new("words");
        let (state, other) = (scratch.path("state"), scratch.path("other"));
        for directory in [&state, &other] {
            let mut private = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
            private.create(directory).unwrap();
        }
        let full = listening(&held(&state)).expect("the socket binds");
        let _open = listening(&held(&other)).expect("the other socket binds");
        let dial = |state: &Path, wait: Duration| {
            let pin = pinned(&held(state), rule()).expect("the socket a start bound");
            dialed(pin, Instant::now() + wait)
        };
        assert_eq!(CONNECTS.keep([]), 0, "the premise: the list is empty");
        // SAFETY: `full` keeps the socket's descriptor open through the call, which takes integers alone.
        assert_eq!(unsafe { libc::listen(full.as_raw_fd(), 0) }, 0);
        // The queue holds no place beyond this dial's connection, which nothing accepts.
        let _queued = dial(&state, LIMIT).expect("the queue's one place");
        assert_eq!(CONNECTS.keep([]), 1, "a thread whose connect has returned");
        assert!(reaches(|| CONNECTS.unfinished() == 0), "that thread ends");
        let late = dial(&state, Duration::from_millis(50)).map_err(|error| error.kind());
        let timed_out = Some(std::io::ErrorKind::TimedOut);
        assert_eq!(late.err(), timed_out, "the queue is full");
        let _later = dial(&other, LIMIT).expect("a later dial connects");
        // The first thread had ended, so the second dial joined it; the list holds the second and the third.
        assert_eq!(CONNECTS.keep([]), 2, "the thread inside its connect");
        assert!(reaches(|| CONNECTS.unfinished() <= 1), "the later dial's");
        assert_eq!(CONNECTS.unfinished(), 1, "the queue is still full");
        drop(full);
        assert!(reaches(|| CONNECTS.unfinished() == 0), "both threads end");
        let mut joined = 0;
        CONNECTS.join_finished(|outcome| {
            joined += 1;
            forget_payload(outcome);
        });
        assert_eq!(joined, 2, "a join takes each finished thread's handle");
        assert_eq!(CONNECTS.keep([]), 0, "the list is empty behind the join");
    });
}

/// The socket's bind removes nothing through a staging name it did not make: where a link to another directory or a regular file stands at the staging name, the bind fails at its staging directory's creation, and the entry of the link's directory and the file stand.
///
/// The case rejects a bind that first removes `requests.new/requests` by its path and then the staging name's directory, which through a link unlinks another directory's entry.
#[test]
fn the_socket_s_bind_removes_nothing_through_a_staging_name_it_did_not_make() {
    let scratch = Scratch::new("words");
    let (state, other) = (scratch.path("state"), scratch.path("other"));
    for directory in [&state, &other] {
        let mut private = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(directory).unwrap();
    }
    let (staging, theirs) = (state.join(STAGING), other.join(SOCKET));
    std::fs::write(&theirs, b"another's entry").unwrap();
    std::os::unix::fs::symlink(&other, &staging).unwrap();
    assert!(
        listening(&held(&state)).is_err(),
        "a link at the staging name"
    );
    assert_eq!(std::fs::read(&theirs).unwrap(), b"another's entry");
    assert!(std::fs::symlink_metadata(&staging).unwrap().is_symlink());
    std::fs::remove_file(&staging).unwrap();
    std::fs::write(&staging, b"a file").unwrap();
    assert!(
        listening(&held(&state)).is_err(),
        "a file at the staging name"
    );
    assert_eq!(std::fs::read(&staging).unwrap(), b"a file");
    assert!(!state.join(SOCKET).exists(), "no socket was bound");
}

/// Before containment, `status` reports the expired `miss` as `ok miss=255.7:Expired`. After `shell.contain()`, every step, including `status`, returns `failed code=check:contained`. `Loaded::reply` returns the same error even when `Loaded::put` holds a pending ticket from `handle.get`.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn every_step_of_a_contained_runtime_replies_the_one_contained_error() {
    let limits = crate::net::driver::Limits {
        metadata_cap: METADATA,
        body_cap: BODY_CAP,
    };
    let table = crate::net::driver::table::Table::new(4, limits);
    let shell = super::super::handle::Shell::new(table, 1);
    let (handle, mut service) = (shell.handle(), Service::default());
    let own = step(&mut service, &handle, "miss --seed 7 --limit-ms 50");
    let expired = "failed code=check:miss miss=255.7:Expired us=";
    assert!(own.starts_with(expired), "{own}");
    let told = step(&mut service, &handle, "status");
    assert_eq!(told, "ok miss=255.7:Expired");
    let pending = handle.get([9; 32], 0, handle.now_us() + 30_000_000);
    let pending = pending.expect("a free entry takes the get").ticket;

    shell.contain();
    let contained = "failed code=check:contained";
    let steps = [
        "fill --seed 7 --limit-ms 30000",
        "put --seed 7 --cycle 3 --place 0 --limit-ms 30000",
        "get --seed 7 --limit-ms 30000",
        "miss --seed 7 --limit-ms 30000",
        "concurrent-gets --seed 7 --threads 4 --gets 100 --limit-ms 30000",
        "status",
    ];
    for line in steps {
        assert_eq!(step(&mut service, &handle, line), contained, "{line}");
    }
    let loaded = Loaded {
        handle: handle.clone(),
        prepared: "Published".to_owned(),
        put: Ok(pending),
        gets: vec![Err(Refusal::Contained)],
        sent: true,
    };
    assert_eq!(loaded.reply(&counts(8, 3, 8, 0), true), contained);
}
