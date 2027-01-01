//! The plain cases of the third host's rules, over the link of the module's simulated owner: the words,
//! a former owner's answers by kind and the check's result over two owners, the load's tally, and the
//! lines. Each case states the wrong reading that it fails.

use super::loopback::{Ends, owned, who};
use super::*;

/// The deadline the plain cases give a former owner, in simulated microseconds.
const SIM_DEADLINE_US: u64 = 400_000;

/// The words of a table as a case hands them to a reader of words.
pub(super) fn words<'w>(table: &'w [(&'w str, &'w str)]) -> impl Fn(&str) -> Option<String> + 'w {
    move |name| {
        let row = table.iter().find(|(word, _)| *word == name);
        row.map(|(_, value)| (*value).to_owned())
    }
}

/// The keys of `load` with the objects a fill of it leaves, as an owner's volume holds them.
pub(super) fn filled(load: &Load) -> Vec<([u8; 32], Vec<u8>)> {
    (load.numbers())
        .map(|n| (key(n), object(n, load.generation, load.bytes)))
        .collect()
}

/// `held` as the simulated owner takes the objects of its volume: each with no metadata.
pub(super) fn stored(held: &[([u8; 32], Vec<u8>)]) -> Vec<([u8; 32], usize, &[u8])> {
    (held.iter())
        .map(|(key, body)| (*key, 0, &body[..]))
        .collect()
}

/// A pump over the simulated owner that a case can silence. While `silent` reads true the owner takes
/// no turn, every datagram in flight on its link is dropped, and the clock alone moves.
struct Muted<'p, 'o, 's, 'a, 'r, 'n> {
    owner: &'p mut Simulated<'o, 's, 'a, 'r, 'n>,
    silent: &'p std::cell::Cell<bool>,
}

impl<'m> Pump<'m, LinkEnd<'m>> for Muted<'_, '_, '_, '_, '_, '_> {
    fn now_us(&self) -> u64 {
        self.owner.turn * TURN_US
    }

    fn turn(&mut self, client: &mut Client<'m, LinkEnd<'m>>) {
        if !self.silent.get() {
            return Pump::turn(&mut *self.owner, client);
        }
        let _ = client.poll(self.owner.turn * TURN_US);
        for side in 0..2 {
            self.owner.net.borrow_mut().clear(side);
        }
        self.owner.turn += 1;
    }

    fn idle(&mut self, quiet_us: u64) {
        Pump::<LinkEnd<'m>>::idle(&mut *self.owner, quiet_us);
    }
}

/// The words of a check over two owners. The sibling's arm reads neither the former owner's address nor
/// its deadline, so words that no former arm would take are passed over there. The arm that asks a
/// former owner takes its address and a deadline in milliseconds, and each word that is unset or does
/// not read is refused by its name. A place is one of three words or unset. The client's own address
/// is an address and a port.
#[test]
fn the_words_name_the_arm_the_former_owner_the_deadline_the_place_and_the_client_s_port() {
    let asked = |table: &[(&str, &str)]| Asking::of(&words(table));
    let sibling = Asking {
        arm: Arm::Sibling,
        place: None,
    };
    let unread = [
        ("KESTRIKE_EXERCISE_ARM", "sibling"),
        ("KESTRIKE_FORMER", "no address"),
        ("KESTRIKE_FORMER_DEADLINE_MS", "0"),
    ];
    assert_eq!(asked(&unread), Ok(sibling));
    let former = [
        ("KESTRIKE_EXERCISE_ARM", "former"),
        ("KESTRIKE_FORMER", "10.0.0.7"),
        ("KESTRIKE_FORMER_DEADLINE_MS", "2500"),
        ("KESTRIKE_EXERCISE_PLACE", "inside"),
    ];
    let named = Asking {
        arm: Arm::Former {
            owner: Ipv4Addr::new(10, 0, 0, 7),
            deadline_us: 2_500_000,
        },
        place: Some(Place::Inside),
    };
    assert_eq!(asked(&former), Ok(named));
    let refused = |changed: (&str, Option<&str>), line: &str| {
        let table: Vec<(&str, &str)> = (former.iter().copied())
            .filter(|(word, _)| *word != changed.0)
            .chain(changed.1.map(|value| (changed.0, value)))
            .collect();
        assert_eq!(asked(&table), Err(line.to_owned()));
    };
    refused(
        ("KESTRIKE_EXERCISE_ARM", None),
        "KESTRIKE_EXERCISE_ARM is not set",
    );
    let neither = "KESTRIKE_EXERCISE_ARM=takeover is neither former nor sibling";
    refused(("KESTRIKE_EXERCISE_ARM", Some("takeover")), neither);
    refused(("KESTRIKE_FORMER", None), "KESTRIKE_FORMER is not set");
    let named = "KESTRIKE_FORMER=owner-2 is no IPv4 address";
    refused(("KESTRIKE_FORMER", Some("owner-2")), named);
    let unset = "KESTRIKE_FORMER_DEADLINE_MS is not set";
    refused(("KESTRIKE_FORMER_DEADLINE_MS", None), unset);
    for deadline in ["0", "600001", "soon"] {
        let line =
            format!("KESTRIKE_FORMER_DEADLINE_MS={deadline} is no whole number from 1 to 600000");
        refused(("KESTRIKE_FORMER_DEADLINE_MS", Some(deadline)), &line);
    }
    let nowhere = "KESTRIKE_EXERCISE_PLACE=beside is none of ahead, inside and behind";
    refused(("KESTRIKE_EXERCISE_PLACE", Some("beside")), nowhere);
    for place in Place::ALL {
        let table = [
            ("KESTRIKE_EXERCISE_ARM", "sibling"),
            ("KESTRIKE_EXERCISE_PLACE", place.word()),
        ];
        assert_eq!(asked(&table).map(|asking| asking.place), Ok(Some(place)));
    }
    let listen = |value| listening(&words(&[("KESTRIKE_LISTEN", value)]));
    assert_eq!(
        listen("10.0.0.9:9008"),
        Ok(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 9), 9008))
    );
    assert_eq!(
        listen("10.0.0.9"),
        Err("KESTRIKE_LISTEN=10.0.0.9 is no IPV4:PORT".to_owned())
    );
    assert_eq!(
        listening(&words(&[])),
        Err("KESTRIKE_LISTEN is not set".to_owned())
    );
}

