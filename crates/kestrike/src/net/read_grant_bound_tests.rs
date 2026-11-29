//! A request holds at most `BUFFERS_PER_READ` distinct backing buffers, plus one for each
//! read command beyond the first the core lets a request hold outstanding or granted, across retained chunks,
//! chunks a device still reads, and its outstanding or granted read commands; the next command is granted
//! only within that bound and only when the client's cumulative grant admits the first fragment of the read's
//! oldest outstanding command, or of the new command when none is outstanding.
//!
//! The module documentation of `net::serve` states this property in its invariant on retained chunks.
//!
//! The scenario drives one GET of a `ServeCore` through the calls the owner makes (`get`, `read_started`,
//! `get_granted`, `chunk`, `poll`, `ack`, `reap`) and reads `ServeCore::wants_grant` at each step. The test
//! counts the read's outstanding or granted commands from its own calls and its retained chunks through
//! `Core::retained`. In every buffer-bound case the client's grant is 64 fragments, far past the next
//! fragment, so a refusal there comes from the buffer bound alone.

use std::cell::Cell;
use std::rc::Rc;

use crate::storage::EngineBudget;

use super::frame::Header;
use super::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use super::requests::{RequestId, RequestTable};
use super::serve::{Chunk, GetOutcome, Manifest, Retained};
use super::serve_tests::{CONFIG, Core, Tx, ack, get, payload, session};
use super::served::Request;

/// Bytes of one chunk: one read command's backing buffer, two fragments long.
const CHUNK: u64 = 2 * FRAGMENT_LEN as u64;

/// Fragments one chunk carries.
const PER_CHUNK: u32 = 2;

/// A client grant that admits every fragment the scenario reads.
const OPEN: u32 = 64;

const MANIFEST: Manifest = Manifest {
    allocation: 7,
    metadata_len: 0,
    body_len: 16 * FRAGMENT_LEN,
};

/// One GET of a core whose requests may hold `ahead` commands beyond the first, with the test's own count of
/// the read's outstanding or granted commands.
struct Read<C> {
    core: Core<C>,
    request: Header,
    id: RequestId,
    window: u32,
    /// Commands the read holds outstanding or granted: one from `read_started`, one more for each grant,
    /// one fewer for each chunk handed off.
    commands: u32,
    /// Chunks handed off so far; the next chunk starts at `chunks * CHUNK`.
    chunks: u64,
    /// `BUFFERS_PER_READ` plus the commands ahead.
    bound: u32,
}

impl<'a, C: Chunk + Retained<'a>> Read<C> {
    /// Starts a GET whose first cumulative grant is `grant` fragments, with its first read command outstanding.
    fn start(ahead: u8, grant: u32) -> Self {
        let table = RequestTable::<Request<C>>::new(4, 2, 2);
        let mut core =
            Core::<C>::new(CONFIG, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20)).unwrap();
        core.read_ahead(ahead);
        let request = get(1, 0, grant);
        let GetOutcome::Read { id, .. } = core.get(session(grant), &request, 0) else {
            panic!("premise: the GET starts a read");
        };
        core.read_started(id);
        Self {
            core,
            request,
            id,
            window: grant,
            commands: 1,
            chunks: 0,
            bound: BUFFERS_PER_READ + u32::from(ahead),
        }
    }

    fn wants(&self) -> bool {
        self.core.wants_grant(self.id)
    }

    /// Grants the read's next command, as the owner does after `wants_grant` answered true.
    fn grant(&mut self) {
        self.core.granted(self.id);
        self.commands += 1;
    }

    /// Hands the oldest outstanding command's chunk to the core.
    fn hand_off(&mut self, chunk: C) {
        let start = self.chunks * CHUNK;
        assert!(
            self.core
                .chunk(self.id, MANIFEST, start..start + CHUNK, chunk, &[], 0),
            "premise: the core takes the chunk"
        );
        self.commands -= 1;
        self.chunks += 1;
    }

    /// Retained chunks plus outstanding or granted commands: the backing buffers the read holds.
    fn buffers(&self) -> u32 {
        self.core.retained(self.id) as u32 + self.commands
    }

    /// Sends every due frame, then takes the client's ACK with receipt base `base` and cumulative grant
    /// `grant`.
    fn receipt(&mut self, base: u32, grant: u32) {
        self.core.poll(0, 64, |frames| frames.count());
        self.core.ack(
            session(self.window),
            &ack(&self.request, &MANIFEST, base, grant),
            0,
        );
    }
}

