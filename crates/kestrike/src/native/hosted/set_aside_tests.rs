//! Cases of the end record a start sets aside ([`SetAside`]): its bytes, written out line for line, for counts and stage times that the case gives; that they are the bytes of the starter's record of the same facts; and that its publication asks the allocator for nothing.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use super::super::bringup::{self, ReleaseStage};
use super::runtime::Stage;
use super::set_aside::SetAside;
use super::{End, Free, Kind, Seen};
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

/// The record of a `serve` that is contained behind a failed initialization of its environment, whose release ran to its end: it read one count, behind its arena's stage, and one ahead of the arena's release, with no view made.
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
/// The case rejects a contained record that writes another time than the stage took, zero for each among them; one that leaves out the second count its start read where its release began; one that names the count ahead of the arena's release `view` where the start made none; one that holds the lock of the counts, which the starter's thread takes as well, across the steps of its write; and a list of pairs of its own beside the starter's, which the comparison with [`End::record`] holds to one.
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
