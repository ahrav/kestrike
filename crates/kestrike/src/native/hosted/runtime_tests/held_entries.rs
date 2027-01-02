//! A get that the client ended keeps its entry of the completion table while its first CANCEL is due, and behind each CANCEL that the transport takes exactly that get's entry is free. Each round starts a runtime whose polling thread runs the runtime's body over the simulated link, and the whole scene runs on that thread, between two turns. The runtime's clock there is the lock's script of it, one round of 100 microseconds a turn, so no thread and no clock of the host decide a reading of the scene. The case's own thread waits for the scene's last step and then reads the runtime's public stop. The transport is the link's end behind a wrapper of the case's own, which takes every frame of a turn's sends, one frame or none, as the scene says, and writes down each GET and each CANCEL frame that a send call was offered: its request number, its key, its status and whether the link took it.
//!
//! One scene runs in two rounds under an owner that takes no turn once the session is active. In the first the link takes each get's first GET frame ahead of every ending, and the transport takes no frame from there. In the second the transport takes no frame from ahead of the submit, so no GET frame of the four leaves the client. Four gets fill the table's four entries and the session's four request slots. One is cancelled, one has a deadline of 300 ms, and two have the longest deadline, one second: in the first round the engine's own wait ends those two 693 ms behind their first GET frame, and in the second, where no ladder runs for a get whose first GET frame was not taken, their deadline does.
//!
//! With every ticket read or cancelled and every completion dropped, the table counts four entries in use at each turn until the clock has passed the longest deadline, the link has taken no CANCEL, and a fifth get is refused `Busy`. The transport then takes one frame a turn, and the link takes the four CANCELs within [`DRAIN_TURNS`] turns. Behind each of those turns the count is four less the CANCEL frames the link took, each such frame bears the request number and the key of one get of the scene and the status of that get's ending, each get once, and the entries a get finds free are the entries of exactly the gets whose CANCEL the link took. The case reads the free entries by probes: gets submitted until one is refused `Busy`, whose tickets name the entries they took, each cancelled ahead of the next turn, while it still waits in its entry, so no probe reaches the driver. Behind the fourth CANCEL the transport takes every frame again, and one turn more offers it no CANCEL. The round ends with the runtime's stop, whose report reads `Stopped`.
//!
//! The expected values are worked by hand. A get that the engine's wait or its deadline ended counts under `timed_out` and sends its CANCEL with status 17, and one that a cancel ended counts under `cancelled` and sends status 18: three and one in each round. A get that the wait ended for want of an answer reads `Failed` with status 19, and one that its deadline ended reads `Expired` with no status. Four CANCELs at one frame a turn leave in four turns where each turn's one frame is a CANCEL.
//!
//! The case rejects an engine that retires a decided get while its CANCEL is still due, and, by its second round alone, one that does so for a get of which no GET frame left the client. It rejects a turn that drops a cancel, whose get then ends by the wait and counts four under `timed_out`, and a CANCEL that bears another get's request number or key. By its read of the free entries it rejects a turn that reports a retirement under the key of another start, which frees the entry of a get whose CANCEL is still due. By its quiet turn it rejects a CANCEL that is offered again behind its take, and by the phase's bound a drain that leaves a due CANCEL unoffered.

use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::task::Poll;
use std::thread;

use super::super::handle::{Handle, Shell, Taken, Ticket};
use super::super::lock::SIMULATED_US;
use super::super::runtime::{OnLoan, Parts, serve, spawn};
use super::{Gate, SEED, link_config, one_row, stop_returned};
use crate::native::bringup::{ReleaseReport, ReleaseStage};
use crate::net::driver::{Outcome, Refusal};
use crate::net::driver_tests::{Linked, linked};
use crate::net::rules::{Message, frames_of};
use crate::net::{
    DatagramError, Datagrams, Kind, Outgoing, PacketLease, PacketPool, Received, SessionState,
};

/// The scene's gets, which fill the table's entries and the session's request slots.
const GETS: usize = 4;

/// One round of simulated time, in microseconds.
const ROUND_US: u64 = 100;