/// The carried open line of the simulated owner's one tenure, as a check reads it.
pub(super) fn sim_line() -> Option<OpenLine> {
    OpenLine::read(&line_of(SIM_WORDS, SIM_TENURE))
}

/// A check of three keys that the serving owner holds, with a former owner that holds `objects`: the
/// serving owner's part, which reads each key with its bytes, and then the former owner's answers.
/// `judged` is given the serving owner's result, the former owner's answers and the tenures of the two
/// sessions, the serving owner's first.
fn asked_both(former_holds: bool, judged: impl FnOnce(&Checked, &Former, [Option<(u64, u32)>; 2])) {
    let load = load_of(0, 3);
    let held = filled(&load);
    let line = sim_line();
    let carried = (who(1), line.as_ref());
    owned(1, &stored(&held), |serving, pump| {
        let mut kept = Vec::new();
        let room = (serving.view, serving.releases);
        let words = (&load, SIM_WAIT_US);
        let ((found, served), _) = serving_pass(carried, room, serving.end, pump, words, &mut kept);
        assert_eq!((found.ok, found.reason_code.as_str()), (true, SIM_WORDS));
        let counted = Served {
            tenure: Some(SIM_TENURE),
            read: 3,
            exact: 3,
            missed: 0,
            answered: true,
        };
        assert_eq!(served, counted);
        let objects = match former_holds {
            true => stored(&held),
            false => Vec::new(),
        };
        owned(1, &objects, |former, pump| {
            let room = (former.view, former.releases);
            let (gave, _) = former_pass(
                carried.0,
                room,
                former.end,
                pump,
                &load,
                SIM_DEADLINE_US,
                &mut kept,
            );
            assert!(
                (gave.opened, gave.asked, gave.moved) == (true, 3, false),
                "{gave:?}"
            );
            judged(&found, &gave, [served.tenure, gave.tenure]);
        });
    });
}

/// The control of the rule that a former owner serves no filled key. The serving owner holds the three
/// keys of a fill and the check reads each with its bytes. A former owner that still holds them serves
/// each to the same check: three hits, and the check fails as `check:former-hit`, with the open and the
/// first hit of the serving owner's part. The hits stand under the tenure of the former owner's own
/// session, which is another than the serving owner's. A check that did not ask the former owner, or
/// that took its hit for a miss, would pass here.
#[test]
fn control_a_former_owner_that_serves_a_filled_key_fails_the_check_as_former_hit() {
    asked_both(true, |found, gave, [serving, former]| {
        assert_eq!((gave.hit, gave.miss, gave.silent), (3, 0, 0));
        // The rule this owner breaks, which the check answers by failing.
        let rule = "a former owner serves no filled key";
        let failed = Checked::failed(Some("cold"), "former-hit", found.first_hit_us);
        assert_eq!(over_both(found.clone(), Some(gave)), failed, "{rule}");
        assert_eq!(result(&failed)["reason_code"], json!("check:former-hit"));
        assert!(
            former.is_some() && former != serving,
            "{former:?} beside {serving:?}"
        );
    });
}

/// A former owner that holds none of the three keys answers each as a miss, and the check stands as the
/// serving owner's part left it; so does the check of the sibling's arm, which has no former owner's
/// answers. A check that failed on an answer of a former owner as such, a miss among them, would fail
/// here.
#[test]
fn a_former_owner_that_misses_each_key_leaves_the_check_as_the_serving_owner_s_part_gave_it() {
    asked_both(false, |found, gave, _| {
        assert_eq!((gave.hit, gave.miss, gave.silent), (0, 3, 0));
        assert_eq!(over_both(found.clone(), Some(gave)), *found);
        assert_eq!(over_both(found.clone(), None), *found);
    });
}

