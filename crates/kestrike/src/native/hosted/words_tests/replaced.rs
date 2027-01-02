//! The words `replace` and `purge-replace`, and what the step `get` and the check read of a key that was put twice: over a loopback beside an owner on the simulated link, and over statuses this file forms itself.
//!
//! Every expected reading is formed here from the content generator and SHA-256 directly, and from none of the module's own functions. An owner that answers a key with other bytes than the start put last is planted by a put of this file's own, through the public handle and by no word.

use super::*;

/// The generation of every put of these cases.
const PUTS: u32 = SEED + CYCLE;
/// The bytes of one write of a put's object: 48 of metadata and 30,000 of body.
const WRITE: usize = 48 + 30_000;

/// The later bytes of the put object `number`, by the content generator alone: the bytes that stand behind the key's 32 and the first write's, of the first write's length.
fn later(number: u8) -> Vec<u8> {
    let bytes = crate::soak::content(number, PUTS, 32 + 2 * WRITE);
    bytes[32 + WRITE..].to_vec()
}

/// The fact of a get of the replaced key `number` that returned `what`: the later bytes, with their digest and `:later`, the first bytes, with theirs and `:earlier`, or nothing, as `Missing` with `:missing`.
fn named(number: u8, what: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(48_u32.to_be_bytes());
    hash.update(later(number));
    let digits: String = (hash.finalize().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    match what {
        "later" => format!("{number}.{PUTS}:Complete:{digits}:later"),
        "earlier" => format!("{}:earlier", reading(number, PUTS, 30_000)),
        "missing" => format!("{number}.{PUTS}:Missing:-:missing"),
        other => panic!("{other} names no reading"),
    }
}

/// Puts `bytes` under the key of the put object `number` at the cache version `version`, through `handle` and by no word, and holds that put to `Published`: the plant of an owner that answers a key with other bytes than the start put last.
fn planted(handle: &Handle, number: u8, version: u64, bytes: &[u8]) {
    let (key, _) = derived(number, PUTS, 30_000);
    let deadline_us = handle.now_us() + 30_000_000;
    let put = || {
        let mut lent = handle.lend()?;
        assert!(lent.write(bytes), "the planted object fits");
        let now_us = handle.now_us();
        lent.put(key, version, 48, 30_000, 60_000, now_us, deadline_us)
    };
    let ended = settled(handle, deadline_us, put);
    let published = is(&ended, Outcome::Published);
    assert!(published, "the plant ended {}", outcome(&ended));
}

/// The first bytes of the put object `number`, as its `put` wrote them.
fn first(number: u8) -> Vec<u8> {
    derived(number, PUTS, 30_000).1
}

/// The step `line` through `service`, held to a reply of `ok`.
fn went(service: &mut Service, handle: &Handle, line: &str) -> String {
    let reply = step(service, handle, line);
    assert!(reply.starts_with("ok "), "{line}: {reply}");
    reply
}

/// The request line of `word` for the put object at `place`, under the cases' seed, cycle and limit.
fn at(word: &str, place: u8) -> String {
    format!("{word} --seed 7 --cycle 3 --place {place} --limit-ms 30000")
}

const GET: &str = "get --seed 7 --limit-ms 30000";
const GET_KILLED: &str = "get --seed 7 --limit-ms 30000 --ended killed";

/// The readings of the put objects in a get's reply, behind the fill set's four, and the reply's count of the replaced keys.
fn read_of(reply: &str) -> (Vec<&str>, &str) {
    let pairs = pairs(reply);
    let puts = pairs["get"].split(',').skip(4).collect();
    (puts, pairs["replaced"])
}

/// WHAT A STEP PASSES ON, for a key whose first put stood ahead of an owner change and whose replace stood behind it: the key may not read `Missing`. The owner behind the change published its later bytes, so it holds them. The case stands at the functions that judge a reading, [`cold`] and [`fault`], for both services and the check: a replace that itself met the change has failed its step with `check:owner`, and one behind a `put` that met it is also read through the service, in the relaunched owner's case.
///
/// The case rejects a rule that asks the place of the key's first put alone, which [`spared`] answers: that place stands ahead of the change, and such a rule passes the miss.
#[test]
fn a_key_replaced_behind_an_owner_change_may_not_miss_though_its_first_put_stood_ahead() {
    let puts = [Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1)];
    let replace = |puts_ahead: usize| Replaced {
        object: puts[0],
        purged: false,
        puts: puts_ahead,
    };
    // The change stands at the second put. One put stood ahead of a replace ahead of it, and two ahead of one behind it.
    let (ahead, behind) = (replace(1), replace(2));
    assert!(spared(&puts, 1, 0), "the first put's place may miss");
    assert!(cold(&puts, &[ahead], 1, 0));
    assert!(!cold(&puts, &[behind], 1, 0));
    let judged = |replace: Replaced| {
        let cold = cold(&puts, &[replace], 1, 0);
        fault(Reading::Missing, Some(replace), cold, true)
    };
    assert_eq!(judged(ahead), None);
    assert_eq!(judged(behind), Some("get"));
}

