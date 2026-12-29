//! These tests check every `KeyRing` tagging and verification path against the leftmost 16 bytes of an HMAC-SHA256 computed with `sha2::Sha256` over the bytes `net::tag_reference` assembles. The covered bodies are an empty body, a 16-byte GET DATA digest, a 16-byte PUT DATA body as one slice and as two slices, and an 80-byte body.
//!
//! `KeyRing::tag` hashes one input alone, `tag_pair` and the groups of four, three and two of `tags` take the
//! group path, `tags` hashes an input alone only when it is the one input left to hash, which below the vector
//! pass's fifteen inputs is the one input of a batch of one, and `vector_pass` runs where the CPU has it.
//! `authenticate`, `authenticate_pair` and `authenticate_group` must accept a frame sealed with the HMAC
//! computed here.
//!
//! Each test collects the tags or verdicts that differ from the HMAC into a list, lets the ring go, checks
//! its premises and asserts last that the list is empty, so a failed check ends in the test's own result line.

use sha2::{Digest, Sha256};

use super::auth::{AuthError, KeyEntry, KeyRing};
use super::datagram::{HEADER_LEN, PeerId};
use super::frame::{Direction, Header, Kind, MacInput, encode, mac_input_for, parse, seal};
use super::frame_tests::crc;
use crate::storage::EngineBudget;

const ENDPOINT: u32 = 0x00E1_0001;
const PRINCIPAL: u32 = 0x0000_0C11;
const KEY: [u8; 32] = [0x11; 32];
const KEY_EPOCH: u32 = 1;
const OWNER_NONCE: [u8; 16] = [0x0A; 16];
const CLIENT_NONCE: [u8; 16] = [0x0C; 16];
/// The ring's one peer.
const PEER: PeerId = PeerId(0);
/// The names of [`Material::inputs`], in order.
const SHAPES: [&str; 5] = [
    "empty body",
    "DATA digest",
    "16 bytes in one slice",
    "16 bytes in two slices",
    "80 bytes",
];
/// The positions in [`SHAPES`] of the bodies that end on a padding block of their own.
const PADDED: [usize; 4] = [0, 1, 2, 3];
/// The positions in [`SHAPES`] of the bodies a pair sets beside each of [`PADDED`]: empty, 16 bytes, 80 bytes.
const NEIGHBOURS: [usize; 3] = [0, 2, 4];

/// A verdict of a verifying path without the frame it lends.
type Verdict = Result<(), AuthError>;

fn ring() -> KeyRing {
    KeyRing::load(
        &[PRINCIPAL],
        &[KeyEntry {
            principal: PRINCIPAL,
            key: &KEY,
        }],
        KEY_EPOCH,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("premise: a key ring loads")
}

/// A GET header at `sequence`.
fn get(sequence: u64) -> Header {
    Header {
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
        kind: Kind::Get,
        principal: PRINCIPAL,
        key_epoch: KEY_EPOCH,
        owner_nonce: OWNER_NONCE,
        client_nonce: CLIENT_NONCE,
        request: 7,
        sequence,
        allocation: 0,
        total: 0,
        metadata_len: 64,
        body_len: 1 << 16,
        index: 0,
        count: 0,
        offset: 0,
        datagram_len: 0,
        grant: 4,
        status: 0,
        remaining_ms: 100,
        key: [0x5A; 32],
        epoch: 3,
        tag: [0; 16],
    }
}

/// The header of a GET's one DATA frame, which carries 20 body bytes.
fn data(sequence: u64) -> Header {
    Header {
        kind: Kind::Data,
        allocation: 9,
        total: 20,
        metadata_len: 4,
        body_len: 16,
        count: 1,
        datagram_len: 20,
        grant: 0,
        remaining_ms: 0,
        ..get(sequence)
    }
}

/// The header of a PUT DATA frame that carries `len` body bytes.
fn put_data(len: u32, sequence: u64) -> Header {
    Header {
        kind: Kind::PutData,
        allocation: 5,
        total: u64::from(len),
        metadata_len: 0,
        body_len: len,
        count: 1,
        datagram_len: len,
        grant: 0,
        remaining_ms: 0,
        ..get(sequence)
    }
}

fn encoded(header: &Header, body: &[u8]) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    encode(crc(), header, [body, &[]], &mut out).expect("premise: the header encodes");
    out
}

/// RFC 2104 HMAC-SHA256 of `data` under `key`, from SHA-256 alone.
fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(data)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5C))
        .chain_update(inner)
        .finalize()
        .into()
}

/// `KeyRing` must emit this tag for `input` and accept the corresponding frame sealed with this tag.
fn reference(input: &MacInput<'_>) -> [u8; 16] {
    let direction = match input.direction {
        Direction::ClientToOwner => 1,
        Direction::OwnerToClient => 2,
    };
    let bytes = super::tag_reference::mac_input(
        input.endpoint,
        direction,
        input.header,
        &input.body.concat(),
    );
    let mut tag = [0; 16];
    tag.copy_from_slice(&hmac(&KEY, &bytes)[..16]);
    tag
}