/// A former owner that gives nothing: no session opens inside the deadline, each key is silence, and
/// the owner was asked for the deadline and no longer than twice it. A former owner whose session
/// opened and that falls silent behind it leaves each GET to its deadline: the client ends it there,
/// one deadline behind its start and not at the end of the fixture's resends, which spend themselves
/// well ahead of it. Neither fails a check.
#[test]
fn a_former_owner_that_is_silent_is_asked_to_the_deadline_and_passes() {
    let load = load_of(0, 2);
    let silent = std::cell::Cell::new(true);
    owned(1, &[], |former, pump| {
        let mut kept = Vec::new();
        let mut pump = Muted {
            owner: pump,
            silent: &silent,
        };
        let room = (former.view, former.releases);
        let (gave, end) = former_pass(
            who(1),
            room,
            former.end,
            &mut pump,
            &load,
            SIM_DEADLINE_US,
            &mut kept,
        );
        let nothing = Former {
            asked: 2,
            silent: 2,
            asked_us: gave.asked_us,
            ..Former::default()
        };
        assert_eq!(gave, nothing);
        assert!(
            (SIM_DEADLINE_US..2 * SIM_DEADLINE_US).contains(&gave.asked_us),
            "{gave:?}"
        );
        assert_eq!(kept, ["former: no session opened"]);
        let passed = Checked {
            ok: true,
            open: Some("cold"),
            reason_code: SIM_WORDS.to_owned(),
            first_hit_us: Some(1),
        };
        assert_eq!(over_both(passed.clone(), Some(&gave)), passed);
        // The deadline of this part lies above the fixture's resends, which are spent about 0.7 seconds
        // behind a GET's first send: a client whose resends ended ahead of the deadline would end the
        // GET there.
        let deadline_us = 3 * SIM_DEADLINE_US;
        silent.set(false);
        let (view, releases) = (former.view, former.releases);
        let opened = persistent_client(who(1), view, releases, end, &mut pump, deadline_us);
        let Ok(mut client) = opened else {
            panic!("a session with an owner that answers");
        };
        silent.set(true);
        let began = pump.owner.turn * TURN_US;
        assert_eq!(ask(&mut client, &mut pump, 0, deadline_us), Answer::Silent);
        let waited = pump.owner.turn * TURN_US - began;
        assert!(
            (deadline_us..deadline_us + 50_000).contains(&waited),
            "{waited}"
        );
    });
}

/// A client toward the simulated owner whose session is open, with GETs that stand to the plain cases'
/// deadline.
fn asking_client<'m>(
    ends: Ends<'m>,
    pump: &mut impl Pump<'m, LinkEnd<'m>>,
) -> Client<'m, LinkEnd<'m>> {
    let opened = persistent_client(
        who(1),
        ends.view,
        ends.releases,
        ends.end,
        pump,
        SIM_DEADLINE_US,
    );
    let Ok(client) = opened else {
        panic!("a session with an owner that answers");
    };
    client
}