fn plain() -> Box<[u8]> {
    payload(CHUNK as usize).into()
}

/// A core with one command per read: two retained chunks fill its `BUFFERS_PER_READ` buffers, and the next
/// command is granted only once the receipt releases one of them.
#[test]
fn a_one_command_read_at_two_buffers_takes_no_grant_until_a_chunk_is_released() {
    let mut read = Read::<Box<[u8]>>::start(0, OPEN);
    assert_eq!(read.bound, BUFFERS_PER_READ);
    assert!(!read.wants(), "one command at a time");
    read.hand_off(plain());
    assert_eq!(read.buffers(), read.bound - 1);
    assert!(read.wants(), "one buffer below the bound takes a grant");
    read.grant();
    read.hand_off(plain());
    assert_eq!(
        (read.core.retained(read.id), read.commands),
        (2, 0),
        "premise: two retained chunks and no command"
    );
    assert_eq!(
        read.buffers(),
        read.bound,
        "premise: the read is at its bound"
    );
    assert!(
        (read.chunks * u64::from(PER_CHUNK)) < u64::from(OPEN),
        "premise: the client's grant admits the next command's first fragment"
    );
    assert!(
        !read.wants(),
        "a read holding BUFFERS_PER_READ buffers is granted no further command"
    );
    read.receipt(PER_CHUNK, OPEN);
    assert_eq!(
        read.core.retained(read.id),
        1,
        "premise: the receipt released the first chunk"
    );
    assert!(read.wants(), "a released chunk admits the next command");
}

/// A core that reads one command ahead: two retained chunks and one command fill its three buffers; the
/// command's hand-off keeps the read at three buffers, and the next command is granted only once the receipt
/// releases a chunk.
#[test]
fn a_read_one_command_ahead_at_three_buffers_takes_no_grant_until_a_chunk_is_released() {
    let mut read = Read::<Box<[u8]>>::start(1, OPEN);
    assert_eq!(read.bound, BUFFERS_PER_READ + 1);
    assert!(read.wants(), "a second command ahead of the first");
    read.grant();
    assert!(!read.wants(), "two commands at a time");
    read.hand_off(plain());
    assert_eq!(read.buffers(), read.bound - 1);
    assert!(read.wants(), "one buffer below the bound takes a grant");
    read.grant();
    read.hand_off(plain());
    assert_eq!(
        (read.core.retained(read.id), read.commands),
        (2, 1),
        "premise: two retained chunks and one command, below the two commands the core allows"
    );
    assert_eq!(
        read.buffers(),
        read.bound,
        "premise: the read is at its bound"
    );
    assert!(
        (read.chunks * u64::from(PER_CHUNK)) < u64::from(OPEN),
        "premise: the client's grant admits the oldest outstanding command's first fragment"
    );
    assert!(
        !read.wants(),
        "a read holding BUFFERS_PER_READ + 1 buffers one command ahead is granted no further command"
    );
    read.hand_off(plain());
    assert_eq!(
        (read.core.retained(read.id), read.commands),
        (3, 0),
        "premise: the hand-off turned the command into a third retained chunk"
    );
    assert!(
        !read.wants(),
        "three retained chunks fill the three buffers with no command outstanding"
    );
    read.receipt(PER_CHUNK, OPEN);
    assert_eq!(
        read.core.retained(read.id),
        2,
        "premise: the receipt released the first chunk"
    );
    assert!(read.wants(), "a released chunk admits the next command");
}