/// WHAT A STEP PASSES ON, for the same key under the word that the earlier owner was killed: the first bytes of a key whose replace stood behind the owner change are the fact `earlier`, whatever the word says. Recovery may retain an earlier publication of a key that was not written since; this key was. The case stands at [`cold`] and [`fault`], as the case above does and for its reason.
///
/// The case rejects a rule that asks the place of the key's first put alone: that place stands ahead of the change, and such a rule passes the first bytes under the word. It also holds the purge's rule at that function: the first bytes of a key that `purge-replace` put are the fact `purged` at a cold place and under the word as well.
#[test]
fn a_key_replaced_behind_an_owner_change_may_not_return_its_first_bytes_though_the_owner_was_killed()
 {
    let puts = [Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1)];
    let replace = |puts_ahead: usize, purged: bool| Replaced {
        object: puts[0],
        purged,
        puts: puts_ahead,
    };
    let judged = |replace: Replaced, killed: bool| {
        let cold = cold(&puts, &[replace], 1, 0);
        fault(Reading::Earlier, Some(replace), cold, killed)
    };
    assert_eq!(judged(replace(1, false), true), None);
    assert_eq!(judged(replace(1, false), false), Some("earlier"));
    assert_eq!(judged(replace(2, false), true), Some("earlier"));
    assert_eq!(judged(replace(1, true), true), Some("purged"));
    assert_eq!(judged(replace(2, true), false), Some("purged"));
    // A walk's code is the first of the three facts that one of its readings names, and `get` for a walk the deadline cut.
    let faults = [Some("earlier"), None, Some("purged")];
    assert_eq!(verdict(true, faults.into_iter()), Some("purged"));
    assert_eq!(verdict(false, faults.into_iter()), Some("get"));
    assert_eq!(
        verdict(true, [Some("earlier"), Some("get")].into_iter()),
        Some("get")
    );
    assert_eq!(verdict(true, [None, None].into_iter()), None);
}

/// A replaced key stands once in the walk of a get, at the place of its first put: an object that `put` published at two places and that was then replaced is read at the first alone, and an object that was not replaced is read at each place it stands, as before. The case rejects a walk by the published objects alone, which reads the replaced key twice, and one that drops the second place of every object.
#[test]
fn a_replaced_key_is_walked_at_the_place_of_its_first_put_alone() {
    let (first, second) = (Object::put(SEED, CYCLE, 0), Object::put(SEED, CYCLE, 1));
    let puts = [first, second, first, second];
    let replaced = [Replaced {
        object: first,
        purged: true,
        puts: 4,
    }];
    assert_eq!(walked(&puts, &replaced).collect::<Vec<_>>(), [0, 1, 3]);
    assert_eq!(walked(&puts, &[]).collect::<Vec<_>>(), [0, 1, 2, 3]);
}

/// A status of the puts' fact `puts`, whose gets read the fill set whole and then `reads`, with `counts` as its fact `replaced`, where it states one, and `session` as its pair of that name, where it states one; every other fact as a service states it that ran each step of [`SEED`].
fn scripted(puts: &str, reads: &[String], counts: Option<&str>, session: Option<&str>) -> String {
    let mut status = status(4, 100);
    status.insert("put", puts.to_owned());
    let gets = [filled(), reads.to_vec()].concat();
    status.insert("get", gets.join(","));
    status.remove("replaced");
    let stated = [("replaced", counts), ("session", session)];
    for (fact, text) in stated {
        if let Some(text) = text {
            status.insert(fact, text.to_owned());
        }
    }
    line(&status)
}