/// The turns a round's scene ends within: two seconds of simulated time. A scene that stands longer fails here, so no clock of the host bounds it.
const TURNS: u64 = 20_000;

/// The turns within which the link takes the four CANCELs once the transport takes one frame a turn: twice the four turns that four CANCELs take where each turn's one frame is a CANCEL, so four turns whose frame is another stand inside the bound.
const DRAIN_TURNS: u64 = 8;

/// The key of a probe, which no get of the scene bears.
const PROBE: [u8; 32] = [0xB0; 32];

/// The wait of the get that its deadline ends first, in microseconds. It is shorter than the engine's own wait for a get that draws no answer, which the link's client ends 693 ms behind its first GET frame: 30 resends from 3 ms, doubled three times, and one wait behind the last (`3 + 6 + 12 + 28 × 24`).
const SHORT_US: u64 = 300_000;

/// The longest wait a get of the scene is given, in microseconds: longer than the engine's own wait.
const LONG_US: u64 = 1_000_000;

/// How far past the longest deadline the clock goes while the transport still takes no frame, in microseconds.
const PAST_US: u64 = 100_000;

/// The status of a CANCEL for a get that the engine's wait or its deadline ended, and for one that a cancel ended.
const TIMED_OUT: u16 = 17;
const CANCELLED: u16 = 18;

/// The status a get reads that the engine's wait ended for want of an answer.
const OWNER_UNAVAILABLE: u16 = 19;

/// One GET or CANCEL frame that a send call of the transport was offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Framed {
    /// Whether the link took the frame's datagram.
    taken: bool,
    kind: Kind,
    request: u64,
    key: [u8; 32],
    status: u16,
}

/// What the scene says of the link between two turns, and what the transport wrote down.
#[derive(Default)]
struct Wire {
    /// The datagrams the transport still takes, where the scene bounds them; it takes every one while none is set.
    room: Cell<Option<usize>>,
    /// Whether the owner's side takes no turn.
    silent: Cell<bool>,
    /// Each GET and each CANCEL frame that a send call was offered, in order.
    frames: RefCell<Vec<Framed>>,
}

impl Wire {
    /// The recorded frames of `kind`.
    fn of(&self, kind: Kind) -> Vec<Framed> {
        let frames = self.frames.borrow();
        (frames.iter().filter(|frame| frame.kind == kind).copied()).collect()
    }

    /// The CANCEL frames the link took, in order.
    fn cancels_taken(&self) -> Vec<Framed> {
        let mut cancels = self.of(Kind::Cancel);
        cancels.retain(|frame| frame.taken);
        cancels
    }
}

/// The link's end behind the scene's word: a send takes as many datagrams as [`Wire::room`] leaves, with no error, and hands the link no other; each GET and CANCEL frame of the batch is written down, taken or not.
struct Watched<'t, D> {
    end: &'t mut D,
    wire: &'t Wire,
}

impl<'a, D: Datagrams<'a>> Datagrams<'a> for Watched<'_, D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.end.receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.end.reclaim();
    }

    fn egress_exceeded(&mut self) -> Poll<Option<u64>> {
        self.end.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        let room = self.wire.room.get();
        let offered = room.map_or(batch.len(), |room| room.min(batch.len()));
        let taken = match offered {
            0 => 0,
            _ => self.end.send(&batch[..offered])?,
        };
        self.wire.room.set(room.map(|room| room - taken));
        let mut frames = self.wire.frames.borrow_mut();
        for (at, datagram) in batch.iter().enumerate() {
            let mut bytes = datagram.header.to_vec();
            for piece in &datagram.payload {
                bytes.extend_from_slice(piece.bytes());
            }
            // Every frame of the datagram: a poll's GET frames leave packed.
            let headers =
                frames_of(&bytes).filter_map(|frame| Message::decode(0, 0, 0, frame).header);
            for header in headers.filter(|header| matches!(header.kind, Kind::Get | Kind::Cancel)) {
                frames.push(Framed {
                    taken: at < taken,
                    kind: header.kind,
                    request: header.request,
                    key: header.key,
                    status: header.status,
                });
            }
        }
        Ok(taken)
    }
}