/// The encoded headers and bodies the inputs borrow.
struct Material {
    get: [u8; HEADER_LEN],
    data: [u8; HEADER_LEN],
    put_16: [u8; HEADER_LEN],
    put_80: [u8; HEADER_LEN],
    hashed_16: [u8; HEADER_LEN],
    hashed_80: [u8; HEADER_LEN],
    payload: [u8; 20],
    body_16: [u8; 16],
    body_80: [u8; 80],
}

impl Material {
    fn new() -> Self {
        let payload = [7u8; 20];
        let body_16: [u8; 16] = std::array::from_fn(|at| 0xA0 + at as u8);
        let body_80: [u8; 80] = std::array::from_fn(|at| (at * 5 + 80) as u8);
        let (put_16, put_80) = (
            encoded(&put_data(16, 3), &body_16),
            encoded(&put_data(80, 4), &body_80),
        );
        let hashed = |mut header: [u8; HEADER_LEN]| {
            header[10] = Kind::Ready as u8;
            header
        };
        Self {
            get: encoded(&get(1), &[]),
            data: encoded(&data(2), &payload),
            put_16,
            put_80,
            hashed_16: hashed(put_16),
            hashed_80: hashed(put_80),
            payload,
            body_16,
            body_80,
        }
    }

    /// The inputs [`SHAPES`] names. The DATA input is `ring`'s `mac_input` of the DATA frame, whose body
    /// digest it writes to `digest`.
    fn inputs<'s>(&'s self, ring: &KeyRing, digest: &'s mut [u8; 16]) -> [MacInput<'s>; 5] {
        let hashed = |header: &'s [u8; HEADER_LEN], body: [&'s [u8]; 2]| MacInput {
            endpoint: ENDPOINT,
            direction: Direction::ClientToOwner,
            header: header.first_chunk().expect("176 of 192 bytes"),
            body,
        };
        let inputs = [
            mac_input_for(&self.get, [&[], &[]], ENDPOINT, Direction::ClientToOwner)
                .expect("premise: a GET has a MAC input"),
            ring.mac_input(
                PEER,
                &self.data,
                [&self.payload, &[]],
                (ENDPOINT, Direction::OwnerToClient),
                digest,
            )
            .expect("premise: an owner's DATA frame has a MAC input"),
            hashed(&self.hashed_16, [&self.body_16, &[]]),
            hashed(&self.hashed_16, [&self.body_16[..7], &self.body_16[7..]]),
            hashed(&self.hashed_80, [&self.body_80, &[]]),
        ];
        assert_eq!(
            inputs.map(|input| (input.body[0].len(), input.body[1].len())),
            [(0, 0), (16, 0), (16, 0), (7, 9), (80, 0)],
            "premise: the covered bodies have the shapes the tests name"
        );
        inputs
    }
}

/// `count` inputs that walk `inputs` from position `shift`, with the HMAC of each.
fn batch<'s>(
    inputs: &[MacInput<'s>; 5],
    count: usize,
    shift: usize,
) -> (Vec<MacInput<'s>>, Vec<[u8; 16]>) {
    let batch: Vec<MacInput<'s>> = (0..count).map(|at| inputs[(at + shift) % 5]).collect();
    let tags = batch.iter().map(reference).collect();
    (batch, tags)
}

/// `bytes` with `tag` in the header's tag field.
fn sealed(mut head: [u8; HEADER_LEN], body: &[u8], tag: [u8; 16]) -> Vec<u8> {
    seal(&mut head, tag);
    let mut bytes = head.to_vec();
    if head[10] == Kind::PutData as u8 {
        let input = super::tag_reference::header_tag_input(ENDPOINT, 1, &head);
        bytes.extend_from_slice(&hmac(&KEY, &input)[..16]);
    }
    bytes.extend_from_slice(body);
    bytes
}