/// The pair `session` of a status whose two puts are 100 and 101: the first at endpoint 0 under one owner boot nonce and the tenure 1.2, and the second as `arm` asks it, under the same owner for a control, at endpoint 0 under another nonce for `restart` and at endpoint 1 for `takeover`, each of the two at the tenure 2.2.
fn owned(arm: Arm) -> String {
    let (was, new) = ("a0".repeat(16), "a1".repeat(16));
    let later = match arm {
        Arm::Control => format!("0:{was}:1.2"),
        Arm::Restart => format!("0:{new}:2.2"),
        Arm::Takeover => format!("1:{new}:2.2"),
    };
    format!("100.{PUTS}:0:{was}:1.2,101.{PUTS}:{later}")
}

/// `check requests` over a status of a replaced key, for each of the two words, under each arm, with the word that the earlier owner was killed and without it. The status holds two puts and the replace of the first key between them, so under an event arm the replace stands ahead of the change, and its gets read the first key once and the second put's object whole.
///
/// The later bytes pass everywhere. The first bytes of a key that `purge-replace` put give `check:purged` under every arm and either word. Those of a key that `replace` put give `check:earlier`, but under an event arm with the word, where they pass. `Missing` gives `check:get` under a control and passes under an event arm. The case rejects a check that passes the first bytes under a control with the word, one that passes them under an event arm without it, one that passes them behind a purge, and one that takes the word for leave to miss under a control.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn the_check_fails_the_first_bytes_of_a_replaced_key_by_its_word_its_arm_and_the_owner_s_end() {
    let second = reading(101, PUTS, 30_000);
    for word in ["replace", "purge-replace"] {
        let purged = word == "purge-replace";
        let ending = if purged {
            "Acknowledged:Published"
        } else {
            "Published"
        };
        let puts = format!("100.{PUTS}:Published,100.{PUTS}:{word}:{ending},101.{PUTS}:Published");
        for arm in [Arm::Control, Arm::Restart, Arm::Takeover] {
            let session = owned(arm);
            let event = arm != Arm::Control;
            for killed in [false, true] {
                let checked = |what: &str, counts: &str| {
                    let reads = [named(100, what), second.clone()];
                    let status = scripted(&puts, &reads, Some(counts), Some(&session));
                    super::super::check(Some(&status), SEED, CYCLE, (4, 100), arm, killed)
                };
                let told = format!("{word} under {arm:?}, killed {killed}");
                assert_eq!(
                    checked("later", "later:1,earlier:0,missing:0"),
                    None,
                    "{told}"
                );
                let earlier = match (purged, event && killed) {
                    (true, _) => Some("check:purged"),
                    (false, true) => None,
                    (false, false) => Some("check:earlier"),
                };
                let read = checked("earlier", "later:0,earlier:1,missing:0");
                assert_eq!(read, earlier, "{told}");
                let missing = (!event).then_some("check:get");
                let read = checked("missing", "later:0,earlier:0,missing:1");
                assert_eq!(read, missing, "{told}");
            }
        }
    }
}

