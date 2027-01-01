//! Cases of the end record a start sets aside ([`SetAside`]) and of the observer that holds its counts ([`Probe`]): the record's bytes, written out line for line, for counts and stage times that the case gives; that they are the bytes of the starter's record of the same facts; that its publication asks the allocator for nothing; and that the observer asks for nothing of its own where it takes a count.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::super::bringup::{self, ReleaseStage};
use super::runtime::{Observer, Stage};
use super::set_aside::SetAside;
use super::{End, Free, Kind, Probe, Seen};
use crate::bind::HeldDirectory;
use crate::bind::record_step::{RecordStep, SCRIPT, Script};
use crate::instrument::allocations;
use crate::storage::HugepageSize;

/// The run of the cases' start.
const RUN: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

/// A count of `pages` free pages of 2 MiB and none of 1 GiB.
fn free(pages: u64) -> Option<Free> {
    Some(Free::from([(2048, pages), (1_048_576, 0)]))
}

/// A `serve` as its end record holds it ahead of its first stage, with a first count of ten pages.
fn unended() -> End {
    End {
        kind: Kind::Serve,
        run: RUN.to_owned(),
        ready: false,
        failed: String::new(),
        held: String::new(),
        page: HugepageSize::TwoMiB,
        backing: Some(1),
        first: free(10),
        arena: None,
        environment: None,
        second: None,
        view: None,
        third: None,
    }
}

/// The record of a `serve` that is contained behind an attached port, whose stations stage refused and whose release is held at its header pool: it read its second count where its release began, and no count ahead of the arena's release. Each stage's time is one the case gave, all distinct and none zero.
const HELD_AT_A_POOL: &str = "\
format=1
word=serve
run=7c9e6679-7425-40de-944b-e07fc1f90ae7
ready=false
failed=Stations
held=HeaderPool
page=2048kB
backing=1
first=2048kB:10,1048576kB:0
arena=2048kB:9,1048576kB:0
environment=2048kB:7,1048576kB:0
share=2048kB:2,1048576kB:0
second=2048kB:6,1048576kB:0
view=unasked
third=unread
stayed=unread
us.Arena=11
us.Environment=23
us.Registration=5
us.CallerAttach=7
us.PortAttach=3
us.Map=13
us.Verify=17
us.CallerCheck=19
us.View=29
us.HeaderPool=31
us.PayloadPool=37
us.ReceivePool=41
us.PortStart=43
ok=false
";

/// The record the writer forms for facts the case gives it: a refusal at the environment's stage, no stage held, one count behind the arena's stage and one ahead of the arena's release with no view made. It holds the key `noview` and a release that ran to its end to their bytes, and stands for no start's history: the release of a failed initialization makes no read ahead of the arena's release.
const RELEASED: &str = "\
format=1
word=serve
run=7c9e6679-7425-40de-944b-e07fc1f90ae7
ready=false
failed=Environment
held=none
page=2048kB
backing=1
first=2048kB:10,1048576kB:0
arena=2048kB:9,1048576kB:0
environment=unasked
share=unasked
second=unasked
noview=2048kB:9,1048576kB:0
third=unread
stayed=unread
us.Arena=101
ok=false
";

