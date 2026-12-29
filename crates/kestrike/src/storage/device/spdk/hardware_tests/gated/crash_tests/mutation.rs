//! The cases of a mutation behind a fill that left the cycle's last key unsent, and of the form's word.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use super::super::super::cell::exercise::acted;
use super::super::super::cell::ops::Class;
use super::super::super::cell::pattern::Act;
use super::super::mutation::{
    Form, mutating, settling, through_both, through_invalidation, unsent,
};
use super::*;

/// The session that the rows of a built ledger stand under.
const UNDER: u64 = 7;

/// The acts of `acts` behind its first fills for the keys of `keys`, as each key's fate alone gives them: a key
/// that is filled twice is invalidated at version 1 and refilled at version 2, a key that ends invalidated is
/// invalidated at version 1, and a key that is filled once takes no act.
fn fated(acts: &Acts, keys: std::ops::RangeInclusive<u64>) -> Vec<(Op, u64, u64)> {
    let of = |key: u64| match acts.fate(key) {
        Fate::Once => vec![],
        Fate::Twice => vec![(Op::Invalidate, key, 1), (Op::Fill, key, 2)],
        Fate::Invalidated => vec![(Op::Invalidate, key, 1)],
    };
    keys.flat_map(of).collect()
}

/// The acts that a mutation lands over `keys` keys, as the fates give them: the first fill of the last key, then
/// the acts of every key up to the later of the first key that is filled twice and the first key that ends
/// invalidated. `None` where no key has one of those two fates.
fn landed(acts: &Acts, keys: u64) -> Option<Vec<(Op, u64, u64)>> {
    let first = |fate: Fate| (0..keys).find(|key| acts.fate(*key) == fate);
    let end = first(Fate::Twice)?.max(first(Fate::Invalidated)?);
    let fill = [(Op::Fill, keys - 1, 1)];
    Some(fill.into_iter().chain(fated(acts, 0..=end)).collect())
}

fn worded(acts: &[Act]) -> Vec<(Op, u64, u64)> {
    let word = |act: &Act| (act.op, act.key, act.version);
    acts.iter().map(word).collect()
}

/// The pattern of `seed` over `keys` keys in one class; a key's fate and the order of the acts read no class.
fn patterned(seed: u64, keys: u64) -> Acts {
    let class = Class {
        metadata: 16,
        body: 48,
    };
    Acts::new(seed, keys, vec![class], &[1]).unwrap()
}

/// The ledger that a fill leaves over `keys` keys: the first fill of every key but the last, under [`UNDER`].
fn left_rows(keys: u64) -> Vec<(Op, u64, u64, u64)> {
    (0..keys - 1).map(|key| (Op::Fill, key, 1, UNDER)).collect()
}

#[test]
fn the_acts_of_a_mutation_end_at_the_later_of_the_first_refill_and_the_first_invalidation_that_stays()
 {
    let (mut both, mut lacking, mut invalidating, mut filling) = (0, 0, 0, 0);
    for (seed, keys) in (0..48).flat_map(|seed| [1, 2, 3, 8, 9].map(|keys| (seed, keys))) {
        let acts = patterned(seed, keys);
        let unsent = unsent(&acts, &rows_of(&left_rows(keys)), UNDER).unwrap();
        let behind = fated(&acts, 0..=keys - 1);
        let whole: Vec<_> = [(Op::Fill, keys - 1, 1)]
            .into_iter()
            .chain(behind.clone())
            .collect();
        assert_eq!(
            worded(&unsent),
            whole,
            "seed {seed}, {keys} keys: the last key's first fill and every act behind it"
        );
        let landed = landed(&acts, keys);
        assert_eq!(
            through_both(&unsent).map(worded),
            landed,
            "seed {seed}, {keys} keys: through the later of the two fates, or none"
        );
        match landed {
            Some(_) => both += 1,
            None => lacking += 1,
        }
        let gone = behind.first().map(|next| vec![whole[0], *next]);
        assert_eq!(
            through_invalidation(&unsent).map(|acts| worded(&acts)),
            gone,
            "seed {seed}, {keys} keys: the fill and the first act of the first key that is invalidated"
        );
        match gone {
            Some(_) => invalidating += 1,
            None => filling += 1,
        }
    }
    assert!(
        both > 0 && lacking > 0 && invalidating > 0 && filling > 0,
        "the patterns hold both fates, lack one, invalidate a key and invalidate none: \
         {both}, {lacking}, {invalidating}, {filling}"
    );
}