/// What a former owner gives by kind, over an owner that answers. A key it holds with its bytes is a
/// hit. A key it holds as an object that carries metadata is a hit as well: the GET states a metadata
/// cap of 0 and the owner turns it down as too large, which it does for an object it holds, so the
/// owner named an object for the key though no byte was handed out; a reading by the outcome's kind
/// alone would take `Failed(TooLarge)` for a read that was turned down and pass. A key it does not
/// hold is a miss. The table holds the rest by a GET's end and by who decided it: a status of the
/// owner's is a read it turned down, counted once by its status; a GET that the client's own session
/// ended is one its route did not admit; one that the client's wait ended is silence; and a read that
/// handed out a fragment is a hit however it ended.
#[test]
fn a_former_owner_s_answer_is_a_hit_a_miss_a_read_it_turned_down_one_not_admitted_or_silence() {
    let load = load_of(0, 1);
    let held = filled(&load);
    let carrying = object(9, load.generation, load.bytes);
    let mut objects = stored(&held);
    objects.push((key(9), 1, &carrying));
    owned(1, &objects, |former, pump| {
        let mut client = asking_client(former, pump);
        assert_eq!(ask(&mut client, pump, 0, SIM_DEADLINE_US), Answer::Hit);
        assert_eq!(ask(&mut client, pump, 9, SIM_DEADLINE_US), Answer::Hit);
        assert_eq!(
            read(&mut client, pump, &load_of(9, 1), 9, SIM_WAIT_US),
            Read::Other("Failed(TooLarge)".to_owned())
        );
        assert_eq!(ask(&mut client, pump, 5, SIM_DEADLINE_US), Answer::Miss);
        // A terminal of a GET that the owner answered, which the table's rows change.
        let id = client
            .get(key(5), 0, BODY_CAP as u32, pump.now_us(), SIM_WAIT_US)
            .unwrap();
        let terminal = loop {
            pump.turn(&mut client);
            if let Some(terminal) = client.terminal(id) {
                break terminal;
            }
        };
        assert!(client.retire(id));
        assert_eq!(
            (terminal.outcome, terminal.decided_by),
            (Outcome::Missing, Decider::Owner)
        );
        let rows = [
            (Outcome::Complete, Decider::Owner, false, Answer::Hit),
            (
                Outcome::Incomplete(Status::TimedOut),
                Decider::Wait,
                true,
                Answer::Hit,
            ),
            (
                Outcome::Failed(Status::TimedOut),
                Decider::Wait,
                true,
                Answer::Hit,
            ),
            (
                Outcome::Failed(Status::TooLarge),
                Decider::Cancel,
                false,
                Answer::Hit,
            ),
            (
                Outcome::Failed(Status::TooLarge),
                Decider::Owner,
                false,
                Answer::Hit,
            ),
            (Outcome::Missing, Decider::Owner, false, Answer::Miss),
            (
                Outcome::Failed(Status::Closed),
                Decider::Owner,
                false,
                Answer::Refused(Status::Closed),
            ),
            (
                Outcome::Pressure(Status::ReadOpsPressure),
                Decider::Owner,
                false,
                Answer::Refused(Status::ReadOpsPressure),
            ),
            (
                Outcome::Failed(Status::OwnerUnavailable),
                Decider::Session,
                false,
                Answer::Unrouted,
            ),
            (
                Outcome::Failed(Status::OwnerUnavailable),
                Decider::Wait,
                false,
                Answer::Silent,
            ),
            (
                Outcome::Failed(Status::TimedOut),
                Decider::Wait,
                false,
                Answer::Silent,
            ),
        ];
        for (outcome, decided_by, took, answer) in rows {
            let ended = Terminal {
                outcome,
                decided_by,
                ..terminal
            };
            assert_eq!(
                answered(&ended, took),
                answer,
                "{outcome:?} by {decided_by:?}"
            );
        }
        let mut gave = Former::default();
        let turned_down = Answer::Refused(Status::Closed);
        for answer in [
            turned_down,
            Answer::Unrouted,
            turned_down,
            Answer::Silent,
            Answer::Miss,
        ] {
            gave.count(answer);
        }
        let counted = Former {
            asked: 5,
            miss: 1,
            refused: 2,
            unrouted: 1,
            silent: 1,
            refused_by: vec![Status::Closed],
            ..Former::default()
        };
        assert_eq!(gave, counted);
        assert!(
            !over_both(Checked::failed(None, "read", None), Some(&gave))
                .reason_code
                .contains("former")
        );
        drop(client.close(pump.now_us()));
    });
}

/// A load of keys 4 and 5 through peer `peer` of the simulated owner, whose owner is silent ahead of
/// each PUT whose number, from 1, lies in `quiet`, and which is asked to stop behind PUT `puts`. Gives
/// the tally and the readings of the request at which the load told its first published PUT.
fn load_through(peer: usize, quiet: std::ops::Range<u32>, puts: u32) -> (Tally, Vec<u32>) {
    let load = load_of(4, 2);
    let silent = std::cell::Cell::new(false);
    let mut counted = None;
    owned(peer, &[], |ends, pump| {
        let mut pump = Muted {
            owner: pump,
            silent: &silent,
        };
        let room = (ends.view, ends.releases, ends.sources);
        let opened = carried_client(who(peer), room.0, room.1, room.2, ends.end, &mut pump);
        let Ok(mut client) = opened else {
            panic!("a session with the simulated owner");
        };
        let (readings, told) = (std::cell::Cell::new(0u32), std::cell::Cell::new(Vec::new()));
        let asked = |_: &LinkEnd<'_>| {
            readings.set(readings.get() + 1);
            silent.set(quiet.contains(&readings.get()));
            readings.get() > puts
        };
        let first = || {
            let mut at = told.take();
            at.push(readings.get());
            told.set(at);
        };
        let tally = kept_loading(&mut client, &mut pump, (&load, SIM_WAIT_US), asked, first);
        counted = Some((tally, told.take()));
        drop(client.close(pump.owner.turn * TURN_US));
    });
    counted.expect("the load's tally")
}

