//! A stranger key hashes to the resident object's word, so the GET client's read, issued
//! after the upload published, finds the resident record, sees another key in its header and ends `Missing`
//! with no byte, counted once as a false positive.
//!
//! Each test serves one storage through one owner to one client over a fault-free link and reads the client's
//! outcome, the bytes it collected and the owner's report. The storage holds one resident object, published
//! before the owner starts. The stranger key, under which nothing was published, reaches that object in one of
//! two ways: `forge` rewrites the resident record's fingerprint to the stranger's, or a hasher seam gives both
//! keys one word, as the simulator's colliding pass does. Under the seam the resident key still finds its
//! object, so the same owner then serves a GET of the resident key. The third test is the control without the
//! fault: the same steps under the storage's own keyed hasher, where the stranger reaches no record.

use sha2::{Digest, Sha256};

use crate::index::KeyHasher;
use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{
    Device, arena, forge, one_chain_storage, publish, storage as keyed_storage,
};

use super::fetch::{Outcome, Releases};
use super::link::{Faults, network};
use super::owner::{Bundle, Keys, Owner};
use super::owner_tests::{
    Mux, OWNER, PRINCIPALS, client, collect, drive, entries, key, open, payload, pool,
};

const RESIDENT: u8 = 0x11;
const STRANGER: u8 = 0x12;
const OBJECT_LEN: usize = 5_000;

/// How the stranger key reaches the resident object.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    /// The resident record carries the stranger's fingerprint.
    Forged,
    /// One hash pass gives both keys one word.
    OneWord,
    /// The storage's own keyed hasher: the stranger reaches nothing.
    Nothing,
}

/// A hash pass under which the stranger key takes the resident key's word and every other key a word of its
/// own SHA-256.
fn one_word(name: &[u8; 32]) -> u64 {
    let hashed = if *name == key(STRANGER) {
        key(RESIDENT)
    } else {
        *name
    };
    let digest = Sha256::digest(hashed);
    u64::from_le_bytes(digest[..8].try_into().expect("eight bytes"))
}

/// What one run showed. Reports are `(false_positives, defects)`.
#[derive(Debug, PartialEq)]
struct Seen {
    started: (u64, u64),
    stranger: Option<Outcome>,
    stranger_bytes: usize,
    after_stranger: (u64, u64),
    /// The resident key's GET through the same owner: its outcome and whether the bytes collected are the
    /// published object's. `None` in the forged form, where the resident key no longer finds its object.
    resident: Option<(Option<Outcome>, bool)>,
    ended: (u64, u64),
}

/// Publishes the resident object, starts an owner over the storage, and has one client GET the stranger key
/// and then, unless the fingerprint was forged, the resident key. Every fixture is dropped before the result
/// is checked.
fn serve(reach: Reach) -> Seen {
    let object = payload(OBJECT_LEN, 12);
    let storage = match reach {
        Reach::Forged => one_chain_storage(),
        Reach::OneWord => {
            let mut storage = keyed_storage(8);
            storage.install_hasher(KeyHasher::with_seam(one_word));
            storage
        }
        Reach::Nothing => keyed_storage(8),
    };
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 12, [Faults::default(); 2]);
    let (resident, stranger) = (key(RESIDENT), key(STRANGER));
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &resident, 0, &object);
    if reach == Reach::Forged {
        forge(&storage, &resident, &stranger);
    }
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS[..1],
        entries: &entries()[..1],
        epoch: 1,
        put: &[],
    };
    let bundle = Bundle {
        cache,
        registration,
        volume,
    };
    let mut owner = Owner::start(
        OWNER,
        bundle,
        keys,
        Mux::new(vec![owner_end]),
        &receive,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let counts = |owner: &super::owner_tests::TestOwner<'_, '_, '_>| {
        let report = owner.report();
        (report.false_positives, report.defects)
    };
    let started = counts(&owner);
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let id = client
        .get(stranger, 0, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        5_000,
        |clients| {
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    let stranger_outcome = client.outcome(id);
    let after_stranger = counts(&owner);
    let resident_get = (reach != Reach::Forged).then(|| {
        let id = client
            .get(resident, 0, 1 << 20, turn * 100, 30_000_000)
            .unwrap();
        let mut got = Vec::new();
        drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            5_000,
            |clients| {
                collect(clients[0], id, &mut got);
                clients[0].outcome(id).is_some()
            },
        );
        (client.outcome(id), got == object)
    });
    let ended = counts(&owner);
    Seen {
        started,
        stranger: stranger_outcome,
        stranger_bytes: bytes.len(),
        after_stranger,
        resident: resident_get,
        ended,
    }
}

/// With the resident record's fingerprint forged to the stranger's: the stranger key's lookup finds the
/// resident record, its read sees another key in the header, and the GET ends `Missing` with no byte while the
/// owner counts one false positive and no defect.
#[test]
fn a_get_through_a_forged_fingerprint_ends_missing_with_no_byte_and_one_false_positive() {
    let seen = serve(Reach::Forged);
    assert_eq!(
        seen,
        Seen {
            started: (0, 0),
            stranger: Some(Outcome::Missing),
            stranger_bytes: 0,
            after_stranger: (1, 0),
            resident: None,
            ended: (1, 0),
        }
    );
}

/// With both keys hashing to one word: the stranger key's GET ends `Missing` with no byte, counted once
/// as a false positive and not as a defect, and the resident key's GET through the same owner then completes
/// with the published bytes and counts nothing more.
#[test]
fn a_get_of_a_colliding_key_ends_missing_and_the_resident_key_still_reads_its_bytes() {
    let seen = serve(Reach::OneWord);
    assert_eq!(
        seen,
        Seen {
            started: (0, 0),
            stranger: Some(Outcome::Missing),
            stranger_bytes: 0,
            after_stranger: (1, 0),
            resident: Some((Some(Outcome::Complete), true)),
            ended: (1, 0),
        }
    );
}

/// The control: under the storage's own keyed hasher the stranger key reaches no record, so
/// its GET ends `Missing` with no byte and no false positive is counted, and the resident key reads its bytes.
#[test]
fn a_get_of_a_key_that_reaches_no_record_ends_missing_and_counts_no_false_positive() {
    let seen = serve(Reach::Nothing);
    assert_eq!(
        seen,
        Seen {
            started: (0, 0),
            stranger: Some(Outcome::Missing),
            stranger_bytes: 0,
            after_stranger: (0, 0),
            resident: Some((Some(Outcome::Complete), true)),
            ended: (0, 0),
        }
    );
}