#[test]
fn a_ledger_that_is_not_what_a_fill_left_is_refused_by_its_key_and_its_session() {
    // The last key is filled twice, so the pattern holds two fills of it: its first fill alone is the leave.
    let seed = (0..).find(|seed| patterned(*seed, KEYS).fate(KEYS - 1) == Fate::Twice);
    let acts = patterned(seed.unwrap(), KEYS);
    let under = |acts: Vec<(Op, u64, u64)>| -> Vec<(Op, u64, u64, u64)> {
        let row = |(op, key, version)| (op, key, version, UNDER);
        acts.into_iter().map(row).collect()
    };
    let left = left_rows(KEYS);
    let firsts = under((0..KEYS).map(|key| (Op::Fill, key, 1)).collect());
    let whole = [firsts.clone(), under(fated(&acts, 0..=KEYS - 1))].concat();
    let refill = (Op::Fill, KEYS - 1, 2, UNDER);
    assert_eq!(
        whole.last(),
        Some(&refill),
        "the pattern ends on the last key's refill"
    );
    let refused = [
        ("the whole pattern", whole.clone()),
        ("every first fill, the last key's among them", firsts),
        (
            "no fill of the key ahead of the last",
            left[..left.len() - 1].to_vec(),
        ),
        (
            "a refill behind the leave",
            [left.clone(), vec![(Op::Fill, 0, 1, UNDER)]].concat(),
        ),
        (
            "every act but the last key's refill",
            whole[..whole.len() - 1].to_vec(),
        ),
        ("a row under another session", {
            let mut rows = left.clone();
            rows[2].3 = UNDER + 1;
            rows
        }),
        ("no row", Vec::new()),
    ];
    for (what, rows) in refused {
        assert_eq!(
            unsent(&acts, &rows_of(&rows), UNDER),
            Err(
                "the ledger's rows are not the pattern's acts ahead of the first fill of key 7, each once in \
                 order under session 7: mutate sends what a fill left unsent"
                    .to_owned()
            ),
            "{what}"
        );
    }
    assert_eq!(
        unsent(&acts, &rows_of(&left), UNDER).map(|acts| acts.len()),
        Ok(whole.len() - left.len()),
        "the leave itself: every act from the last key's first fill on"
    );
}

/// `left` sends the first fill of every key but the last, each with its row behind the acknowledgment, through
/// the standing fill's own steps ahead of its acts: the fill that a mutation lands behind.
fn left(exercise: &Exercise) -> i32 {
    let connect = commands::remote;
    commands::filled_by(exercise, connect, |call, book, (_, _, session), pattern| {
        let fills = pattern.acts().into_iter().take(pattern.keys as usize - 1);
        for act in fills {
            acted(call, book, session, pattern, act)?;
        }
        Ok(())
    })
}

/// `mutate` runs `mutating` over the owner's own connection on the host's clock, and returns its exit, what it
/// printed and whether it dialed the owner.
fn mutate(exercise: &Exercise) -> (i32, String, bool) {
    let (mut out, dialed) = (Vec::new(), Cell::new(false));
    let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
    let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
        dialed.set(true);
        commands::remote(exercise, acts, opening)
    };
    let exit = mutating(exercise, own_euid(), connect, timing, &mut out);
    (exit, String::from_utf8(out).unwrap(), dialed.get())
}

/// The rows that stand behind `left` over `keys` keys and the acts of `landed` behind them, each under `session`.
fn rows_behind(keys: u64, landed: &[(Op, u64, u64)], session: u64) -> Vec<(Op, u64, u64, u64)> {
    let fills = (0..keys - 1).map(|key| (Op::Fill, key, 1));
    let row = |(op, key, version)| (op, key, version, session);
    fills.chain(landed.iter().copied()).map(row).collect()
}

/// The owner's answer to a get of each key of the cycle, in key order, over a connection of its own.
fn answers(exercise: &Exercise, acts: &Acts) -> Vec<Replied> {
    let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
    let mut call = commands::remote(exercise, acts, &opening).unwrap();
    let get = |key| Request {
        op: Op::Get,
        key,
        version: 0,
        class: acts.class(key),
    };
    let mut answer = |key| call.call(get(key)).unwrap().replied;
    (0..KEYS).map(&mut answer).collect()
}