/// A load goes on behind a PUT that was not published and counts each PUT by its end. Through the peer
/// that holds PUT permission the first pass is published and the load tells its first published PUT
/// once, behind the first PUT; the owner is silent through the second pass, so both of its PUTs draw no
/// answer; and it answers again for the third pass's first PUT, behind which the load is asked to stop.
/// The tally holds the five PUTs, the last one as the last that was published, no PUT behind it that was
/// not, the third as the first of the load that was not, and one PUT published behind a PUT that was
/// not. Through the peer that holds no PUT permission the owner refuses each PUT with a status, then is
/// silent: two PUTs refused and one unanswered, none published and none told. A load that ended at its
/// first PUT that was not published, as a fill does, would hold three PUTs and one; and one that did not
/// retire such a PUT would find no slot for the PUT behind the second one.
#[test]
fn a_load_goes_on_behind_a_put_that_was_not_published_and_counts_each_by_its_end() {
    let (tally, told) = load_through(1, 3..5, 5);
    assert_eq!(
        told,
        [1],
        "the first published PUT is told once, behind the first PUT"
    );
    let ended = |put: &Option<Timed>| {
        let put = put.as_ref().expect("a PUT");
        (put.key, put.generation, put.end, put.tenure)
    };
    let tenure = Some(SIM_TENURE);
    let counts = (tally.puts, tally.published, tally.refused, tally.unanswered);
    assert_eq!((counts, tally.published_again), ((5, 3, 0, 2), 1));
    assert_eq!(
        ended(&tally.last_published),
        (4, 9, PutEnd::Published, tenure)
    );
    assert_eq!(tally.next_unpublished, None);
    assert_eq!(
        ended(&tally.first_unpublished),
        (4, 8, PutEnd::Unanswered, tenure)
    );
    let (last, first) = (
        tally.last_published.unwrap(),
        tally.first_unpublished.unwrap(),
    );
    assert!(
        first.start_us < first.end_us && first.end_us < last.start_us,
        "{first:?} {last:?}"
    );
    assert!(last.start_us < last.end_us, "{last:?}");
    let (tally, told) = load_through(0, 3..4, 3);
    let counts = (tally.puts, tally.published, tally.refused, tally.unanswered);
    assert_eq!(
        (counts, told, tally.last_published),
        ((3, 0, 2, 1), vec![], None)
    );
    let denied = PutEnd::Refused(Status::PermissionDenied);
    for first in [&tally.first_unpublished, &tally.next_unpublished] {
        let first = first.as_ref().expect("the first PUT");
        assert_eq!(
            (first.key, first.end, first.outcome.as_str()),
            (4, denied, "Failed(PermissionDenied)")
        );
    }
}

/// The tally's three PUTs that bound what the owner published. Behind a published PUT, the first PUT
/// that is not published is the next unpublished one and the first of the load, and a later one moves
/// neither. A PUT published behind them is the last published one, counts as published again, and
/// leaves no PUT behind it unpublished; the first of the load stays. The `LOAD` line states the tally
/// with each PUT's times on the boot clock, the origin and the PUT's count in microseconds, and `null`
/// for a PUT that is none.
#[test]
fn the_load_line_holds_the_keys_the_counts_and_the_puts_that_bound_what_was_published() {
    let put = |key, end: PutEnd, start_us| Timed {
        key,
        generation: 7,
        tenure: (end != PutEnd::Unanswered).then_some((3, 4)),
        end,
        outcome: match end {
            PutEnd::Published => "Published".to_owned(),
            PutEnd::Refused(status) => format!("Failed({status:?})"),
            PutEnd::Unanswered => "Unknown".to_owned(),
        },
        start_us,
        end_us: start_us + 40,
    };
    let puts = [
        put(8, PutEnd::Published, 100),
        put(9, PutEnd::Refused(Status::Closed), 200),
        put(8, PutEnd::Unanswered, 300),
    ];
    let mut tally = Tally::default();
    puts.iter().for_each(|put| tally.count(put.clone()));
    let cut = Tally {
        puts: 3,
        published: 1,
        refused: 1,
        unanswered: 1,
        last_published: Some(puts[0].clone()),
        next_unpublished: Some(puts[1].clone()),
        first_unpublished: Some(puts[1].clone()),
        published_again: 0,
    };
    assert_eq!(tally, cut);
    let load = load_of(8, 2);
    let owner = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 5), OWNER_PORT);
    let refused = json!({
        "key": 9, "generation": 7, "tenure": "3.4", "outcome": "Failed(Closed)",
        "start_boot_ns": 1_000_200_000u64, "end_boot_ns": 1_000_240_000u64,
    });
    let line = json!({
        "owner": "10.0.0.5:7000",
        "keys": [8, 9],
        "puts": 3, "published": 1, "refused": 1, "unanswered": 1,
        "last_published": {
            "key": 8, "generation": 7, "tenure": "3.4", "outcome": "Published",
            "start_boot_ns": 1_000_100_000u64, "end_boot_ns": 1_000_140_000u64,
        },
        "next_unpublished": refused,
        "first_unpublished": refused,
        "published_again": 0,
    });
    assert_eq!(load_stated(owner, &load, &tally, 1_000_000_000), line);
    let again = put(9, PutEnd::Published, 400);
    tally.count(again.clone());
    assert_eq!((tally.published, tally.published_again), (2, 1));
    assert_eq!(tally.last_published, Some(again));
    assert_eq!(
        (&tally.next_unpublished, &tally.first_unpublished),
        (&None, &Some(puts[1].clone()))
    );
    let stated = load_stated(owner, &load, &tally, 0);
    assert_eq!(
        (&stated["next_unpublished"], &stated["published_again"]),
        (&Value::Null, &json!(1))
    );
    let none = load_stated(owner, &load, &Tally::default(), 0);
    assert_eq!(none["last_published"], Value::Null);
    let unanswered = load_stated(owner, &load, &cut, 0);
    let mut out = Vec::new();
    lined(&mut out, "LOAD", &unanswered).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, format!("\nLOAD {unanswered}\n"));
    assert!(
        text.starts_with("\nLOAD {\"first_unpublished\":{\"end_boot_ns\":240000,"),
        "{text}"
    );
}

