//! LISTED-AT-TAKEOVER over [`Takeover::run`]: which listings refuse, and where the sequence asks for its listing.

use super::tests::{
    Card, a_holds_c_registered, b_host, c_host, c_pair, card_after_cas, fence_owner, holder_of,
    instance_of, marked, stored_c, taken, volume_now, with_c,
};
use super::*;
use crate::failover::records::{ERA, EventKind, Host};
use crate::failover::restart::tests as restart_tests;
use crate::failover::restart::tests::{Stored, host as owner_host, shard_now};
use crate::failover::takeover::tests::shard_record;
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store_tests::{client, shard, stored};
use std::cell::{Cell, RefCell};

type Listed = Result<Vec<String>, Unlisted>;

const STRAY: &str = "i-0eeeeeeeeeeeeeee0";

fn id(host: Host) -> String {
    instance_of(host).as_str().to_owned()
}

fn over<'a>(store: &Shared, attachments: Attachments<'a>) -> Takeover<'a> {
    Takeover {
        restart: restart_tests::restart_of(shard(), holder_of(c_host())),
        target: Target::of(&shard_now(store)),
        attachments,
    }
}

fn fenced() -> Shared {
    let store = restart_tests::store(shard_record(), with_c());
    fence_owner(&store);
    store
}

/// The host whose entry reads gone here ran on C's instance.
fn reused() -> Shared {
    let mut volume = with_c();
    volume.push(EventKind::Attach, b_host(), ERA).unwrap();
    let entry = volume.events.last_mut().unwrap();
    (entry.kind, entry.instance) = (EventKind::Gone, Some(instance_of(c_host())));
    restart_tests::store(shard_record(), marked(volume))
}

fn starts(store: &Shared, listed: &Listed) -> bool {
    let answer = |volume: &VolumeId| {
        assert_eq!(*volume, restart_tests::volume_id());
        listed.clone()
    };
    let (before, volume) = (stored(store), volume_now(store));
    let mut card = card_after_cas(store, c_pair(), c_host(), &a_holds_c_registered());
    let ran = over(store, Attachments(&answer)).run(&mut client(store), &stored_c(), &mut card);
    match ran {
        Ok(_) => {
            assert_eq!(shard_now(store), taken(&shard_record(), c_host()));
            true
        }
        Err(refused) => {
            assert_eq!((refused.check, refused.recovery), (Check::Unfenced, None));
            assert!(card.log.is_empty(), "a device command");
            assert_eq!((stored(store), volume_now(store)), (before, volume));
            false
        }
    }
}

#[test]
fn a_takeover_refuses_another_listed_instance_and_a_whole_listing_without_its_own() {
    let (own, owner) = (id(c_host()), id(owner_host()));
    let unreadable = String::new;
    let cases: [(&str, Listed, bool); 13] = [
        ("its own alone", Ok(vec![own.clone()]), true),
        ("its own twice", Ok(vec![own.clone(), own.clone()]), true),
        (
            "the marked owner",
            Ok(vec![own.clone(), owner.clone()]),
            false,
        ),
        (
            "the marked owner first",
            Ok(vec![owner.clone(), own.clone()]),
            false,
        ),
        ("the marked owner alone", Ok(vec![owner.clone()]), false),
        ("a stray", Ok(vec![own.clone(), STRAY.to_owned()]), false),
        ("nothing", Ok(Vec::new()), false),
        ("a failed listing", Err(Unlisted), true),
        ("an unreadable entry", Ok(vec![unreadable()]), true),
        (
            "an unreadable entry beside its own",
            Ok(vec![own.clone(), unreadable()]),
            true,
        ),
        (
            "an entry of another form",
            Ok(vec!["i-0foreign".to_owned()]),
            true,
        ),
        (
            "the owner behind an unreadable entry",
            Ok(vec![unreadable(), owner.clone()]),
            false,
        ),
        (
            "the owner ahead of an unreadable entry",
            Ok(vec![owner, unreadable()]),
            false,
        ),
    ];
    for (name, listed, expected) in cases {
        let store = fenced();
        assert_eq!(starts(&store, &listed), expected, "{name}");
        if !expected {
            assert!(starts(&store, &Ok(vec![own.clone()])), "{name}, then clean");
        }
    }
    let reused = reused();
    assert!(
        starts(&reused, &Ok(vec![own])),
        "a gone entry binds C's instance"
    );
}

/// The owner's instance is attached again once the volume record is read, so a listing taken ahead of that read is
/// clean.
#[test]
fn a_host_attached_again_as_the_takeover_reads_the_volume_record_refuses_it() {
    let store = fenced();
    let recorder = Recorder::new(&store);
    let seen = RefCell::new(Vec::new());
    let listed = |_: &VolumeId| {
        seen.borrow_mut().push(recorder.take());
        let read = Request::Read(Key::Volume(restart_tests::volume_id()));
        let mut ids = vec![id(c_host())];
        if seen.borrow().concat().contains(&read) {
            ids.push(id(owner_host()));
        }
        Ok(ids)
    };
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let mut traced = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let refused = over(&store, Attachments(&listed)).run(&mut traced, &stored_c(), &mut card);
    assert_eq!(refused.unwrap_err().check, Check::Unfenced);
    let reads = vec![
        Request::Read(Key::Shard(shard())),
        Request::Read(Key::Volume(restart_tests::volume_id())),
    ];
    assert_eq!(*seen.borrow(), [reads], "one listing, behind both reads");
    assert_eq!(recorder.take(), [], "no request behind the refusal");
}

#[test]
fn a_takeover_that_its_records_refuse_asks_for_no_listing() {
    let asked = Cell::new(0);
    let listed = |_: &VolumeId| {
        asked.set(asked.get() + 1);
        Ok(vec![id(c_host())])
    };
    let unmarked = restart_tests::store(shard_record(), with_c());
    let absent = Stored(Err(Local::Absent));
    let stale = |store: &Shared| {
        let mut takeover = over(store, Attachments(&listed));
        takeover.target.attempts += 1;
        takeover
    };
    let fenced = fenced();
    let rows = [
        (
            &unmarked,
            over(&unmarked, Attachments(&listed)),
            stored_c(),
            Check::Unfenced,
        ),
        (&fenced, stale(&fenced), stored_c(), Check::Stale),
        (
            &fenced,
            over(&fenced, Attachments(&listed)),
            absent,
            Check::Local(Local::Absent),
        ),
    ];
    for (store, takeover, local, expected) in rows {
        let mut card = Card::new(c_pair(), &a_holds_c_registered());
        let refused = takeover.run(&mut client(store), &local, &mut card);
        assert_eq!(refused.unwrap_err().check, expected);
        assert_eq!(asked.get(), 0, "{expected:?}");
    }
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let reason = || "the step refuses the records".to_owned();
    let refused = over(&fenced, Attachments(&listed)).run_vetted(
        &mut client(&fenced),
        &stored_c(),
        &mut card,
        |_, _, _| Err(reason()),
    );
    assert_eq!(refused.unwrap_err().check, Check::Unvetted(reason()));
    assert_eq!(
        asked.get(),
        0,
        "a takeover that lists ahead of its vetting step asks for a listing here"
    );
    let mut card = card_after_cas(&fenced, c_pair(), c_host(), &a_holds_c_registered());
    let taken_over =
        over(&fenced, Attachments(&listed)).run(&mut client(&fenced), &stored_c(), &mut card);
    assert!(
        taken_over.is_ok(),
        "the same records under a step that admits them"
    );
    assert_eq!(asked.get(), 1, "one listing behind the step");
}