/// The rows of the cycle's ledger, each as its act with its session.
fn rows(cycle: &Cycle) -> Vec<(Op, u64, u64, u64)> {
    let row = |line: &Line| (line.op, line.key, line.version, line.session);
    cycle.ledger().lines.iter().map(row).collect()
}

/// The first tenure of `cycle` with no instant, over a simulated device of its own; `commands` runs beside it.
fn served<T: Send>(cycle: &Cycle, commands: impl FnOnce() -> T + Send) -> T {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let given = Given::default();
    let (_, done, parks) = tenure(cycle, (&mut rig, &mut doubled), (1, &given), |_| commands());
    assert_eq!(parks, 0, "a tenure with no instant holds at none");
    done
}

#[test]
fn a_mutation_lands_a_row_for_each_act_through_both_fates_and_ends_once_the_record_counts_them_owed()
 {
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let landed =
        landed(acts, KEYS).expect("the pattern fills a key twice and ends one invalidated");
    let (filled, (exit, out, dialed), answers) = served(&cycle, || {
        let filled = left(exercise);
        (filled, mutate(exercise), answers(exercise, acts))
    });
    assert_eq!((filled, exit, dialed), (0, 0, true), "{out}");
    let session = connected(exercise);
    let expected = rows_behind(KEYS, &landed, session);
    assert_eq!(
        rows(&cycle),
        expected,
        "one row for each act, in the pattern's order, under the open's session"
    );
    assert_eq!(
        out,
        format!(
            "\nMUTATED {{\"acts\":{},\"session\":{session}}}\n",
            landed.len()
        )
    );
    let (record, sent) = (cycle.record(1).expect("the answer"), expected.len() as u64);
    assert_eq!(
        (record.instant.as_str(), record.acked, record.owed),
        (super::super::instants::ASKED, sent, sent),
        "the mutation ends once every acknowledged act of the session is owed"
    );
    // The owner serves what the acts left: a key whose last act is a fill hits with the pattern's bytes at that
    // fill's version, and a key whose last act is an invalidation misses. A hit's reply states no version.
    for (key, answer) in (0..KEYS).zip(answers) {
        let last = expected.iter().rev().find(|row| row.1 == key).unwrap();
        match (last.0, &answer) {
            (Op::Fill, Replied::Hit { bytes, .. }) => {
                assert!(
                    acts.intact(key, last.2, bytes),
                    "key {key}: the bytes of {last:?}"
                );
            }
            (Op::Invalidate, Replied::Miss) => {}
            _ => panic!("key {key} answers {answer:?} behind {last:?}"),
        }
    }
}

#[test]
fn a_mutation_exits_2_ahead_of_its_connection_where_the_pattern_lacks_one_of_the_two_fates() {
    // The fixture's seed gives both fates over its 8 keys, and the owner of a cycle's tenure is sized for the
    // cycle's own count of keys: the cycle takes the longest shorter pattern of that seed that lacks a fate.
    let lacking = |keys: &u64| landed(&patterned(SEED, *keys), *keys).is_none();
    let keys = (1..KEYS).rev().find(lacking).expect("one key has one fate");
    let mut cycle = Cycle::new();
    cycle.exercise.keys = keys;
    cycle.acts = cycle.exercise.loaded().unwrap().0;
    let fates: Vec<Fate> = (0..keys).map(|key| cycle.acts.fate(key)).collect();
    assert_eq!(landed(&cycle.acts, keys), None, "{fates:?}");
    let exercise = &cycle.exercise;
    let (filled, mutated) = served(&cycle, || (left(exercise), mutate(exercise)));
    assert_eq!(
        (filled, mutated),
        (0, (2, String::new(), false)),
        "{fates:?}: no line and no dial"
    );
    assert_eq!(
        rows(&cycle),
        rows_behind(keys, &[], connected(exercise)),
        "{fates:?}: the ledger keeps the rows of the fill alone"
    );
}

#[test]
fn a_mutation_exits_2_and_dials_no_owner_ahead_of_a_fill_and_behind_a_fill_that_sent_every_act() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let (early, filled, late) = served(&cycle, || {
        let early = mutate(exercise);
        let filled = fill(exercise, &Given::default()).0;
        (early, filled, mutate(exercise))
    });
    let refused = (2, String::new(), false);
    assert_eq!(early, refused, "no pattern record stands ahead of a fill");
    assert_eq!(filled, 0);
    assert_eq!(late, refused, "the ledger holds the last key's fill");
    let session = connected(exercise);
    let row = |act: Act| (act.op, act.key, act.version, session);
    let whole: Vec<_> = cycle.acts.acts().into_iter().map(row).collect();
    assert_eq!(
        rows(&cycle),
        whole,
        "the ledger keeps the rows of the whole fill alone"
    );
}