/// A record set aside is published with the counts its start's observer holds and the time of each stage that completed, line for line as the case writes them out, and the starter's record of the same facts holds the same bytes. The publication asks the allocator for nothing.
///
/// The case rejects a contained record that writes another time than the stage took, zero for each among them; one that leaves out the second count its start read where its release began; one that names the count ahead of the arena's release `view` where the start made none; one that holds the mutex of the counts, which the starter's thread takes as well, across the steps of its write; and a contained record whose bytes differ from the starter's record of the same facts.
#[test]
fn a_record_set_aside_is_published_with_its_counts_and_its_times_as_the_starter_s_record_writes_them()
 {
    use bringup::Stage::{
        Arena, CallerAttach, CallerCheck, Environment, HeaderPool, Map, PayloadPool, PortAttach,
        PortStart, ReceivePool, Registration, Stations, Verify, View,
    };
    let counted = allocations();
    drop(std::hint::black_box(Box::new(0u8)));
    assert_ne!(allocations(), counted, "premise: the count counts");

    let stations = [
        (Arena, 11),
        (Environment, 23),
        (Registration, 5),
        (CallerAttach, 7),
        (PortAttach, 3),
        (Map, 13),
        (Verify, 17),
        (CallerCheck, 19),
        (View, 29),
        (HeaderPool, 31),
        (PayloadPool, 37),
        (ReceivePool, 41),
        (PortStart, 43),
    ];
    let held_at_a_pool = Seen {
        arena: Some(free(9)),
        environment: Some(free(7)),
        second: Some(free(6)),
        ..Seen::default()
    };
    let released = Seen {
        arena: Some(free(9)),
        view: Some((false, free(9))),
        ..Seen::default()
    };
    let rows = [
        (
            HELD_AT_A_POOL,
            held_at_a_pool,
            (Stations, Some(ReleaseStage::HeaderPool)),
            &stations[..],
        ),
        (RELEASED, released, (Environment, None), &[(Arena, 101)][..]),
    ];
    for (written, seen, (failed, held), times) in rows {
        let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "set-aside", 0o700);
        let state = HeldDirectory::open(&dir).unwrap();
        let mut aside = SetAside::over(&state, unended()).expect("a second descriptor");
        // The starter's record of the same facts, formed ahead of the count of allocation calls.
        let same = End {
            failed: format!("{failed:?}"),
            held: held.map_or("none".to_owned(), |held| format!("{held:?}")),
            arena: seen.arena.clone(),
            environment: seen.environment.clone(),
            second: seen.second.clone(),
            view: seen.view.clone(),
            ..unended()
        };
        let same = same.record(times).text();
        let seen = Arc::new(Mutex::new(seen));
        // Whether the counts' lock is free where the write's first step begins. The script's list of the steps reached has its room from here.
        let free_at_create = Rc::new(Cell::new(None));
        let (counts, free) = (Arc::clone(&seen), Rc::clone(&free_at_create));
        let observe = move |step: RecordStep| {
            if step == RecordStep::Create {
                free.set(Some(counts.try_lock().is_ok()));
            }
        };
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::with_capacity(64),
            observe: Box::new(observe),
        }));

        let calls = allocations();
        let published = aside.publish(&seen, Stage::Dataplane(failed), held, times);
        let calls = allocations() - calls;
        SCRIPT.set(None);
        assert!(published, "{failed:?}: the record is published");
        assert_eq!(calls, 0, "{failed:?}: the publication's allocation calls");
        let read = std::fs::read_to_string(dir.join("end")).unwrap();
        assert_eq!(read, written, "{failed:?}: the record, line for line");
        assert_eq!(same, written, "{failed:?}: the starter's record");
        assert_eq!(
            free_at_create.get(),
            Some(true),
            "{failed:?}: the counts' lock is given back ahead of the write's first step"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The program's observer of a start whose count reader hands over `given`, a count at each read, each made ahead of the call, with `aside` as the record the start set aside. No read asks the allocator, so an allocation call inside a call of the observer is the observer's own.
fn observing(given: Vec<Option<Free>>, aside: Option<SetAside>) -> Probe {
    let mut given = given.into_iter();
    let read = move || given.next().expect("a count the case gave");
    Probe {
        began: Instant::now(),
        counts: Arc::new(Mutex::new(read)),
        seen: Arc::default(),
        aside,
    }
}

/// Asserts that a copy of a count moves the thread's count of allocation calls, so a count of zero around a call says that the call made none.
fn a_copy_counts() {
    let counted = allocations();
    drop(std::hint::black_box(free(1)));
    assert_ne!(allocations(), counted, "premise: a count's copy counts");
}

/// The start's observer takes its counts on the release's road with nothing asked of the allocator of its own, from each call's entry to its return, and keeps each count where it stands. The runtime tells every start that its release begins behind its port's stop, so a reader may ask the allocator in that call; what the observer does of its own there asks for nothing:
///
/// - where the release begins, for a start whose starter read its second count: the count stays as it is, and the reader, which hands over no count, is not called;
/// - where the release begins, for a start that read no second count: the count is read once, by a reader that moves a count made ahead into the call, and kept;
/// - ahead of the arena's release: the count is read and kept with whether the start made a view.
///
/// The case rejects an observer that takes a copy of a count it keeps, as a read of the second count that answers with a copy does, which the release's call then drops.
#[test]
fn the_start_s_observer_keeps_each_count_of_the_release_s_road_and_copies_none() {
    a_copy_counts();

    let mut came_up = observing(Vec::new(), None);
    came_up.seen.lock().unwrap().second = Some(free(6));
    let calls = allocations();
    came_up.release_begins();
    let calls = allocations() - calls;
    assert_eq!(calls, 0, "the release begins behind a second count");
    let kept = came_up.seen.lock().unwrap().second.clone();
    assert_eq!(kept, Some(free(6)), "the second count stays as it is");

    let mut unread = observing(vec![free(6)], None);
    let calls = allocations();
    unread.release_begins();
    let calls = allocations() - calls;
    assert_eq!(calls, 0, "the release begins with no second count read");
    let kept = unread.seen.lock().unwrap().second.clone();
    assert_eq!(kept, Some(free(6)), "the second count is read and kept");

    let mut released = observing(vec![free(9)], None);
    let calls = allocations();
    released.ahead_of_arena_release(false);
    let calls = allocations() - calls;
    assert_eq!(calls, 0, "ahead of the arena's release");
    let kept = released.seen.lock().unwrap().view.clone();
    assert_eq!(kept, Some((false, free(9))), "the count is kept");
}

/// Behind the environment's stage the start's observer asks the allocator for nothing of its own, from the call's entry to its return, with a record set aside: the environment's probe has turned the network function on by then, and the registration stands ahead. The count is moved into the call by a reader that made it ahead, and kept. The record set aside takes nothing in that call, and reads the count where it is kept once the start is contained: its `environment` pair holds that count.
///
/// The case rejects a record set aside that forms a part of itself in this call, a copy of the pairs it knows from the start's beginning among them, and one that takes a copy of the count.
#[test]
fn the_start_s_observer_asks_the_allocator_for_nothing_behind_the_environment_s_stage_beside_a_record_set_aside()
 {
    use bringup::Stage::{Arena, Environment, Registration};
    a_copy_counts();

    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "observer", 0o700);
    let state = HeldDirectory::open(&dir).unwrap();
    let aside = SetAside::over(&state, unended()).expect("a second descriptor");
    let mut probed = observing(vec![free(9)], Some(aside));
    let calls = allocations();
    probed.completed(Environment);
    let calls = allocations() - calls;
    assert_eq!(calls, 0, "behind the environment's stage");
    let kept = probed.seen.lock().unwrap().environment.clone();
    assert_eq!(kept, Some(free(9)), "the environment's count is kept");

    let times = [(Arena, 11), (Environment, 23)];
    let calls = allocations();
    probed.contained(
        Stage::Dataplane(Registration),
        Some(ReleaseStage::PortStop),
        &times,
    );
    let calls = allocations() - calls;
    assert_eq!(calls, 0, "the containment's word");
    let published = std::fs::read_to_string(dir.join("end")).unwrap();
    let pair = "\nenvironment=2048kB:9,1048576kB:0\n";
    assert!(published.contains(pair), "the record: {published}");
    std::fs::remove_dir_all(dir).unwrap();
}