/// `check requests` over statuses of a replaced key that a service does not state, or states of another run than the one its arm names, each with the code of the first fact that does not hold.
///
/// The fact `replaced` is the status's own count, held to the names of its own get fact: a count of another reading, one that counts a key more, and a status that states none give `check:replaced`. A reading of a replaced key passes only by the one fact this file forms for it: the later digest with no name or under the name `earlier`, the first digest under the name `later`, a name behind the reading of a key that was not replaced, and a replaced key read at the second place of its object too give `check:get`. The puts' fact holds passing writes alone: a replace that ended otherwise than published, one that met an owner change, one whose purge was not acknowledged, one of an object that no put ahead of it published, a second one of one key and a put of a key behind its replace give `check:put`. And under an event arm a key whose replace stands behind the last put, the one behind the change, may neither miss nor return its first bytes under the word that the earlier owner was killed: the owner behind the change published it. The case rejects a check that reads the counts from the status alone, one that reads a name and no digest, and one that asks the place of the first put alone.
#[cfg_attr(
    miri,
    ignore = "derives the fill set's megabytes byte by byte, which the interpreter runs for minutes"
)]
#[test]
fn the_check_turns_away_a_status_whose_count_name_or_write_of_a_replaced_key_does_not_hold() {
    let (second, later) = (reading(101, PUTS, 30_000), named(100, "later"));
    let ahead = format!("100.{PUTS}:Published,100.{PUTS}:replace:Published,101.{PUTS}:Published");
    let one = "later:1,earlier:0,missing:0";
    let control = |puts: &str, reads: &[String], counts: Option<&str>| {
        let status = scripted(puts, reads, counts, None);
        check(Some(&status), SEED, CYCLE, (4, 100), Arm::Control)
    };
    let whole = [later.clone(), second.clone()];
    assert_eq!(control(&ahead, &whole, Some(one)), None);
    for counts in [
        Some("later:0,earlier:1,missing:0"),
        Some("later:2,earlier:0,missing:0"),
        Some("later:0,earlier:0,missing:0"),
        Some("1,0,0"),
        None,
    ] {
        let read = control(&ahead, &whole, counts);
        assert_eq!(read, Some("check:replaced"), "{counts:?}");
    }
    // A status of no replaced key states three zeroes, and one that states none is turned away as well.
    let plain = format!("100.{PUTS}:Published,101.{PUTS}:Published");
    let both = [reading(100, PUTS, 30_000), second.clone()];
    assert_eq!(
        control(&plain, &both, Some("later:0,earlier:0,missing:0")),
        None
    );
    assert_eq!(control(&plain, &both, None), Some("check:replaced"));
    let unnamed = later.strip_suffix(":later").unwrap().to_owned();
    let misnamed = format!("{unnamed}:earlier");
    let first_as_later = format!("{}:later", reading(100, PUTS, 30_000));
    for read in [unnamed, misnamed, first_as_later] {
        let reads = [read.clone(), second.clone()];
        assert_eq!(
            control(&ahead, &reads, Some(one)),
            Some("check:get"),
            "{read}"
        );
    }
    let named_once = [reading(100, PUTS, 30_000), format!("{second}:later")];
    assert_eq!(control(&plain, &named_once, Some(one)), Some("check:get"));
    // An object put at two places and then replaced is read at the first alone.
    let twice = format!("100.{PUTS}:Published,100.{PUTS}:Published,100.{PUTS}:replace:Published");
    assert_eq!(
        control(&twice, std::slice::from_ref(&later), Some(one)),
        None
    );
    let at_both = [later.clone(), later.clone()];
    let two = Some("later:2,earlier:0,missing:0");
    assert_eq!(control(&twice, &at_both, two), Some("check:get"));
    for entry in [
        "replace:Expired",
        "replace:OwnerChanged",
        "purge-replace:Expired:-",
        "purge-replace:Acknowledged:Unknown",
        "purge-replace:Published",
        "replace:Acknowledged:Published",
        "replace",
    ] {
        let puts = format!("{plain},100.{PUTS}:{entry}");
        assert_eq!(
            control(&puts, &whole, Some(one)),
            Some("check:put"),
            "{entry}"
        );
    }
    let unput = format!("{plain},102.{PUTS}:replace:Published");
    let again = format!("{ahead},100.{PUTS}:purge-replace:Acknowledged:Published");
    let early = format!("100.{PUTS}:replace:Published,{plain}");
    // A put of the first bytes behind the replace of their key is no write a start makes.
    let reput = format!("{ahead},100.{PUTS}:Published");
    for puts in [unput, again, early, reput] {
        assert_eq!(
            control(&puts, &whole, Some(one)),
            Some("check:put"),
            "{puts}"
        );
    }
    // The replace behind the last put: the owner behind an event arm's change published the key.
    let behind = format!("{plain},100.{PUTS}:replace:Published");
    let event = |puts: &str, what: &str, counts: &str, killed: bool| {
        let reads = [named(100, what), second.clone()];
        let status = scripted(puts, &reads, Some(counts), Some(&owned(Arm::Restart)));
        super::super::check(Some(&status), SEED, CYCLE, (4, 100), Arm::Restart, killed)
    };
    let (missed, earlier) = ("later:0,earlier:0,missing:1", "later:0,earlier:1,missing:0");
    assert_eq!(event(&behind, "later", one, false), None);
    assert_eq!(event(&behind, "missing", missed, true), Some("check:get"));
    assert_eq!(
        event(&behind, "earlier", earlier, true),
        Some("check:earlier")
    );
    assert_eq!(event(&ahead, "missing", missed, false), None);
    assert_eq!(event(&ahead, "earlier", earlier, true), None);
}