/// `Unacked` hands each request to the owner's connection until `passes` of them have passed. It answers the
/// next one itself, as refused under `session`, and sends nothing for it. `asked` lists every request it was
/// handed.
struct Unacked<'a, C> {
    call: C,
    passes: usize,
    session: u64,
    asked: &'a Mutex<Vec<(Op, u64, u64)>>,
}

impl<C: Call> Call for Unacked<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((request.op, request.key, request.version));
        if asked.len() <= self.passes {
            return self.call.call(request);
        }
        Ok(Reply {
            session: self.session,
            replied: Replied::Refused,
        })
    }
}

#[test]
fn a_mutation_ends_at_an_act_with_no_acknowledgment_with_a_row_for_each_act_before_it_and_exits_1()
{
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let landed =
        landed(acts, KEYS).expect("the pattern fills a key twice and ends one invalidated");
    let asked = Mutex::new(Vec::new());
    let (filled, exit, out) = served(&cycle, || {
        let filled = left(exercise);
        let mut out = Vec::new();
        // The mutation ends at the act and reads no clock: a wait for the owner's record would end at once on
        // this one, which gives no reading.
        let timing: Timing<'_> = (&mut || None, &mut |_| {});
        let connect = |exercise: &Exercise, acts: &Acts, opening: &Opening| {
            Ok(Unacked {
                call: commands::remote(exercise, acts, opening)?,
                passes: 1,
                session: opening.session.expect("the open's session"),
                asked: &asked,
            })
        };
        let exit = mutating(exercise, own_euid(), connect, timing, &mut out);
        (filled, exit, out)
    });
    assert_eq!((filled, exit, out.as_slice()), (0, 1, &b""[..]));
    assert_eq!(
        rows(&cycle),
        rows_behind(KEYS, &landed[..1], connected(exercise)),
        "the acknowledged fill keeps its row, and the act that was refused takes none"
    );
    assert_eq!(
        asked.into_inner().unwrap(),
        landed[..2],
        "no act is sent behind the one that took no acknowledgment"
    );
}

#[test]
fn a_mutation_whose_acts_are_not_counted_as_owed_inside_its_limit_exits_1_with_its_rows_standing() {
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let landed =
        landed(acts, KEYS).expect("the pattern fills a key twice and ends one invalidated");
    let (filled, exit, out) = served(&cycle, || {
        let filled = left(exercise);
        let mut out = Vec::new();
        // The first reading starts the wait for the owner's record, and every later one stands past its limit.
        let mut readings = 0_u32;
        let mut clock = || {
            readings += 1;
            Some(if readings == 1 { 0 } else { u64::MAX / 2 })
        };
        let timing: Timing<'_> = (&mut clock, &mut |_| {});
        let exit = mutating(exercise, own_euid(), commands::remote, timing, &mut out);
        (filled, exit, out)
    });
    assert_eq!((filled, exit, out.as_slice()), (0, 1, &b""[..]));
    assert_eq!(
        rows(&cycle),
        rows_behind(KEYS, &landed, connected(exercise)),
        "each act was acknowledged and keeps its row"
    );
}

#[test]
fn a_mutation_whose_line_cannot_be_written_exits_1_with_its_rows_standing() {
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let landed =
        landed(acts, KEYS).expect("the pattern fills a key twice and ends one invalidated");
    let (filled, exit) = served(&cycle, || {
        let filled = left(exercise);
        let timing: Timing<'_> = (&mut clock_us, &mut |pace| std::thread::sleep(pace));
        let mut closed = Refusing(Arc::default());
        let exit = mutating(exercise, own_euid(), commands::remote, timing, &mut closed);
        (filled, exit)
    });
    assert_eq!((filled, exit), (0, 1));
    assert_eq!(
        rows(&cycle),
        rows_behind(KEYS, &landed, connected(exercise))
    );
}