/// Behind a warm or a cold open the check above takes a miss as no fault, so a check in which every key
/// missed ends with the same `ok` and the same reason as one that read every key. The `UNREACHABLE` line
/// tells the two apart: it states the keys that were read, those that read with exact bytes and those
/// that missed, under the tenure of the session that answered, beside the serving owner's own reason.
/// In the sibling's arm its `former` is `null`; in the arm that asks a former owner it states that
/// owner's answers by kind, how often it was asked, the deadline and how long the asking took. Where
/// the serving owner answered no read the former owner is asked nothing, and its counts stand at 0.
#[test]
fn the_unreachable_line_tells_a_check_in_which_every_key_missed_from_one_that_read_its_keys() {
    let warm = (Opened::Warm, (3, 4));
    let all = |kind: Read| {
        tallied(warm, Some(warm.1), &mut Vec::new(), 0..3u8, |_| {
            (kind.clone(), 5)
        })
    };
    let ((missed, none), (read, each)) = (all(Read::Miss), all(Read::Exact));
    for found in [&missed, &read] {
        assert_eq!(
            (found.ok, found.reason_code.as_str()),
            (true, "opened warm")
        );
    }
    assert_eq!(
        (none.read, none.exact, none.missed, none.answered),
        (3, 0, 3, true)
    );
    assert_eq!(
        (each.read, each.exact, each.missed, each.answered),
        (3, 3, 0, true)
    );
    let load = load_of(0, 3);
    let serving = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 6), OWNER_PORT);
    let sibling = Asking {
        arm: Arm::Sibling,
        place: None,
    };
    let line = unreachable(&sibling, &load, (serving, &missed, &none), None);
    let stated = json!({
        "place": null,
        "arm": "sibling",
        "keys": [0, 2],
        "serving": {
            "owner": "10.0.0.6:7000", "tenure": "3.4", "read": 3, "exact": 0, "missed": 3,
            "reason_code": "opened warm",
        },
        "former": null,
    });
    assert_eq!(line, stated);
    let exact = unreachable(&sibling, &load, (serving, &read, &each), None);
    assert_eq!(
        (&exact["serving"]["exact"], &exact["serving"]["missed"]),
        (&json!(3), &json!(0))
    );
    let asking = Asking {
        arm: Arm::Former {
            owner: Ipv4Addr::new(10, 0, 0, 5),
            deadline_us: 2_500_000,
        },
        place: Some(Place::Behind),
    };
    let gave = Former {
        opened: true,
        tenure: Some((3, 2)),
        asked: 3,
        miss: 1,
        refused: 1,
        silent: 1,
        refused_by: vec![Status::Closed],
        asked_us: 2_761_900,
        ..Former::default()
    };
    let line = unreachable(&asking, &load, (serving, &read, &each), Some(&gave));
    let former = json!({
        "owner": "10.0.0.5:7000", "opened": true, "tenure": "3.2", "asked": 3,
        "hit": 0, "miss": 1, "refused": 1, "unrouted": 0, "silent": 1,
        "refused_by": ["Closed"], "get_deadline_ms": 2500, "asked_ms": 2761, "tenure_moved": false,
    });
    assert_eq!(
        (&line["former"], &line["place"], &line["arm"]),
        (&former, &json!("behind"), &json!("former"))
    );
    // The serving owner answered no read: a refused read is none, and a key that was not read is none.
    let (unread, unanswered) = tallied(warm, Some(warm.1), &mut Vec::new(), 0..3u8, |_| {
        (Read::Other("Failed(Closed)".to_owned()), 5)
    });
    assert_eq!(
        (
            unread.reason_code.as_str(),
            unanswered.read,
            unanswered.answered
        ),
        ("check:read", 1, false)
    );
    let unasked = unreachable(
        &asking,
        &load,
        (serving, &unread, &unanswered),
        Some(&Former::default()),
    );
    assert_eq!(
        (&unasked["former"]["asked"], &unasked["former"]["opened"]),
        (&json!(0), &json!(false))
    );
    assert_eq!(unasked["serving"]["reason_code"], json!("check:read"));
}