/// One round of the scene, and the stop behind it. With `sent` the link takes each get's first GET frame ahead of every ending, and the transport takes no frame from there; without it the transport takes no frame from ahead of the submit.
///
/// The round starts a runtime of four entries whose polling thread runs the runtime's body over the simulated link beside its owner, in simulated time from zero, and reports a release of the port's proven stop alone, since the link has no stage to release. The scene's step runs on that thread behind each turn, with the handle and the count of the turns finished; behind it the owner's side takes its turn unless the wire says it is silent, and the clock moves one round on. Behind the step that answers false the thread tells this one, the clock stands, and the body turns with no step until the stop closes admission.
fn round(sent: bool) {
    let named = if sent { "sent" } else { "unsent" };
    let mut config = link_config();
    config.entries = GETS as u32;
    // The product's idle sleep, at which a turn asks for no wait.
    config.idle_sleep_us = 0;
    let valid = (config.validate()).expect("the link's configuration with four entries");
    let (table, charged) = valid.table();
    let shell = Shell::new(table, charged.config.clients.len());
    let (ran, scene_ran) = mpsc::channel();
    let started = spawn(shell, move |shell, tell| {
        // The production timer's script on the polling thread: each reading that the body and the scene take there is the scene's.
        SIMULATED_US.set(Some(0));
        let wire = Wire::default();
        let handle = shell.handle();
        let mut step = steps(sent, &wire);
        let pools = charged.config.dataplane.pools.clone();
        let sizes = (
            charged.config.dataplane.reserve,
            charged.config.clients[0].batch,
        );
        linked(SEED, &pools, sizes, charged.config.body_cap, |link| {
            let Linked {
                mut end,
                arena,
                view,
                releases,
                mut owner,
            } = link;
            let nonce = |nonce: &mut [u8; 16]| {
                *nonce = [0xC0; 16];
                Ok(())
            };
            let parts = Parts {
                view,
                releases: std::slice::from_ref(releases),
                arena,
            };
            let (mut budget, mut turns, mut ran) = (charged.budget, 0, Some(ran));
            let mut watched = Watched {
                end: &mut end,
                wire: &wire,
            };
            let between = |_| {
                // Behind the scene's last step the clock stands, and the body turns until the stop closes admission.
                if ran.is_none() {
                    return;
                }
                turns += 1;
                let more = step(&handle, turns);
                if !wire.silent.get() {
                    owner.turn(handle.now_us());
                }
                SIMULATED_US.set(Some(turns * ROUND_US));
                if !more {
                    // The case's thread waits on this word; where it is gone, the case has failed there.
                    let _ = ran.take().map(|ran| ran.send(()));
                }
            };
            let loan = OnLoan::new(&mut watched);
            let lent = || tell.send(Ok(Vec::new()));
            let served = serve(
                &charged,
                shell,
                loan,
                parts,
                &mut budget,
                nonce,
                lent,
                between,
            );
            assert_eq!(served, Ok(()), "the body ran to the close of admission");
        });
        Ok(ReleaseReport {
            stages: vec![ReleaseStage::PortStop],
        })
    });
    let runtime = started.expect("the link starts");
    if scene_ran.recv().is_err() {
        // The scene failed on the polling thread, which dropped its end of the word as it unwound: the stop resumes that thread's panic here.
        let _ = runtime.stop();
        unreachable!("round {named}: the scene ended with no word and no panic");
    }
    // The table stands drained, with no ticket, loan or completion out: the runtime's stop returns, and its report reads the proven stop's outcome.
    let stopper = thread::spawn(move || runtime.stop());
    let report = stop_returned(&Gate::default(), stopper);
    assert_eq!(report.outcome, Outcome::Stopped, "round {named}");
}

