//! The bytes a caller of the driver puts and the bytes it gets back, over a link that changes one byte of the
//! body on its way.
//!
//! Two promises are held here at the driver's own calls, a submit and the terminal it ends in:
//!
//! - A get that ends `Complete` hands its caller exactly the bytes stored under the key. Every other ending
//!   gives no byte.
//! - A put that ends `Published` left exactly the bytes its caller handed over, whole and in order. A put
//!   whose owner never received those bytes does not end `Published`.
//!
//! Each case has a scene of its own. The body follows a rule written here, [`body`], and is compared byte for
//! byte with what the get returns, so no expected value comes from the driver, the owner or their checks. A
//! [`Carrier`] takes the datagrams that stand on the link, changes the one byte a case names where a piece of
//! the body carries it, and puts them back in their order.

use std::collections::BTreeSet;

use crate::net::driver::{OperationId, Outcome, Request, Taken, Terminal};
use crate::net::frame::Kind;
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::owner_tests::key;
use crate::net::rules::Message;
use crate::storage::CacheVersion;

use super::{Scene, scene};

const SEED: u64 = 0xB17E5;

/// The most body bytes one datagram carries.
const PIECE: usize = FRAGMENT_LEN as usize;

/// Each body length with the fewest pieces that can carry it.
const LENGTHS: [(usize, usize); 6] = [
    (1, 1),
    (PIECE - 1, 1),
    (PIECE, 1),
    (PIECE + 1, 2),
    (2 * PIECE, 2),
    (16 * PIECE + 1, 17),
];

/// The deadline of an operation that can end well: many of the client's retry intervals.
const WAIT_US: u64 = 400_000;

/// The deadline of an operation one of whose pieces never arrives whole.
const SHORT_WAIT_US: u64 = 40_000;

/// More rounds than [`WAIT_US`] spans.
const ROUNDS: u64 = 5_000;

/// The bits of a header's offset field that hold the piece's place in the body. A PUT DATA header keeps
/// another value above them.
const PLACE: u64 = (1 << 48) - 1;

/// The body of `len` bytes: byte `i` is `i % 251 + 1`. No byte is zero, so a byte nobody wrote shows. A whole
/// piece is no multiple of 251 bytes long, and 251 is prime, so two whole pieces of a body here differ at
/// every place and one in another's place shows.
fn body(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251 + 1) as u8).collect()
}

/// The way a body travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// A put's body, toward the owner.
    ToOwner,
    /// A get's body, toward the client.
    ToClient,
}

/// Which copies of a piece arrive changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copies {
    /// The first alone: a copy sent again arrives as it was sent.
    First,
    Every,
}

/// One changed byte: its place in the whole body, and the copies of its piece that arrive with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    at: usize,
    copies: Copies,
}

/// The link's hand on one body's pieces.
struct Carrier {
    way: Way,
    body: Vec<u8>,
    change: Option<Change>,
    /// Each piece that stood on the link: the place of its first byte in the body, and its length.
    pieces: BTreeSet<(usize, usize)>,
    /// Datagrams changed so far.
    changed: u32,
}

impl Carrier {
    fn new(way: Way, body: &[u8], change: Option<Change>) -> Self {
        Self {
            way,
            body: body.to_vec(),
            change,
            pieces: BTreeSet::new(),
            changed: 0,
        }
    }

    /// Takes every datagram that stands on the link on this body's way, and puts each back in its order
    /// behind [`carry`](Self::carry).
    fn pass(&mut self, scene: &Scene<'_, '_>) {
        let side = match self.way {
            Way::ToOwner => 1,
            Way::ToClient => 0,
        };
        let mut standing = Vec::new();
        let mut net = scene.net.borrow_mut();
        net.retain(side, |bytes| {
            standing.push(bytes.to_vec());
            false
        });
        for mut datagram in standing {
            self.carry(&mut datagram);
            net.inject(side, &datagram);
        }
    }

    /// Notes the piece `datagram` carries, if it carries one, and changes the case's byte in it. The piece is
    /// held to the body ahead of the change, so the changed byte is a byte of the body and the only one that
    /// differs.
    fn carry(&mut self, datagram: &mut [u8]) {
        let kind = match self.way {
            Way::ToOwner => Kind::PutData,
            Way::ToClient => Kind::Data,
        };
        let header = Message::decode(0, 0, 0, datagram).header;
        let Some(header) = header.filter(|header| header.kind == kind) else {
            return;
        };
        let start = (header.offset & PLACE) as usize;
        let len = header.datagram_len as usize;
        // The body ends the datagram, whatever stands between the header and it.
        let lead = datagram.len() - len;
        assert!(
            datagram[lead..] == self.body[start..start + len],
            "premise: the {len} bytes sent for place {start} are the body's"
        );
        self.pieces.insert((start, len));
        let Some(Change { at, copies }) = self.change else {
            return;
        };
        let spent = copies == Copies::First && self.changed > 0;
        if (start..start + len).contains(&at) && !spent {
            datagram[lead + at - start] ^= 1;
            self.changed += 1;
        }
    }