/// The words of a load: the fill's, less its count of passes, and the count of the keys that the check
/// reads, below which the load's first key is refused. A load over keys 4 and 5 beside a check of four
/// keys is taken; one from key 3 is refused with both ranges, since the check reads key 3; and the count
/// itself is required and is a key count. What the refusal keeps from a check: a load over a key that
/// the check reads leaves that key at the load's generation, and the check, which is given the fill's
/// generation, reads other bytes there.
#[test]
fn a_load_over_a_key_that_the_check_reads_is_refused_ahead_of_its_first_put() {
    let taken = [
        ("KESTRIKE_EXERCISE_KEYS", "2"),
        ("KESTRIKE_EXERCISE_FIRST_KEY", "4"),
        ("KESTRIKE_EXERCISE_BYTES", "20000"),
        ("KESTRIKE_EXERCISE_GENERATION", "7"),
        ("KESTRIKE_EXERCISE_CHECKED_KEYS", "4"),
    ];
    assert_eq!(load_words(&words(&taken)), Ok(load_of(4, 2)));
    let with = |changed: (&'static str, Option<&'static str>)| {
        let table: Vec<(&str, &str)> = (taken.iter().copied())
            .filter(|(word, _)| *word != changed.0)
            .chain(changed.1.map(|value| (changed.0, value)))
            .collect();
        load_words(&words(&table))
    };
    let met = "the load's keys 3 to 4 meet the keys 0 to 3 that the check reads";
    assert_eq!(
        with(("KESTRIKE_EXERCISE_FIRST_KEY", Some("3"))),
        Err(met.to_owned())
    );
    let unset = "KESTRIKE_EXERCISE_CHECKED_KEYS is not set";
    assert_eq!(
        with(("KESTRIKE_EXERCISE_CHECKED_KEYS", None)),
        Err(unset.to_owned())
    );
    let many = "KESTRIKE_EXERCISE_CHECKED_KEYS=256 is no whole number up to 255";
    assert_eq!(
        with(("KESTRIKE_EXERCISE_CHECKED_KEYS", Some("256"))),
        Err(many.to_owned())
    );
    let passes = "KESTRIKE_EXERCISE_PASSES=2 is not 1: `load` writes until it is asked to stop";
    assert_eq!(
        with(("KESTRIKE_EXERCISE_PASSES", Some("2"))),
        Err(passes.to_owned())
    );
    let checked = load_of(0, 4);
    let held = filled(&checked);
    let line = sim_line();
    owned(1, &stored(&held), |ends, pump| {
        let room = (ends.view, ends.releases, ends.sources);
        let opened = carried_client(who(1), room.0, room.1, room.2, ends.end, pump);
        let Ok(mut client) = opened else {
            panic!("a session with the simulated owner");
        };
        let open = accepted(line.as_ref()).expect("an accepted open");
        let apart = Load {
            generation: 9,
            ..load_of(4, 2)
        };
        let twice = std::cell::Cell::new(0);
        let two = |_: &LinkEnd<'_>| twice.replace(twice.get() + 1) >= 2;
        let wrote = kept_loading(&mut client, pump, (&apart, SIM_WAIT_US), two, || ());
        assert_eq!(wrote.published, 2);
        let (read, _) = served_by(
            open,
            &mut client,
            pump,
            &checked,
            SIM_WAIT_US,
            &mut Vec::new(),
        );
        assert_eq!(read.reason_code, SIM_WORDS);
        let meeting = Load {
            generation: 9,
            ..load_of(3, 2)
        };
        twice.set(0);
        let wrote = kept_loading(&mut client, pump, (&meeting, SIM_WAIT_US), two, || ());
        assert_eq!(wrote.published, 2);
        let (read, counts) = served_by(
            open,
            &mut client,
            pump,
            &checked,
            SIM_WAIT_US,
            &mut Vec::new(),
        );
        assert_eq!(
            (read.reason_code.as_str(), counts.exact),
            ("check:bytes", 3)
        );
        drop(client.close(pump.now_us()));
    });
}

/// A reading holds the boot clock and the time of day, side by side: the span around the reading of the
/// time of day is short, a later reading's boot clock is later by at least the time slept between the
/// two, and the time of day is a date of this century. The `CLOCK` line holds the case, the place and
/// the three values under names that say their clock, and no other member: it states no error of the
/// time of day. The pump of a case counts the boot clock from the reading's own value, so a time the
/// case prints is that value and a count of microseconds.
#[test]
fn a_reading_is_the_boot_clock_and_the_time_of_day_side_by_side_and_the_pump_counts_the_boot_clock()
{
    let first = Reading::taken();
    let pump = Booted {
        origin_ns: first.boot_ns,
    };
    std::thread::sleep(Duration::from_millis(20));
    let (counted_us, second) = (pump.now_us(), Reading::taken());
    assert!(
        first.span_ns < 1_000_000_000 && second.span_ns < 1_000_000_000,
        "{first:?} {second:?}"
    );
    assert!(
        second.boot_ns - first.boot_ns >= 20_000_000,
        "{first:?} {second:?}"
    );
    assert!(
        (20_000..=(second.boot_ns - first.boot_ns) / 1_000).contains(&counted_us),
        "{counted_us}"
    );
    assert_eq!(pump.boot_ns(250), first.boot_ns + 250_000);
    let century = 946_684_800_000_000_000..4_102_444_800_000_000_000u64;
    assert!(century.contains(&first.realtime_ns), "{first:?}");
    let reading = Reading {
        boot_ns: 5,
        realtime_ns: 1_800_000_000_000_000_007,
        span_ns: 3,
    };
    let line = json!({
        "case": "load", "at": "end", "boot_ns": 5, "realtime_ns": 1_800_000_000_000_000_007u64,
        "span_ns": 3,
    });
    assert_eq!(reading.stated("load", "end"), line);
}