/// One get of the scene.
#[derive(Debug, Clone, Copy)]
struct Get {
    key: [u8; 32],
    ticket: Ticket,
    /// What the get's ticket reads once it has ended, and `None` for the get that the scene cancels.
    reads: Option<(Outcome, Option<u16>)>,
    /// The status its CANCEL bears.
    cancel: u16,
    /// Whether its ticket was read or cancelled and its completion dropped.
    read: bool,
    /// Whether the link took its CANCEL.
    told: bool,
}

/// Where a round stands between two turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    /// The owner takes its turns, and the round waits for the session.
    Opens,
    /// The four gets stand submitted since the turn it holds, and the round waits for a GET frame of each.
    Submitted(u64),
    /// One get is cancelled, and the round waits for the other three to end.
    Ending,
    /// Nothing of the four is with the service, and the clock runs past the longest deadline.
    Held,
    /// The transport takes one frame a turn, from the turn it holds.
    Draining(u64),
    /// The link took each get's CANCEL, and the transport takes every frame again. It holds the CANCEL frames that the send calls were offered by then.
    Quiet(usize),
}

/// The entries a get finds free, in entry order. Probe gets are submitted until one is refused `Busy`, which a table of four entries does within five, and each probe is cancelled in this call, with no turn between. A probe adds no frame and no debt: it waits queued in its entry, which is owed nothing until a turn's `Table::next` hands its start out, and `Table::cancel` takes a queued request out of the inbox and settles its entry at once (`Phase::Queued => self.inbox.unlink(&mut self.entries, at)`), where it notes a cancel for the polling side for a driven request alone. So no turn is handed a probe's start or its cancel, and the driver forms no frame of one.
fn free_entries(handle: &Handle) -> Vec<u32> {
    let mut probes = Vec::new();
    loop {
        match handle.get(PROBE, 0, handle.now_us() + LONG_US) {
            Ok(probe) => probes.push(probe.ticket),
            Err(refused) => {
                assert_eq!(refused.cause, Refusal::Busy, "a full table refuses a probe");
                break;
            }
        }
    }
    let mut free: Vec<u32> = probes.iter().map(|probe| probe.entry).collect();
    for probe in probes {
        assert!(handle.cancel(probe), "the cancel ends its probe");
    }
    free.sort_unstable();
    free
}

/// The fetch counters the scene reads, over the client's life, as the last finished turn left them: the first GET frames the transport took, the gets the wait ended, the gets a cancel ended, and every get decided.
fn counted(handle: &Handle) -> (u64, u64, u64, u64) {
    let fetch = handle.counters().fetch.expect("a turn has finished");
    let first: u64 = fetch.first_sends.iter().sum();
    let outcomes = fetch.outcomes;
    (
        first,
        outcomes.timed_out,
        outcomes.cancelled,
        outcomes.total(),
    )
}