/// A core that reads three commands ahead: at four commands the hand-off of one admits the next, and at
/// `BUFFERS_PER_READ + 3` buffers with a command to spare the next is granted only after a release.
#[test]
fn a_read_three_commands_ahead_at_five_buffers_takes_no_grant_until_a_chunk_is_released() {
    let mut read = Read::<Box<[u8]>>::start(3, OPEN);
    assert_eq!(read.bound, BUFFERS_PER_READ + 3);
    for ahead in 1..=3 {
        assert!(read.wants(), "command {ahead} ahead");
        read.grant();
    }
    assert!(!read.wants(), "four commands at a time");
    read.hand_off(plain());
    assert_eq!(read.buffers(), read.bound - 1);
    assert!(read.wants(), "a hand-off below the bound frees a command");
    read.grant();
    read.hand_off(plain());
    assert_eq!(
        (read.core.retained(read.id), read.commands),
        (2, 3),
        "premise: two retained chunks and three commands, below the four the core allows"
    );
    assert_eq!(
        read.buffers(),
        read.bound,
        "premise: the read is at its bound"
    );
    assert!(
        !read.wants(),
        "a read holding BUFFERS_PER_READ + 3 buffers three commands ahead is granted no further command"
    );
    read.receipt(PER_CHUNK, OPEN);
    assert_eq!(
        read.core.retained(read.id),
        1,
        "premise: the receipt released the first chunk"
    );
    assert!(read.wants(), "a released chunk admits the next command");
}

/// Chunks the receipt passed keep their place in the bound while a device still reads them: the next command
/// is granted only once a device returned one and `reap` dropped it.
#[test]
fn chunks_a_device_still_reads_keep_a_passed_read_at_its_bound() {
    let mut read = Read::<Tx>::start(0, OPEN);
    let held = [Rc::new(Cell::new(true)), Rc::new(Cell::new(true))];
    read.hand_off(Tx(plain(), held[0].clone()));
    read.grant();
    read.hand_off(Tx(plain(), held[1].clone()));
    read.receipt(2 * PER_CHUNK, OPEN);
    assert_eq!(
        (read.core.retained(read.id), read.commands),
        (2, 0),
        "premise: both passed chunks stay while a device reads them"
    );
    assert!(
        !read.wants(),
        "chunks a device still reads count toward BUFFERS_PER_READ"
    );
    held[0].set(false);
    read.core.reap();
    assert_eq!(
        read.core.retained(read.id),
        1,
        "premise: the returned chunk was dropped"
    );
    assert!(read.wants(), "a returned buffer admits the next command");
}

/// The window bound: a read well inside its buffer bound takes no grant while the client's cumulative grant
/// stops below the first fragment of its oldest outstanding command, or of the new command when none is
/// outstanding, and takes one once the grant admits that fragment.
#[test]
fn a_read_inside_its_buffers_takes_no_grant_past_the_clients_grant() {
    // One command ahead, a grant of one chunk's fragments.
    let mut ahead = Read::<Box<[u8]>>::start(1, PER_CHUNK);
    assert!(
        ahead.wants(),
        "the command ahead runs one command past the grant"
    );
    ahead.grant();
    ahead.hand_off(plain());
    assert_eq!(
        (ahead.core.retained(ahead.id), ahead.commands),
        (1, 1),
        "premise: two buffers of three, one command of two"
    );
    assert!(
        !ahead.wants(),
        "the oldest outstanding command starts at the first fragment outside the grant"
    );
    ahead.window = PER_CHUNK + 1;
    ahead.receipt(0, PER_CHUNK + 1);
    assert_eq!(
        ahead.core.retained(ahead.id),
        1,
        "premise: the wider grant released no chunk"
    );
    assert!(
        ahead.wants(),
        "the grant now admits the oldest outstanding command's first fragment"
    );

    // One command per read, nothing retained, no command outstanding.
    let mut single = Read::<Box<[u8]>>::start(0, PER_CHUNK);
    single.hand_off(plain());
    assert!(!single.wants(), "the grant admits the first chunk only");
    single.receipt(PER_CHUNK, PER_CHUNK);
    assert_eq!(
        (single.core.retained(single.id), single.commands),
        (0, 0),
        "premise: the read holds no buffer"
    );
    assert!(
        !single.wants(),
        "the new command's first fragment is outside the grant although nothing is retained"
    );
    single.window = PER_CHUNK + 1;
    single.receipt(PER_CHUNK, PER_CHUNK + 1);
    assert!(single.wants(), "the grant now admits the new command");
}