#[test]
fn an_invalidation_sent_again_at_its_key_and_version_is_acknowledged_and_takes_its_row() {
    let cycle = Cycle::new();
    let (exercise, acts) = (&cycle.exercise, &cycle.acts);
    let (filled, sent, first, again, read) = served(&cycle, || {
        let filled = left(exercise);
        let (_, opening) = last_open(exercise, WORKLOAD).unwrap();
        let session = opening.session.expect("the open's session");
        let mut call = commands::remote(exercise, acts, &opening).unwrap();
        let held = Book::open(&exercise.base.state, &exercise.header()).unwrap();
        let (ledger, mut book) = held.expect("the ledger of the fill");
        let unsent = unsent(acts, &ledger, session).unwrap();
        let [fill, gone] = through_invalidation(&unsent).expect("the pattern invalidates a key");
        acted(&mut call, &mut book, session, acts, fill).unwrap();
        let asked = |op, version| Request {
            op,
            key: gone.key,
            version,
            class: acts.class(gone.key),
        };
        // The case sends the first invalidation outside `acted`, so it takes no row. The owner acknowledges it,
        // and the second one stands behind an acknowledged invalidation of the same key and version.
        let first = call
            .call(asked(Op::Invalidate, gone.version))
            .unwrap()
            .replied;
        let again = acted(&mut call, &mut book, session, acts, gone);
        let read = call.call(asked(Op::Get, 0)).unwrap().replied;
        (filled, worded(&[fill, gone]), first, again, read)
    });
    let next = fated(acts, 0..=KEYS - 1)[0];
    assert_eq!(
        sent,
        [(Op::Fill, KEYS - 1, 1), next],
        "the fill and the pattern's next act"
    );
    assert_eq!(
        (filled, first, again, read),
        (0, Replied::Acked, Ok(()), Replied::Miss),
        "the owner acknowledges the invalidation both times, and the key then misses"
    );
    assert_eq!(
        rows(&cycle),
        rows_behind(KEYS, &sent, connected(exercise)),
        "one row for the invalidation, behind its second acknowledgment"
    );
}

/// A variable lookup in which `name` alone is set, to `value`.
fn set(name: &'static str, value: &'static [u8]) -> impl Fn(&str) -> Option<OsString> {
    move |asked| (asked == name).then(|| OsString::from_vec(value.to_vec()))
}

#[test]
fn the_form_s_word_is_read_from_its_variable_alone_and_every_other_value_is_refused_by_one_line() {
    let form = "KESTRIKE_CELL_FORM";
    assert_eq!(Form::read(&set(form, b"held")), Ok(Form::Held));
    assert_eq!(Form::read(&set(form, b"published")), Ok(Form::Published));
    let refusal = Err("KESTRIKE_CELL_FORM: it admits one of held, published".to_owned());
    let refused: [(&'static str, &'static [u8]); 8] = [
        (form, b""),
        (form, b"Held"),
        (form, b"held "),
        (form, b"publish"),
        (form, b"held,published"),
        (form, b"\xff"),
        ("KESTRIKE_CELL_FORMER", b"held"),
        ("KESTRIKE_CELL_INSTANT", b"published"),
    ];
    for (name, value) in refused {
        assert_eq!(Form::read(&set(name, value)), refusal, "{name}={value:?}");
    }
    assert_eq!(Form::read(&|_| None), refusal, "no variable is set");
}

#[test]
fn settle_does_nothing_under_held_hands_published_to_its_caller_and_exits_2_for_a_refused_word() {
    let settled = |name, value| {
        let (mut out, calls) = (Vec::new(), Cell::new(0));
        let published = || {
            calls.set(calls.get() + 1);
            7
        };
        let exit = settling(&set(name, value), &mut out, published);
        (exit, String::from_utf8(out).unwrap(), calls.get())
    };
    let form = "KESTRIKE_CELL_FORM";
    assert_eq!(
        settled(form, b"held"),
        (0, "\nSETTLED {\"form\":\"held\"}\n".to_owned(), 0),
        "held: one line, and the caller's form is not run"
    );
    assert_eq!(
        settled(form, b"published"),
        (7, String::new(), 1),
        "published: the caller's form once, with its status and no line of this function"
    );
    for (name, value) in [(form, &b"release"[..]), ("KESTRIKE_CELL_FORMER", b"held")] {
        assert_eq!(settled(name, value), (2, String::new(), 0), "{name}");
    }
    let mut closed = Refusing(Arc::default());
    assert_eq!(
        settling(&set(form, b"held"), &mut closed, || 7),
        1,
        "held with a line that cannot be written"
    );
}