/// The reference HMAC is HMAC-SHA256: it gives the tag of RFC 4231 test case 2.
#[test]
fn the_reference_hmac_meets_rfc_4231() {
    let tag = hmac(b"Jefe", b"what do ya want for nothing?");
    let hex: String = tag.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        hex,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

/// `KeyRing::tag` gives each input, hashed alone, the HMAC of its frame.
#[test]
fn an_input_alone_gets_the_hmac_of_its_frame() {
    let (ring, material, mut digest) = (ring(), Material::new(), [0; 16]);
    let inputs = material.inputs(&ring, &mut digest);
    let mut wrong = Vec::new();
    for (name, input) in SHAPES.iter().zip(&inputs) {
        let (tag, hmac) = (ring.tag(PEER, input), Some(reference(input)));
        if tag != hmac {
            wrong.push(format!("{name}: tag {tag:02x?}, HMAC {hmac:02x?}"));
        }
    }
    let split_agrees = reference(&inputs[2]) == reference(&inputs[3]);
    drop(ring);

    assert!(
        split_agrees,
        "premise: the split of a body does not change its HMAC"
    );
    assert_eq!(wrong, Vec::<String>::new());
}

/// `KeyRing::tag_pair` gives each of two inputs the HMAC of its frame, with each padded body in both
/// positions beside an empty, a 16-byte and an 80-byte body.
#[test]
fn a_pair_gets_the_hmac_of_each_frame_in_both_positions() {
    let (ring, material, mut digest) = (ring(), Material::new(), [0; 16]);
    let inputs = material.inputs(&ring, &mut digest);
    let mut wrong = Vec::new();
    for (at, beside) in PADDED
        .into_iter()
        .flat_map(|at| NEIGHBOURS.map(|beside| (at, beside)))
    {
        for (first, second) in [(at, beside), (beside, at)] {
            let pair = ring.tag_pair([PEER; 2], [&inputs[first], &inputs[second]]);
            let hmacs = Some([reference(&inputs[first]), reference(&inputs[second])]);
            if pair != hmacs {
                wrong.push(format!(
                    "{} then {}: tags {pair:02x?}, HMACs {hmacs:02x?}",
                    SHAPES[first], SHAPES[second]
                ));
            }
        }
    }
    drop(ring);

    assert_eq!(wrong, Vec::<String>::new());
}

/// `KeyRing::tags` gives each of 1 to 9 inputs the HMAC of its frame: batches of one shape, and batches
/// that walk the shapes from each start, so every shape hashes in a group of four, of three and of two, and
/// alone in a batch of one.
#[test]
fn batches_of_one_to_nine_get_the_hmac_of_each_frame() {
    let (ring, material, mut digest) = (ring(), Material::new(), [0; 16]);
    let inputs = material.inputs(&ring, &mut digest);
    let mut wrong = Vec::new();
    let mut alone = [false; 5];
    for count in 1..=9 {
        let mixed = (0..5).map(|shift| {
            // The batch of one input from `shift` is `inputs[shift]`, the one input `tags` hashes alone.
            alone[shift] |= count == 1;
            (
                format!("from {}", SHAPES[shift]),
                batch(&inputs, count, shift),
            )
        });
        let uniform = PADDED.into_iter().map(|at| {
            let hmac = reference(&inputs[at]);
            (
                format!("all {}", SHAPES[at]),
                (vec![inputs[at]; count], vec![hmac; count]),
            )
        });
        for (name, (batch, hmacs)) in mixed.chain(uniform) {
            let mut tags = vec![[0u8; 16]; count];
            let tagged = ring.tags(PEER, &batch, &mut tags);
            if tagged.is_none() || tags != hmacs {
                wrong.push(format!(
                    "{count} inputs {name}: {tagged:?}, tags {tags:02x?}, HMACs {hmacs:02x?}"
                ));
            }
        }
    }
    drop(ring);

    assert_eq!(
        alone, [true; 5],
        "premise: every shape is the one input of a batch of one, which tags hashes alone"
    );
    assert_eq!(wrong, Vec::<String>::new());
}

/// Where the CPU runs it, `KeyRing::vector_pass` gives each of 1 to 16 inputs the HMAC of its frame; on a
/// CPU without the pass every call reports that it did not run.
#[test]
fn the_vector_pass_gets_the_hmac_of_each_frame_where_the_cpu_runs_it() {
    let (ring, material, mut digest) = (ring(), Material::new(), [0; 16]);
    let inputs = material.inputs(&ring, &mut digest);
    let mut wrong = Vec::new();
    let mut ran = Vec::new();
    for count in 1..=16 {
        for (shift, shape) in SHAPES.iter().enumerate() {
            let (batch, hmacs) = batch(&inputs, count, shift);
            let mut tags = vec![[0u8; 16]; count];
            let pass = ring.vector_pass(PEER, &batch, &mut tags);
            ran.push(pass);
            if pass && tags != hmacs {
                wrong.push(format!(
                    "{count} inputs from {shape}: tags {tags:02x?}, HMACs {hmacs:02x?}"
                ));
            }
        }
    }
    drop(ring);

    assert!(
        ran.iter().all(|&pass| pass == ran[0]),
        "premise: the CPU runs the vector pass for every batch or for none"
    );
    assert_eq!(wrong, Vec::<String>::new());
}

/// `authenticate`, `authenticate_pair` and `authenticate_group` accept a frame that carries the HMAC of its
/// MAC input: a GET with an empty body, PUT DATA frames of 16 and 80 bytes, and a GET's DATA frames, whose
/// covered body is the 16-byte digest. The same DATA frame with one tag bit changed is refused.
#[test]
fn a_frame_that_carries_the_hmac_authenticates_on_every_verifying_path() {
    let (ring, material, mut digest) = (ring(), Material::new(), [0; 16]);
    let (to_owner, to_client) = (Direction::ClientToOwner, Direction::OwnerToClient);
    let inputs = material.inputs(&ring, &mut digest);
    let hmacs = inputs.map(|input| reference(&input));
    let later_data = encoded(&data(5), &material.body_80[..20]);
    let mut later_digest = [0; 16];
    let later_hmac = reference(
        &ring
            .mac_input(
                PEER,
                &later_data,
                [&material.body_80[..20], &[]],
                (ENDPOINT, to_client),
                &mut later_digest,
            )
            .expect("premise: an owner's DATA frame has a MAC input"),
    );
    let digested = |header: &[u8; HEADER_LEN], body: &[u8]| {
        let mut digest = [0; 16];
        let input = ring
            .mac_input(PEER, header, [body, &[]], (ENDPOINT, to_owner), &mut digest)
            .expect("premise: a client's PUT DATA frame has a MAC input");
        reference(&input)
    };
    let bytes = [
        sealed(material.get, &[], hmacs[0]),
        sealed(
            material.put_16,
            &material.body_16,
            digested(&material.put_16, &material.body_16),
        ),
        sealed(
            material.put_80,
            &material.body_80,
            digested(&material.put_80, &material.body_80),
        ),
        sealed(material.data, &material.payload, hmacs[1]),
        sealed(later_data, &material.body_80[..20], later_hmac),
    ];
    let mut forged = bytes[3].clone();
    forged[HEADER_LEN - 1] ^= 1;
    let frames = bytes
        .each_ref()
        .map(|bytes| parse(crc(), bytes, false).expect("premise: the sealed frame parses"));
    let [get, put_16, put_80, data, later] = frames.each_ref();
    let forged_frame = parse(crc(), &forged, false).expect("premise: the forged frame parses");
    let flat = |result: Result<_, AuthError>| -> Verdict { result.map(|_| ()) };

    let mut verdicts: Vec<(String, Verdict)> = Vec::new();
    for (name, frame, direction) in [
        ("GET", get, to_owner),
        ("PUT DATA of 16 bytes", put_16, to_owner),
        ("PUT DATA of 80 bytes", put_80, to_owner),
        ("DATA", data, to_client),
        ("later DATA", later, to_client),
    ] {
        let verdict = flat(ring.authenticate(frame, PEER, ENDPOINT, direction));
        verdicts.push((format!("{name} alone"), verdict));
    }
    for (name, first, second, direction) in [
        ("GET, PUT DATA 16", get, put_16, to_owner),
        ("PUT DATA 16, GET", put_16, get, to_owner),
        ("PUT DATA 16, PUT DATA 80", put_16, put_80, to_owner),
        ("PUT DATA 80, PUT DATA 16", put_80, put_16, to_owner),
        ("PUT DATA 16 twice", put_16, put_16, to_owner),
        ("DATA, later DATA", data, later, to_client),
        ("later DATA, DATA", later, data, to_client),
    ] {
        let (one, two) = ring.authenticate_pair((first, PEER), (second, PEER), ENDPOINT, direction);
        verdicts.push((format!("pair {name}: first"), flat(one)));
        verdicts.push((format!("pair {name}: second"), flat(two)));
    }
    let three = ring.authenticate_group(
        [(put_16, PEER), (get, PEER), (put_80, PEER)],
        ENDPOINT,
        to_owner,
    );
    let four = ring.authenticate_group(
        [(get, PEER), (put_80, PEER), (put_16, PEER), (put_16, PEER)],
        ENDPOINT,
        to_owner,
    );
    let two = ring.authenticate_group([(data, PEER), (later, PEER)], ENDPOINT, to_client);
    for (name, group) in [
        ("group of three", three.map(flat).to_vec()),
        ("group of four", four.map(flat).to_vec()),
        ("group of two DATA", two.map(flat).to_vec()),
    ] {
        for (at, verdict) in group.into_iter().enumerate() {
            verdicts.push((format!("{name}: frame {at}"), verdict));
        }
    }
    let refused = flat(ring.authenticate(&forged_frame, PEER, ENDPOINT, to_client));
    let wrong: Vec<(String, Verdict)> = verdicts
        .into_iter()
        .filter(|(_, verdict)| *verdict != Ok(()))
        .collect();
    drop(ring);

    assert_eq!(
        refused,
        Err(AuthError::Tag),
        "contrast: a DATA frame with one tag bit changed is refused"
    );
    assert_eq!(wrong, Vec::new());
}