/// The two words over a loopback, with no owner change: beside the link's owner a service fills, puts two objects, and replaces the first by `replace` and the second by `purge-replace`. Each word's reply reads `ok` with its own pair, the puts' fact states the four writes in their order, and the next `get` reads each key once, at its put's place, with the digest of its later bytes under the name `later`, and counts two. The check holds that status, and its line counts the same.
///
/// Then the owner answers with the earlier bytes, which a put of this file plants under each key in turn, at a version above both writes. Under the key that `replace` put, the `get` reads `failed` with `check:earlier` and counts one earlier, with the word that the earlier owner was killed as without it: this start saw no owner change. The check gives the same code under a control, with the word and without. Other bytes under that key read with no name and fail by `check:get`, as they did before. Under the key that `purge-replace` put, the first bytes give `check:purged`, which stands ahead of `check:earlier` where both keys read so.
///
/// The case rejects a `get` that holds a replaced key to its first bytes, one that names no reading, one that takes the word for leave with no owner change seen, and one that reads the purged key's first bytes as the replaced key's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_replaced_key_reads_its_later_bytes_by_name_and_its_first_bytes_fail_the_get_and_the_check() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    went(&mut service, &handle, &at("put", 1));
    let replaced = went(&mut service, &handle, &at("replace", 0));
    assert_eq!(pairs(&replaced)["replace"], "100.10:Published");
    assert_eq!(pairs(&replaced)["attempts"], "1");
    let purged = went(&mut service, &handle, &at("purge-replace", 1));
    let stated = pairs(&purged);
    assert_eq!(stated["purge-replace"], "101.10:Acknowledged:Published");
    assert_eq!(stated["us"].split(',').count(), 2, "{purged}");
    let got = went(&mut service, &handle, GET);
    let both = "later:2,earlier:0,missing:0";
    assert_eq!(
        read_of(&got),
        (
            vec![named(100, "later").as_str(), named(101, "later").as_str()],
            both
        )
    );
    let told = step(&mut service, &handle, "status");
    let writes = "100.10:Published,101.10:Published,100.10:replace:Published,101.10:purge-replace:Acknowledged:Published";
    assert_eq!(pairs(&told)["put"], writes);
    assert_eq!(pairs(&told)["replaced"], both);
    assert_eq!(pairs(&told)["get"], pairs(&got)["get"]);
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        None,
        "{told}"
    );
    assert_eq!(returned(Some(&told)), Some([2, 0, 0]));

    // The owner answers the first key with its first bytes.
    planted(&handle, 100, 3, &first(100));
    let one = "later:1,earlier:1,missing:0";
    for line in [GET, GET_KILLED] {
        let got = step(&mut service, &handle, line);
        assert!(
            got.starts_with("failed code=check:earlier "),
            "{line}: {got}"
        );
        let reads = vec![named(100, "earlier"), named(101, "later")];
        assert_eq!(read_of(&got).0, reads, "{line}");
        assert_eq!(read_of(&got).1, one, "{line}");
    }
    let told = step(&mut service, &handle, "status");
    for killed in [false, true] {
        let read = super::super::check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control, killed);
        assert_eq!(read, Some("check:earlier"), "killed {killed}: {told}");
    }
    assert_eq!(returned(Some(&told)), Some([1, 1, 0]));

    // Other bytes under it: the second object's first bytes, which are neither of its own writes.
    planted(&handle, 100, 4, &first(101));
    let got = step(&mut service, &handle, GET);
    assert!(got.starts_with("failed code=check:get "), "{got}");
    let (reads, counts) = read_of(&got);
    let other = reading(101, PUTS, 30_000).replacen("101.", "100.", 1);
    assert_eq!(reads, [other.as_str(), named(101, "later").as_str()]);
    assert_eq!(counts, "later:1,earlier:0,missing:0");
    let told = step(&mut service, &handle, "status");
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:get")
    );

    // The owner answers both keys with their first bytes: the purged key's code stands first.
    planted(&handle, 100, 5, &first(100));
    planted(&handle, 101, 3, &first(101));
    for line in [GET, GET_KILLED] {
        let got = step(&mut service, &handle, line);
        assert!(
            got.starts_with("failed code=check:purged "),
            "{line}: {got}"
        );
        assert_eq!(read_of(&got).1, "later:0,earlier:2,missing:0", "{line}");
    }
    let told = step(&mut service, &handle, "status");
    for killed in [false, true] {
        let read = super::super::check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control, killed);
        assert_eq!(read, Some("check:purged"), "killed {killed}: {told}");
    }
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// The two words name an object that a `put` of this start published and that it has not replaced: for an object that was never put, and for one that was replaced already, each word's reply is `failed` with the code `check:object` and no pair, no request is sent, and the service keeps nothing of the step. The word `put` is turned away the same way for an object that a word replaced: the start sends no first bytes behind the later ones, which the owner would publish over them whatever their versions.
///
/// That no put was sent is read at the word's own seam: a word that puts reads the rows ahead of its submit ([`READ`]), and the case fails on such a read. That no purge was sent is read at the owner: an acknowledged invalidate of version 1 fences that version for good, so behind the refused `purge-replace` a put of this file at version 1 under the same key still ends `Published`. The puts' fact then holds the one put and the one replace that passed.
///
/// The case rejects a word that replaces whatever it is asked, one that replaces a key a second time, one that purges ahead of its look at the object, and a `put` that sends a replaced key's first bytes again.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_word_sends_no_request_for_an_object_that_was_never_put_or_was_replaced_already() {
    let gate = Arc::default();
    let runtime = roomy(&gate);
    let (handle, mut service) = (runtime.handle(), Service::default());
    went(&mut service, &handle, &at("put", 0));
    let refused = |service: &mut Service, place: u8, words: &[&'static str]| {
        for word in words.iter().copied() {
            let submits = move || panic!("{word} reads its rows for a put of place {place}");
            READ.set(Some(Box::new(submits)));
            let reply = step(service, &handle, &at(word, place));
            READ.set(None);
            assert_eq!(reply, "failed code=check:object", "{word} of place {place}");
        }
        // No invalidate of version 1 reached the owner: it publishes that version under the key.
        planted(&handle, 100 + place, 1, &first(100 + place));
    };
    refused(&mut service, 1, &["replace", "purge-replace"]);
    went(&mut service, &handle, &at("replace", 0));
    refused(&mut service, 0, &["put", "replace", "purge-replace"]);
    let told = step(&mut service, &handle, "status");
    assert_eq!(
        pairs(&told)["put"],
        "100.10:Published,100.10:replace:Published"
    );
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A `purge-replace` whose purge ends otherwise than `Acknowledged` sends no put. The owner goes silent behind the start's one put, so the invalidate of the word draws no receipt: the reply reads `failed` with `check:purge`, its pair names the purge's ending and `-` for the put, it states one time and no attempt, and the puts' fact keeps that entry, which the check turns away with `check:put`. The key is not replaced in the start's books: a `replace` of it behind that step is taken as the first and sends its put.
///
/// That no put was sent is read at the word's own seam, as in the case above. The case rejects a word that puts behind any ending of its purge, and one that puts where the purge did not start.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_purge_that_does_not_end_acknowledged_is_followed_by_no_put() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    // The owner answers nothing from here on.
    gate.silent.store(true, Ordering::SeqCst);
    let submits = || panic!("the word reads its rows for a put behind its purge");
    READ.set(Some(Box::new(submits)));
    let line = "purge-replace --seed 7 --cycle 3 --place 0 --limit-ms 1500";
    let reply = step(&mut service, &handle, line);
    READ.set(None);
    assert!(
        reply.starts_with("failed code=check:purge purge-replace=100.10:"),
        "{reply}"
    );
    let stated = pairs(&reply);
    let (purge, put) = stated["purge-replace"][7..]
        .split_once(':')
        .expect("two endings");
    assert!(purge != "Acknowledged" && put == "-", "{reply}");
    assert_eq!(stated["attempts"], "0");
    assert!(stated["us"].parse::<u64>().is_ok(), "one time: {reply}");
    let told = step(&mut service, &handle, "status");
    let kept = format!("100.10:Published,100.10:purge-replace:{purge}:-");
    assert_eq!(pairs(&told)["put"], kept);
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:put")
    );
    // The start holds the key as not replaced: a replace of it sends its put, which no owner answers.
    let again = step(
        &mut service,
        &handle,
        "replace --seed 7 --cycle 3 --place 0 --limit-ms 300",
    );
    assert!(
        again.starts_with("failed code=check:replace replace=100.10:"),
        "{again}"
    );
    assert!(pairs(&again)["attempts"] != "0", "{again}");
    dropped(&gate, runtime);
}

