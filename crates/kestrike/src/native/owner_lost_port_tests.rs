//! Two owners of one process under the loop of several owners, each with a scripted port on a card that writes
//! until its own reset. The reset of owner 0's card is never shown.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::DeviceStopped;
use super::burst::Port;
use super::ena_reset::tests::Card;
use super::ena_tests::restartable;
use super::env::Environment;
use super::pci_tests::Dir;
use super::registration::ArenaRegistration;
use super::registration_tests::{Recorder, new_arena, ready, watchdog};
use super::watchdog::Watchdog;
use crate::bind::OwnerLock;
use crate::failover::report::Ended;
use crate::host::link::StatusCell;
use crate::host::owner_body::{End, Held, Kept, Owner, Step, Tenure};
use crate::host::owners::{Holding, Over, Owned, Owners};
use crate::host::several::bodies;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::host::time_namespace::Source;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, Storage, Turn};

const ON: u16 = 0x0406;
/// Turns of the loop behind the neighbour's end: 60 seconds of the loop's clock, past its first backoffs.
const TURNS: u32 = 600;

/// A holder whose ranges are always free and whose close is proven at once. It counts each range's lends, which
/// the loop makes on its own thread ahead of a start.
struct Free<'c> {
    closed: bool,
    lends: &'c Cell<[u32; 2]>,
}

impl Holding for Free<'_> {
    type Seat = ();

    fn lend(&mut self, range: usize) -> Option<()> {
        let mut lends = self.lends.get();
        lends[range] += 1;
        self.lends.set(lends);
        (!self.closed).then_some(())
    }

    fn turn(&mut self, _: u64) -> Turn {
        match self.closed {
            true => Turn::Stopped,
            false => Turn::Lending,
        }
    }

    fn close(&mut self, _: u64) {
        self.closed = true;
    }

    fn ended_proof(&mut self, _: usize) -> Option<DeviceStopped> {
        None
    }
}

struct Two {
    dir: PathBuf,
    began: [AtomicU32; 2],
    /// Owner 0's end left its port's lease counted.
    lost: AtomicBool,
    /// Each end: the owner, and whether its registration still counts a device.
    ends: Mutex<Vec<(usize, bool)>>,
}

impl Two {
    fn new() -> Self {
        let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "lost-port", 0o700);
        for owner in 0..2 {
            let mut made = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
            made.create(dir.join(format!("owner.{owner}")))
                .expect("the owner's state directory");
        }
        Self {
            dir,
            began: [AtomicU32::new(0), AtomicU32::new(0)],
            lost: AtomicBool::new(false),
            ends: Mutex::default(),
        }
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.dir);
    }
}

impl Owner for Two {
    type Platform = TestPlatform;
    type Seat = ();
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = ()
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, _: usize, _: Kept) -> Result<(), String> {
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let state = self.dir.join(format!("owner.{owner}"));
        OwnerLock::acquire(&state).map_err(|error| error.to_string())
    }

    fn storage(&self, _: usize) -> Result<Storage<TestPlatform>, String> {
        Ok(crate::storage::warm_sim::storage(1))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, _: usize) -> Result<BufferArena<TestPlatform>, String> {
        Ok(new_arena())
    }

    fn serial(&self) {}

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        let (dir, card) = (Dir::new(ON, Some(true)), Rc::new(Card::default()));
        card.started();
        card.resets.set(held.owner == 1);
        let supervisor = Arc::new(Recorder::new());
        let mut port = restartable(&dir, held.registration, false, supervisor).device(card);
        let earlier = self.began[held.owner].fetch_add(1, Ordering::AcqRel);
        let due = || match held.owner {
            0 => self.began[1].load(Ordering::Acquire) > 0,
            _ => earlier == 0 && self.lost.load(Ordering::Acquire),
        };
        while !held.stop.load(Ordering::Acquire) && !due() {
            std::thread::yield_now();
        }
        assert_eq!(Port::stop(&mut port).is_ok(), held.owner == 1);
        if let Some(proof) = port.stop_proof() {
            held.registration.device_stopped(proof).unwrap();
        }
        Tenure {
            label: Some(Ended::Rerun),
            planned: true,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        Ok(watchdog())
    }

    fn patience(&self) -> Duration {
        Duration::from_millis(50)
    }

    fn room(&self, _: &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, _: usize, _: Step, _: String) {}

    fn ended(&self, owner: usize, end: End) {
        self.ends.lock().unwrap().push((owner, end.unproven));
        if owner == 0 {
            self.lost.store(true, Ordering::Release);
        }
    }
}

#[test]
fn behind_a_port_whose_reset_is_not_shown_the_neighbour_s_next_start_is_refused_by_name() {
    let two = Two::new();
    let said = Mutex::new(Vec::<String>::new());
    let read = RefCell::new(None);
    let lends = Cell::new([0, 0]);
    let (clock, turns, stop) = (Cell::new(0_u64), Cell::new(0_u32), AtomicBool::new(false));
    let words = [AtomicBool::new(false), AtomicBool::new(false)];
    let cells = [0, 1].map(|_| StatusCell::default());
    let ranges = [0, 1].map(|owner| Owned {
        stop: &words[owner],
        cell: &cells[owner],
    });
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let behind = Cell::new(0);
    let mut now_us = || {
        clock.set(clock.get() + 100_000);
        clock.get()
    };
    let mut park = || {
        turns.set(turns.get() + 1);
        assert!(turns.get() < 4_000_000, "the loop ends: {:?}", lends.get());
        let ended = two.ends.lock().unwrap().iter().any(|end| end.0 == 1);
        behind.set(behind.get() + u32::from(ended));
        if behind.get() == TURNS {
            read.replace(Some((lends.get(), said.lock().unwrap().clone())));
            stop.store(true, Ordering::Release);
        }
        std::thread::yield_now();
    };
    let owners = Owners {
        holder: Free {
            closed: false,
            lends: &lends,
        },
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        time: &Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    };
    let ran = bodies(owners, &two, &|line| said.lock().unwrap().push(line)).unwrap();
    assert_eq!(ran.over, Over::Requested);
    assert!(ran.held.contains(&0), "premise: owner 0 ends held");
    let ends = two.ends.lock().unwrap()[..2].to_vec();
    assert_eq!(
        ends,
        [(0, true), (1, false)],
        "premise: the neighbour serves past the lost port's end and then ends whole by its own plan"
    );
    let (started, said) = read.take().expect("the loop runs past the neighbour's end");
    assert_eq!(
        started,
        [1, 1],
        "no owner of a process with a lost port starts again: its rings would come from the heap that the \
         lost port's driver gave its own back to"
    );
    assert!(
        said.iter().any(|line| line.contains("owner 1")),
        "the refusal names the owner that starts no more: {said:?}"
    );
}