    /// One turn of the driver and one of the owner, with the link's hand between the sender of the body and
    /// its receiver. What the owner sent stands on the link ahead of a round. What the driver sends reaches
    /// the owner within a round, so on that way the driver and the owner take their turns in two rounds.
    fn turn(&mut self, scene: &mut Scene<'_, '_>) {
        match self.way {
            Way::ToClient => {
                self.pass(scene);
                scene.round();
            }
            Way::ToOwner => {
                scene.silent = true;
                scene.round();
                scene.silent = false;
                self.pass(scene);
                scene.held = true;
                scene.round();
                scene.held = false;
            }
        }
    }

    /// Turns until operation `id` has its terminal, and takes it.
    fn end(&mut self, scene: &mut Scene<'_, '_>, id: OperationId) -> Terminal {
        for _ in 0..ROUNDS {
            self.turn(scene);
            if let Taken::Done(terminal) = scene.take(id) {
                return terminal;
            }
        }
        panic!("the operation ends: {:?}", self.change);
    }
}

/// What the caller of a get saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Saw {
    /// The whole body, byte for byte.
    Bytes,
    /// No byte, under this outcome.
    NoByte(Outcome),
}

/// Reads a get's terminal as its caller does. A get that ended well with other bytes than `body`, and one
/// that ended otherwise and gave bytes, both fail here.
fn saw(read: &Terminal, body: &[u8], change: Option<Change>) -> Saw {
    let len = body.len();
    if read.outcome != Outcome::Complete {
        assert_eq!(
            (read.object, read.bytes()),
            (None, &[][..]),
            "a get that did not end well gave bytes: {len} bytes, {change:?}"
        );
        return Saw::NoByte(read.outcome);
    }
    let object = read.object.expect("a complete get names its object");
    assert_eq!(
        (
            object.metadata_len,
            object.body_len as usize,
            read.bytes().len()
        ),
        (0, len, len),
        "a get ended well with another length: {len} bytes, {change:?}"
    );
    let mut pairs = read.bytes().iter().zip(body);
    assert_eq!(
        pairs.position(|(got, stored)| got != stored),
        None,
        "a get ended well with another byte at this place: {len} bytes, {change:?}"
    );
    Saw::Bytes
}

fn put_of(len: usize) -> Request {
    Request::Put {
        version: CacheVersion(1),
        metadata_len: 0,
        body_len: len as u32,
        ttl_ms: 60_000,
    }
}

fn wait_us(change: Option<Change>) -> u64 {
    match change.map(|change| change.copies) {
        Some(Copies::Every) => SHORT_WAIT_US,
        Some(Copies::First) | None => WAIT_US,
    }
}

/// Puts a body of `len` bytes over a link that makes `change` on the way to the owner, then gets the key over
/// a link that changes nothing. Returns how the put ended with the count of puts the owner published by the
/// scene's end, what the get's caller saw, and the put's carrier.
fn put_over(len: usize, change: Option<Change>) -> ((Outcome, u64), Saw, Carrier) {
    let body = body(len);
    let mut shown = None;
    scene(SEED, |mut scene| {
        scene.open(1);
        let mut carrier = Carrier::new(Way::ToOwner, &body, change);
        let id = scene.submit(key(1), put_of(len), &body, wait_us(change));
        let put = carrier.end(&mut scene, id);
        let id = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let read = saw(&scene.end(id, ROUNDS), &body, change);
        scene.drain();
        let owner = scene.owner.as_ref().expect("an owner stands");
        let published = owner.put_report().published;
        shown = Some(((put.outcome, published), read, carrier));
    });
    shown.expect("the scene ran")
}

/// Puts a body of `len` bytes over a link that changes nothing, then gets it over one that makes `change` on
/// the way to the client. Returns what the get's caller saw, and the get's carrier.
fn get_over(len: usize, change: Option<Change>) -> (Saw, Carrier) {
    let body = body(len);
    let mut shown = None;
    scene(SEED, |mut scene| {
        scene.open(1);
        let id = scene.submit(key(1), put_of(len), &body, WAIT_US);
        let put = scene.end(id, ROUNDS);
        assert_eq!(put.outcome, Outcome::Published, "premise: {len} bytes");
        let mut carrier = Carrier::new(Way::ToClient, &body, change);
        let id = scene.submit(key(1), Request::Get, &[], wait_us(change));
        let read = saw(&carrier.end(&mut scene, id), &body, change);
        scene.drain();
        shown = Some((read, carrier));
    });
    shown.expect("the scene ran")
}

/// The first, the middle and the last byte of each of `pieces`, as places in the body.
fn places<'p>(pieces: impl IntoIterator<Item = &'p (usize, usize)>) -> BTreeSet<usize> {
    (pieces.into_iter())
        .flat_map(|&(start, len)| [start, start + len / 2, start + len - 1])
        .collect()
}