/// Replaced keys behind an owner that was started again. A service puts three objects and replaces the first by `replace` and the second by `purge-replace`; the owner is then relaunched at its address from another boot nonce, over an empty store, and a fourth `put` meets the change. The `get` behind it passes over what the cold owner misses, names each replaced key `missing` and counts two, and the check holds the status under `restart`.
///
/// Then the relaunched owner answers the first key with its first bytes, which this file plants. The `get` reads `failed` with `check:earlier`; told that the earlier owner was killed it reads `ok`, names the key `earlier` and counts it. The check does the same under `restart`, by its word. A key whose first put stood ahead of the change and whose replace stands behind it is another matter: the third object is replaced at the relaunched owner, which published the put ahead of that replace, so the step passes, and its first bytes fail the `get` and the check with `check:earlier` under the word too, while the first key's pass. Last, the first bytes under the key that `purge-replace` put fail both with `check:purged`, whatever the word says.
///
/// The case rejects a `get` that passes the first bytes with no word, one that fails them under the word behind a change it saw, one that asks the place of a key's first put alone and so takes the word for a key that was written behind the change, and one that passes a purged version under any word.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn behind_a_relaunched_owner_a_replaced_key_may_miss_and_its_first_bytes_pass_only_under_the_word_that_the_owner_was_killed()
 {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let ahead = [
        at("put", 1),
        at("put", 2),
        at("replace", 0),
        at("purge-replace", 1),
    ];
    for line in ahead {
        went(&mut service, &handle, &line);
    }
    let active = handle.peer().and_then(|row| row.session.active);
    let shard = active.expect("endpoint 0 holds a session").shard;
    ordered(&gate, Order::Relaunch(shard.get(), 2));
    went(&mut service, &handle, &at("put", 3));
    let checked = |service: &mut Service, killed: bool| {
        let told = step(service, &handle, "status");
        super::super::check(Some(&told), SEED, CYCLE, (4, 100), Arm::Restart, killed)
    };

    let got = went(&mut service, &handle, GET);
    let (reads, counts) = read_of(&got);
    let (third, fourth) = ("102.10:Missing:-".to_owned(), reading(103, PUTS, 30_000));
    assert_eq!(
        reads,
        [
            named(100, "missing"),
            named(101, "missing"),
            third.clone(),
            fourth.clone()
        ]
    );
    assert_eq!(counts, "later:0,earlier:0,missing:2");
    assert_eq!(checked(&mut service, false), None);

    // The relaunched owner answers the first key with its first bytes.
    planted(&handle, 100, 1, &first(100));
    let got = step(&mut service, &handle, GET);
    assert!(got.starts_with("failed code=check:earlier "), "{got}");
    assert_eq!(checked(&mut service, false), Some("check:earlier"));
    let got = went(&mut service, &handle, GET_KILLED);
    let (reads, counts) = read_of(&got);
    assert_eq!(
        reads,
        [
            named(100, "earlier"),
            named(101, "missing"),
            third,
            fourth.clone()
        ]
    );
    assert_eq!(counts, "later:0,earlier:1,missing:1");
    assert_eq!(checked(&mut service, true), None);
    assert_eq!(checked(&mut service, false), Some("check:earlier"));

    // The third key's first put stood ahead of the change and its replace stands behind it: its first bytes pass under no word.
    went(&mut service, &handle, &at("replace", 2));
    let got = went(&mut service, &handle, GET_KILLED);
    assert_eq!(read_of(&got).0[2], named(102, "later"));
    planted(&handle, 102, 3, &first(102));
    let got = step(&mut service, &handle, GET_KILLED);
    assert!(got.starts_with("failed code=check:earlier "), "{got}");
    let (reads, counts) = read_of(&got);
    assert_eq!(
        reads,
        [
            named(100, "earlier"),
            named(101, "missing"),
            named(102, "earlier"),
            fourth
        ]
    );
    assert_eq!(counts, "later:0,earlier:2,missing:1");
    assert_eq!(checked(&mut service, true), Some("check:earlier"));

    // The first bytes of the purged key pass under no word either.
    planted(&handle, 102, 4, &later(102));
    planted(&handle, 101, 3, &first(101));
    for line in [GET, GET_KILLED] {
        let got = step(&mut service, &handle, line);
        assert!(
            got.starts_with("failed code=check:purged "),
            "{line}: {got}"
        );
        assert_eq!(read_of(&got).1, "later:1,earlier:2,missing:0", "{line}");
    }
    assert_eq!(checked(&mut service, true), Some("check:purged"));
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}