/// A fill over the kernel's socket closes with the words of the fill above for each of its ends, and with
/// no word on a port's stop, since no port stands under the socket. A fill that failed a PUT, or that
/// opened no session, does not pass.
#[test]
fn a_fill_over_the_socket_closes_with_the_fill_s_words_and_names_no_port() {
    let asked = Ok(Ended::Asked {
        last: Some((1, 0, 8)),
    });
    let rows = [
        (Ok(Ended::Written), "fill: every pass published", true),
        (
            asked,
            "fill: ended by SIGTERM with pass 1 its last and key 0 at generation 8 its last PUT",
            true,
        ),
        (
            Err("fill: key 2 generation 7: Failed(PermissionDenied)".to_owned()),
            "fill: key 2 generation 7: Failed(PermissionDenied)",
            false,
        ),
        (
            Err("fill: no session opened".to_owned()),
            "fill: no session opened",
            false,
        ),
    ];
    for (ended, line, passes) in rows {
        assert_eq!(
            closed_with_no_port(&ended, "SIGTERM"),
            (line.to_owned(), passes)
        );
    }
}

/// A line names one tenure for an owner's answers, so a session that stood under two tenures ends the
/// check with a reason of its own. A session that is gone behind the last request answered under no
/// second tenure and moves nothing. A former owner whose session moved fails a check that would pass,
/// as `check:former-tenure`; its hit fails the check as a hit whatever else stands, and a reason of the
/// serving owner's own part stays ahead of a moved tenure.
#[test]
fn a_session_that_stood_under_two_tenures_ends_a_passing_check_with_a_reason_of_its_own() {
    assert!(!moved(Some((3, 4)), Some((3, 4))));
    assert!(!moved(Some((3, 4)), None));
    assert!(moved(Some((3, 4)), Some((3, 6))));
    assert!(moved(None, Some((3, 6))));
    let passed = Checked {
        ok: true,
        open: Some("warm"),
        reason_code: "opened warm".to_owned(),
        first_hit_us: Some(9),
    };
    let two = Former {
        opened: true,
        tenure: Some((3, 2)),
        moved: true,
        asked: 1,
        miss: 1,
        ..Former::default()
    };
    let named = Checked::failed(Some("warm"), "former-tenure", Some(9));
    assert_eq!(over_both(passed.clone(), Some(&two)), named);
    let hit = Former {
        hit: 1,
        ..two.clone()
    };
    assert_eq!(
        over_both(passed.clone(), Some(&hit)).reason_code,
        "check:former-hit"
    );
    let failed = Checked::failed(Some("warm"), "bytes", None);
    assert_eq!(over_both(failed.clone(), Some(&two)), failed);
    let one = Former {
        moved: false,
        ..two
    };
    assert_eq!(over_both(passed.clone(), Some(&one)), passed);
}

/// A case states the reading of its end at every end. The value that a case holds from its start writes
/// the `CLOCK` line with `at` `end` when it is dropped, behind the lines the case wrote, and a case that
/// unwinds drops it as well: the line stands behind a body that panicked.
#[test]
fn a_case_states_the_reading_of_its_end_where_it_returns_and_where_it_unwinds() {
    let ends = |out: &[u8]| {
        let text = String::from_utf8_lossy(out).into_owned();
        let line = text
            .strip_prefix("\nCLOCK ")
            .expect("the tag behind a line feed");
        let stated: Value = serde_json::from_str(line).expect("one object");
        (
            stated["case"].clone(),
            stated["at"].clone(),
            stated["boot_ns"].is_u64(),
        )
    };
    let end = (json!("load"), json!("end"), true);
    let mut out = Vec::new();
    drop(Closing {
        out: &mut out,
        case: "load",
    });
    assert_eq!(ends(&out), end);
    let mut out = Vec::new();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _closing = Closing {
            out: &mut out,
            case: "load",
        };
        std::panic::resume_unwind(Box::new("a body that unwinds"));
    }));
    assert!(unwound.is_err());
    assert_eq!(ends(&out), end);
}
