//! The cases of the witness file: the bytes a nomination writes, the one delivery of a witness into the
//! inbox, what a refused delivery leaves, and what a file that holds no nomination is answered with.

use std::fs;

use super::witness::{WITNESS_NAME, delivered, witnessed};
use crate::bind::OwnerLock;
use crate::failover::detect::host::Revalidated;
use crate::failover::records::Host;
use crate::failover::retire::Target;
use crate::host::config::tests::Scratch;
use crate::host::link::Inbox;
use crate::net::ownership::{Shard, ShardGeneration};

/// The witness of shard 1 at `(g, owner, E)` of `(7, 11, 3)` that expires at `until_us`.
fn witness(until_us: u64) -> Revalidated {
    Revalidated {
        shard: Shard::new(1).unwrap(),
        target: Target {
            generation: ShardGeneration::new(7).unwrap(),
            owner: Host::new(11).unwrap(),
            attempts: 3,
        },
        until_us,
    }
}

/// The 35 bytes of [`witness`] at an expiry of `0x0102_0304_0506_0708`, written out from the link codec's
/// layout: the version 16 and the kind 2, then the shard, the target's `g`, owner and `E`, and the expiry,
/// each big-endian.
const BYTES: [u8; 35] = [
    0, 16, 2, // the link's version and the kind of a nomination
    0, 0, 0, 1, // the shard
    0, 0, 0, 0, 0, 0, 0, 7, // g
    0, 0, 0, 0, 0, 0, 0, 11, // the owner
    0, 0, 0, 3, // E
    1, 2, 3, 4, 5, 6, 7, 8, // the expiry
];

fn lock(state: &Scratch) -> OwnerLock {
    OwnerLock::acquire(&state.path("")).expect("the state directory's lock")
}

/// The entries of `state` beside the owner lock's file, by name.
fn entries(state: &Scratch) -> Vec<String> {
    let names = state.entries().into_iter().map(|(name, _, _)| name);
    let names = names.map(|name| name.into_string().unwrap());
    names.filter(|name| name != "bind.lock").collect()
}

/// A nomination writes the link codec's `Nominate` bytes, whole, as the one entry it leaves: 35 bytes
/// written out here by hand from the codec's layout. A writer that wrote the witness as text, in another
/// order of fields or little-endian, or that left its staging entry beside the file, fails. A second
/// nomination replaces the file whole: the file then holds the later witness alone.
#[test]
fn a_nomination_writes_the_link_codec_s_bytes_and_a_later_one_replaces_them_whole() {
    let state = Scratch::new("witness-bytes");
    witnessed(&state.path(""), &witness(0x0102_0304_0506_0708)).unwrap();
    assert_eq!(fs::read(state.path(WITNESS_NAME)).unwrap(), BYTES);
    assert_eq!(entries(&state), [WITNESS_NAME]);
    witnessed(&state.path(""), &witness(9)).unwrap();
    let mut later = BYTES;
    later[27..].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 9]);
    assert_eq!(fs::read(state.path(WITNESS_NAME)).unwrap(), later);
    assert_eq!(entries(&state), [WITNESS_NAME]);
}

/// The round trip and the single use: the owner's look delivers the witness a nomination wrote into its
/// inbox, where the standby's wait takes it as it was written, and removes the file, so a second look
/// delivers nothing and the inbox holds no second nomination. A take that left the file fails at the
/// second look, which would deliver the same witness again, and at the directory's entries.
#[test]
fn a_witness_is_delivered_into_the_inbox_once_and_its_file_is_removed() {
    let state = Scratch::new("witness-once");
    let written = witness(5_000_000);
    witnessed(&state.path(""), &written).unwrap();
    let (lock, inbox) = (lock(&state), Inbox::default());
    assert!(delivered(&lock, &inbox).unwrap());
    assert_eq!(inbox.nomination(), Some(written));
    assert_eq!(entries(&state), Vec::<String>::new());
    assert!(!delivered(&lock, &inbox).unwrap());
    assert_eq!(inbox.nomination(), None);
}

/// A delivery the inbox refuses leaves the file as it stood, and the next look delivers it: the link's
/// other side holds the inbox at the first look. A take that removed the file ahead of its delivery
/// loses the witness there: the second look would find nothing.
#[test]
fn a_witness_the_inbox_refuses_stays_for_the_next_look() {
    let state = Scratch::new("witness-kept");
    witnessed(&state.path(""), &witness(0x0102_0304_0506_0708)).unwrap();
    let (lock, inbox) = (lock(&state), Inbox::default());
    {
        let _held = inbox.hold();
        assert!(!delivered(&lock, &inbox).unwrap());
    }
    assert_eq!(
        fs::read(state.path(WITNESS_NAME)).ok(),
        Some(BYTES.to_vec())
    );
    assert!(delivered(&lock, &inbox).unwrap());
    assert_eq!(inbox.nomination(), Some(witness(0x0102_0304_0506_0708)));
}

/// A file that holds no nomination of the link codec is refused and stays, and nothing reaches the inbox:
/// one byte short, one byte long, a link version below those the link reads, another kind's bytes under
/// the nomination's
/// length, a shard of zero, and a whole message of another kind. An empty file is no witness and no
/// refusal, and it stays as well. A nomination at version 13, which the link reads, is delivered as the
/// one at the link's own version is. A take that delivered whatever decoded, or that read a prefix of a
/// longer file, fails at its row, and one that took the link's own version alone refuses the last.
#[test]
fn a_file_that_holds_no_nomination_is_refused_and_stays() {
    let short = BYTES[..34].to_vec();
    let mut long = BYTES.to_vec();
    long.push(0);
    let edited = |at: usize, byte: u8| {
        let mut bytes = BYTES.to_vec();
        bytes[at] = byte;
        bytes
    };
    // A peer's read time, whole: the version, the kind 3, a presence byte and eight bytes of time.
    let peer = vec![0, 15, 3, 1, 0, 0, 0, 0, 0, 0, 0, 5];
    let rows = [
        ("one byte short", short),
        ("one byte long", long),
        ("a version the link does not read", edited(1, 9)),
        ("another kind's byte", edited(2, 3)),
        ("a shard of zero", edited(6, 0)),
        ("a peer's read time", peer),
    ];
    for (row, bytes) in rows {
        let state = Scratch::new("witness-refused");
        state.file(WITNESS_NAME, &bytes, 0o600);
        let (lock, inbox) = (lock(&state), Inbox::default());
        let refused = delivered(&lock, &inbox).expect_err(row);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{row}");
        assert_eq!(fs::read(state.path(WITNESS_NAME)).unwrap(), bytes, "{row}");
        assert!(inbox.hold().is_empty(), "{row}");
    }
    {
        let state = Scratch::new("witness-earlier");
        state.file(WITNESS_NAME, &edited(1, 13), 0o600);
        let (lock, inbox) = (lock(&state), Inbox::default());
        assert!(delivered(&lock, &inbox).unwrap());
        assert_eq!(inbox.nomination(), Some(witness(0x0102_0304_0506_0708)));
    }
    let state = Scratch::new("witness-empty");
    state.file(WITNESS_NAME, &[], 0o600);
    let (lock, inbox) = (lock(&state), Inbox::default());
    assert!(!delivered(&lock, &inbox).unwrap());
    assert_eq!(entries(&state), [WITNESS_NAME]);
    assert!(inbox.hold().is_empty());
}