/// The step of one round's scene, which runs behind each turn and answers whether the scene goes on. With `sent` the link takes each get's first GET frame ahead of every ending, and the transport takes no frame from there; without it the transport takes no frame from ahead of the submit.
fn steps(sent: bool, wire: &Wire) -> impl FnMut(&Handle, u64) -> bool {
    let named = if sent { "sent" } else { "unsent" };
    let mut scene = Scene::Opens;
    let mut gets: Vec<Get> = Vec::new();
    let (mut base, mut submitted_us) = ((0, 0, 0, 0), 0);
    move |handle, turn| {
        assert!(
            turn < TURNS,
            "the round {named} stands at {scene:?} behind {turn} turns"
        );
        let in_use = handle.counters().entries_in_use;
        let told = wire.cancels_taken();
        // From the submit until the transport takes a frame again, each get holds its entry and the link took no CANCEL: the service's own ticket and completion hold it first, and behind their read and drop the get's due CANCEL alone.
        if matches!(scene, Scene::Submitted(_) | Scene::Ending | Scene::Held) {
            assert_eq!(
                (in_use, told.len()),
                (GETS as u64, 0),
                "round {named}: an entry left the count ahead of its get's CANCEL, at {scene:?} behind turn {turn}"
            );
        }
        match scene {
            Scene::Opens if one_row(handle).session.state == SessionState::Active => {
                assert_eq!(in_use, 0, "the table stands empty ahead of the scene");
                // The owner takes no turn from here, so it answers no get of the scene and no CANCEL.
                wire.silent.set(true);
                if !sent {
                    wire.room.set(Some(0));
                }
                (base, submitted_us) = (counted(handle), handle.now_us());
                // The two gets of the longest deadline: the engine's wait ends them first where their first GET frame was taken, and their deadline where it was not.
                let long = match sent {
                    true => (Outcome::Failed, Some(OWNER_UNAVAILABLE)),
                    false => (Outcome::Expired, None),
                };
                let short = (Outcome::Expired, None);
                let waits = [LONG_US, LONG_US, LONG_US, SHORT_US];
                let reads = [Some(long), Some(long), None, Some(short)];
                for (at, (wait_us, reads)) in waits.into_iter().zip(reads).enumerate() {
                    let key = [0xA1 + at as u8; 32];
                    let submitted = handle.get(key, 0, submitted_us + wait_us);
                    gets.push(Get {
                        key,
                        ticket: submitted.expect("an entry is free").ticket,
                        reads,
                        cancel: if reads.is_some() {
                            TIMED_OUT
                        } else {
                            CANCELLED
                        },
                        read: false,
                        told: false,
                    });
                }
                scene = Scene::Submitted(turn);
            }
            Scene::Opens => {}
            Scene::Submitted(at) => {
                let offered = wire.of(Kind::Get);
                let of = |key: [u8; 32]| offered.iter().filter(move |frame| frame.key == key);
                let each = gets.iter().all(|get| of(get.key).count() > 0);
                let (first, _, _, decided) = counted(handle);
                let there = match sent {
                    true => first - base.0 == GETS as u64,
                    false => each,
                };
                if !there {
                    assert!(
                        turn < at + 8,
                        "a send call is offered each get's first GET frame"
                    );
                    return true;
                }
                // The round's first reading is the transport's own record: a send call was offered a GET frame of each get, and the link took one of each where the round sends them and none where it does not. The engine's count of first frames taken says the same.
                for get in &gets {
                    let taken = of(get.key).filter(|frame| frame.taken).count();
                    assert_eq!(
                        (of(get.key).count() > 0, taken),
                        (true, usize::from(sent)),
                        "round {named}: the GET frames of key {:#x}: {offered:?}",
                        get.key[0]
                    );
                }
                assert_eq!(first - base.0, if sent { GETS as u64 } else { 0 });
                // Each get is the engine's, which formed a GET frame of it, and none has ended.
                assert_eq!(decided, base.3, "a get ended ahead of the scene's endings");
                let pending = |get: &Get| matches!(handle.take(get.ticket), Taken::Pending);
                assert!(gets.iter().all(pending), "a get ended: {gets:?}");
                // From here the transport takes no frame.
                wire.room.set(Some(0));
                let cancelled = gets.iter_mut().find(|get| get.reads.is_none());
                let cancelled = cancelled.expect("the scene cancels one get");
                assert!(handle.cancel(cancelled.ticket), "the cancel ends its get");
                cancelled.read = true;
                scene = Scene::Ending;
            }
            Scene::Ending => {
                for get in gets.iter_mut().filter(|get| !get.read) {
                    match handle.take(get.ticket) {
                        Taken::Pending => {}
                        Taken::Done(completion) => {
                            assert_eq!(
                                Some((completion.outcome(), completion.status())),
                                get.reads,
                                "the get of key {:#x} behind turn {turn}",
                                get.key[0]
                            );
                            get.read = true;
                        }
                        Taken::Gone => panic!("the scene reads each ticket once"),
                    }
                }
                if gets.iter().all(|get| get.read) {
                    let (_, timed_out, cancelled, _) = counted(handle);
                    assert_eq!(
                        (timed_out - base.1, cancelled - base.2),
                        (3, 1),
                        "the wait or the deadline ended three gets and the cancel one"
                    );
                    scene = Scene::Held;
                }
            }
            // The service holds no ticket, no completion and no loan of the four.
            Scene::Held if handle.now_us() > submitted_us + LONG_US + PAST_US => {
                // The clock stands past the longest deadline, and the transport was offered each get's CANCEL and took none.
                let cancels = wire.of(Kind::Cancel);
                let offered = |get: &Get| cancels.iter().any(|frame| frame.key == get.key);
                assert!(
                    gets.iter().all(offered),
                    "a send call was offered the CANCEL of each get: {cancels:?}"
                );
                let refused = handle.get([0xA5; 32], 0, handle.now_us() + LONG_US);
                assert_eq!(refused.expect_err("no entry is free").cause, Refusal::Busy);
                // The transport takes one frame a turn from here.
                wire.room.set(Some(1));
                scene = Scene::Draining(turn);
            }
            Scene::Held => {}
            Scene::Draining(from) => {
                assert_eq!(
                    in_use,
                    (GETS - told.len()) as u64,
                    "the count is the gets less the {} CANCEL frames the link took",
                    told.len()
                );
                // Each CANCEL the link took since the turn before is one get's own: that get's request number, as its GET frame bore it, its key, and the status of its ending.
                let known = gets.iter().filter(|get| get.told).count();
                let asked = wire.of(Kind::Get);
                for cancel in &told[known..] {
                    let get = gets.iter_mut().find(|get| get.key == cancel.key);
                    let get = get.unwrap_or_else(|| panic!("a CANCEL of no get: {cancel:?}"));
                    assert!(!get.told, "a second CANCEL of one get: {cancel:?}");
                    let mut numbers = (asked.iter()).filter(|frame| frame.key == get.key);
                    assert!(
                        numbers.all(|frame| frame.request == cancel.request),
                        "the CANCEL bears another request number than its get's GET frames: {cancel:?}"
                    );
                    assert_eq!(cancel.status, get.cancel, "{cancel:?}");
                    get.told = true;
                }
                // The entries a get finds free are the entries of exactly the gets whose CANCEL the link took: a retirement reported under another get's key frees that get's entry with its CANCEL still due, and leaves the count as it is.
                let told_entries = gets.iter().filter(|get| get.told);
                let mut retired: Vec<u32> = told_entries.map(|get| get.ticket.entry).collect();
                retired.sort_unstable();
                assert_eq!(
                    free_entries(handle),
                    retired,
                    "round {named}: the free entries behind turn {turn}, with {} CANCEL frames taken, against the entries of the gets those frames name",
                    told.len()
                );
                if told.len() == GETS {
                    // Where the round sends no GET frame, none left the client to its end.
                    let left = asked.iter().filter(|frame| frame.taken).count();
                    assert_eq!(
                        left,
                        if sent { GETS } else { 0 },
                        "round {named}: {asked:?}"
                    );
                    // The transport takes every frame from here, and the owner stays silent.
                    wire.room.set(None);
                    scene = Scene::Quiet(wire.of(Kind::Cancel).len());
                    return true;
                }
                assert!(
                    turn < from + DRAIN_TURNS,
                    "round {named}: the link took {} of the four CANCELs in {DRAIN_TURNS} turns of one frame each",
                    told.len()
                );
                wire.room.set(Some(1));
            }
            Scene::Quiet(offered) => {
                // One turn with room for every frame offered the transport no CANCEL, a taken one's second among them, and the table counts nothing.
                assert_eq!(
                    (wire.of(Kind::Cancel).len(), in_use),
                    (offered, 0),
                    "round {named}: a CANCEL was offered behind the take of the fourth, or an entry is counted"
                );
                // No send call was offered a GET or a CANCEL frame of a probe.
                let probed = wire.frames.borrow().iter().any(|frame| frame.key == PROBE);
                assert!(!probed, "round {named}: a frame of a probe was offered");
                return false;
            }
        }
        true
    }
}

/// The hold of an ended get's entry, in two rounds: behind each get's first GET frame, and with no GET frame taken.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_get_its_wait_a_cancel_or_its_deadline_ended_keeps_its_entry_until_the_transport_takes_its_cancel()
 {
    round(true);
    round(false);
}