/// A word whose put another owner published than the put ahead of it fails its step with `check:owner`. The owner is relaunched behind the start's one put, and no `put` met the change: the `replace` puts again until the successor publishes, and its reply reads `failed` with its ending as `OwnerChanged`; a `purge-replace` behind it, whose purge the successor acknowledges, ends the same way. Neither feeds the pair `session`, which still states the one put, nor a first hit, and neither replaces the key in the start's books. The puts' fact keeps both entries, and the check turns the status away with `check:put`.
///
/// The case rejects a word that passes wherever its put is published, which leaves a start that saw no change with a key its next `get` reads as cold, and one that takes the reading of a change over from the word `put`.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_replace_that_another_owner_published_than_the_put_ahead_of_it_fails_by_its_own_code() {
    let gate: Arc<Gate> = Arc::default();
    let runtime = roomy(&gate);
    let handle = runtime.handle();
    let mut service = warmed(&handle);
    let before = stated(&handle, "100.10");
    let active = handle.peer().and_then(|row| row.session.active);
    let shard = active.expect("endpoint 0 holds a session").shard;
    ordered(&gate, Order::Relaunch(shard.get(), 2));
    let replaced = step(&mut service, &handle, &at("replace", 0));
    assert!(
        replaced.starts_with("failed code=check:owner replace=100.10:OwnerChanged "),
        "{replaced}"
    );
    let purged = step(&mut service, &handle, &at("purge-replace", 0));
    let ending = "failed code=check:owner purge-replace=100.10:Acknowledged:OwnerChanged ";
    assert!(purged.starts_with(ending), "{purged}");
    let told = step(&mut service, &handle, "status");
    let facts = pairs(&told);
    assert_eq!(facts["session"], before);
    assert!(!facts.contains_key("first_hit_us"), "{told}");
    let kept = "100.10:Published,100.10:replace:OwnerChanged,100.10:purge-replace:Acknowledged:OwnerChanged";
    assert_eq!(facts["put"], kept);
    assert_eq!(
        check(Some(&told), SEED, CYCLE, (4, 100), Arm::Control),
        Some("check:put")
    );
    // The start holds the key as its put left it and saw no change: the get reads the later bytes as other bytes.
    let got = step(&mut service, &handle, GET);
    assert!(got.starts_with("failed code=check:get "), "{got}");
    assert_eq!(read_of(&got).1, "later:0,earlier:0,missing:0");
    assert_eq!(runtime.stop().outcome, Outcome::Stopped);
}