/// [`places`] of the first, the middle and the last of `pieces`.
fn outer_places(pieces: &BTreeSet<(usize, usize)>) -> BTreeSet<usize> {
    let pieces: Vec<_> = pieces.iter().collect();
    let count = pieces.len();
    places([0, count / 2, count - 1].map(|at| pieces[at]))
}

/// The pieces cover a body of `len` bytes once, in order, and are at least `fewest`.
fn assert_whole(pieces: &BTreeSet<(usize, usize)>, (len, fewest): (usize, usize)) {
    let mut end = 0;
    for &(start, piece) in pieces {
        assert_eq!(start, end, "a piece starts where the one before it ended");
        end += piece;
    }
    assert_eq!(end, len, "the pieces carry the whole body");
    assert!(pieces.len() >= fewest, "{len} bytes in {pieces:?}");
}

/// Over a link that changes nothing, a put of each length publishes and a get returns its bytes. The other
/// cases take their pieces from these runs, so this one also shows that the pieces they change are the whole
/// body.
#[test]
fn a_body_of_each_length_comes_back_byte_for_byte() {
    for (len, fewest) in LENGTHS {
        let (put, read, carrier) = put_over(len, None);
        assert_eq!(
            (put, read),
            ((Outcome::Published, 1), Saw::Bytes),
            "{len} bytes"
        );
        assert_whole(&carrier.pieces, (len, fewest));
        let (read, carrier) = get_over(len, None);
        assert_eq!(read, Saw::Bytes, "{len} bytes");
        assert_whole(&carrier.pieces, (len, fewest));
    }
}

/// Each piece in turn first arrives at the client with one byte changed, and arrives as it was sent when it
/// is sent again: the caller sees the stored bytes. A client that hands a piece out without holding it
/// against its check ends the get well with the changed byte.
#[test]
fn a_get_whose_piece_first_arrives_changed_returns_the_stored_bytes() {
    for (len, _) in LENGTHS {
        for at in places(&get_over(len, None).1.pieces) {
            let copies = Copies::First;
            let (read, carrier) = get_over(len, Some(Change { at, copies }));
            assert_eq!(
                (read, carrier.changed),
                (Saw::Bytes, 1),
                "{len} bytes, byte {at}"
            );
        }
    }
}

/// A piece arrives at the client with one byte changed each time it is sent: the caller sees an error and no
/// byte. An answer that the key holds no object is no such error, since the object is stored.
#[test]
fn a_get_whose_piece_always_arrives_changed_ends_in_an_error_with_no_byte() {
    for (len, _) in LENGTHS {
        for at in outer_places(&get_over(len, None).1.pieces) {
            let copies = Copies::Every;
            let (read, carrier) = get_over(len, Some(Change { at, copies }));
            assert!(
                matches!(read, Saw::NoByte(Outcome::Failed | Outcome::Expired)),
                "{len} bytes, byte {at}: {read:?}"
            );
            assert!(carrier.changed > 0, "premise: {len} bytes, byte {at}");
        }
    }
}

/// Each piece in turn first arrives at the owner with one byte changed, and arrives as it was sent when it is
/// sent again: the put publishes, and a get returns the bytes the put was given. An owner that accepts a
/// piece without holding it against its check publishes an object that the get cannot return as it was given.
#[test]
fn a_put_whose_piece_first_arrives_changed_publishes_the_bytes_it_was_given() {
    for (len, _) in LENGTHS {
        for at in places(&put_over(len, None).2.pieces) {
            let copies = Copies::First;
            let (put, read, carrier) = put_over(len, Some(Change { at, copies }));
            assert_eq!(
                (put, read, carrier.changed),
                ((Outcome::Published, 1), Saw::Bytes, 1),
                "{len} bytes, byte {at}"
            );
        }
    }
}

/// A piece arrives at the owner with one byte changed each time it is sent: the put does not end well, the owner
/// publishes nothing, and a get behind it gives no byte. An owner that publishes the changed body and tells its
/// client nothing passes the first and the last: its get ends in an error, as the stored bytes fail their check.
#[test]
fn a_put_whose_piece_always_arrives_changed_does_not_publish() {
    for (len, _) in LENGTHS {
        for at in outer_places(&put_over(len, None).2.pieces) {
            let copies = Copies::Every;
            let (put, read, carrier) = put_over(len, Some(Change { at, copies }));
            assert_ne!(put.0, Outcome::Published, "{len} bytes, byte {at}");
            assert_eq!(put.1, 0, "the owner published: {len} bytes, byte {at}");
            assert!(
                matches!(read, Saw::NoByte(_)),
                "the owner never received the body: {len} bytes, byte {at}"
            );
            assert!(carrier.changed > 0, "premise: {len} bytes, byte {at}");
        }
    }
}
