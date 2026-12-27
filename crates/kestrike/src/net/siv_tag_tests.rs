//! [`SivKey`] against RFC 8452 and against two implementations of it outside this crate.
//!
//! The first case takes the keys, the nonces, the POLYVAL results and the tags of four test vectors of RFC 8452, appendix C.2, and asks the key derivation and the closing steps for each tag. The table of the second case holds, for frames of every MAC input layout, the tag AES-256-GCM-SIV gives the additional authenticated data and the plaintext the module states for that layout, under [`KEY`] and [`NONCE`]. Each value was computed twice: by the AES-256-GCM-SIV cipher of OpenSSL 3.5, and by an evaluation of RFC 8452's own definitions, a bitwise carry-less multiplication for POLYVAL and single AES-256 blocks; the two agreed on every row and gave every tag, derived key and POLYVAL result of the appendix's 24 vectors.

use super::{SIV_NONCE_LEN, SivKey};
use crate::net::auth::KEY_LEN;
use crate::net::frame::{AUTHENTICATED_LEN, Direction, KIND_AT, MacInput};

/// The key-generating key of the table's tags: byte `i` is `13 i + 5`.
const KEY: [u8; KEY_LEN] = {
    let mut key = [0; KEY_LEN];
    let mut at = 0;
    while at < KEY_LEN {
        key[at] = (at * 13 + 5) as u8;
        at += 1;
    }
    key
};

/// The nonce of the table's tags: byte `i` is `29 i + 1`.
const NONCE: [u8; SIV_NONCE_LEN] = {
    let mut nonce = [0; SIV_NONCE_LEN];
    let mut at = 0;
    while at < SIV_NONCE_LEN {
        nonce[at] = (at * 29 + 1) as u8;
        at += 1;
    }
    nonce
};

/// The owner endpoint of the table's frames.
const ENDPOINT: u32 = 0x0A0B_0C0D;

/// The first 176 header bytes of the table's frame of kind byte `kind`: byte `i` is `7 i + 3`, and the kind byte is `kind`.
fn header(kind: u8) -> [u8; AUTHENTICATED_LEN] {
    let mut header: [u8; AUTHENTICATED_LEN] = std::array::from_fn(|at| (at * 7 + 3) as u8);
    header[KIND_AT] = kind;
    header
}

/// The covered body of the table's frames: byte `i` is `11 i + 2`.
fn body(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at * 11 + 2) as u8).collect()
}

fn direction(byte: u8) -> Direction {
    match byte {
        1 => Direction::ClientToOwner,
        _ => Direction::OwnerToClient,
    }
}

fn hex<const N: usize>(text: &str) -> [u8; N] {
    assert_eq!(text.len(), 2 * N, "premise: {text} holds {N} bytes");
    std::array::from_fn(|at| {
        u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("premise: a hex pair")
    })
}

/// The kind byte, the direction byte, the covered body's length, the bytes of it in the first slice, and the tag.
///
/// Kinds 5 and 17 with no covered body have the additional authenticated data header bytes `[0, 160)`, the body crc `[164, 168)` and the domain block. Kinds 7 and 16 with a 16-byte covered body have header bytes `[0, 112)`, the key `[128, 160)`, the covered body, the body crc and the domain block. Both have an empty plaintext. Every other row has header bytes `[0, 176)` and the domain block as the additional authenticated data and the covered body as the plaintext: DATA kinds with a covered body of 15, 0 and 17 bytes, and kinds 1 to 4 and 21 with bodies that end inside a block, on a block boundary, inside the first slice, and past one and two 64-block steps of the hash.
const TAGS: [(u8, u8, usize, usize, &str); 17] = [
    (5, 1, 0, 0, "08328ee3f64a887257b7ee9660020f29"),
    (17, 2, 0, 0, "63c61dd424f46c860beb14a69856ac47"),
    (7, 2, 16, 16, "64c03d9bb070ba3f12a8c9829415165f"),
    (7, 2, 16, 5, "64c03d9bb070ba3f12a8c9829415165f"),
    (16, 1, 16, 0, "1f3a253950cf5f5f3fec680aad16a023"),
    (7, 2, 15, 15, "bd15fa549002bc9ba850a158ba2285e2"),
    (7, 2, 0, 0, "2172a3d2e24245142b26858b21ee034c"),
    (16, 1, 17, 16, "4d42ca0e18aa5d88451e6d9f48600fb5"),
    (1, 1, 1, 1, "01344fd9e81f3dde09be40c8c5be0850"),
    (1, 1, 16, 16, "f6f9af750e3b0ce18fd51207912d0a9a"),
    (1, 2, 17, 16, "bb07fa3a3e92e8c8853d577885a3357f"),
    (1, 2, 48, 20, "7310fd9529cc7fca9f7680419abb26bb"),
    (2, 2, 100, 37, "52b94e643c89a1d6d93192391d84de34"),
    (3, 1, 5, 3, "60b6d7fab59fbde062ff75b90754face"),
    (1, 1, 70, 70, "496382c60553af7d67488810a5319f82"),
    (21, 1, 1037, 1000, "0556b95905745249579bec088450cf69"),
    (4, 2, 2085, 0, "b42e8f15a94d2d46951d62f2b69ed285"),
];

/// RFC 8452, appendix C.2: the key, the nonce, the POLYVAL result and the tag of four of its vectors. The first is the empty message; the second is a 32-byte plaintext under the same key and nonce; the third and the fourth, with three and twelve bytes of plaintext and five and twenty bytes of additional data, have keys and nonces with no zero byte in the nonce. The derivation gives the message encryption key each tag is encrypted under, the nonce changes each sum's first twelve bytes, and the last three sums have their top bit set, so a derivation that orders its counter, its nonce or its halves otherwise, a closing step that leaves the nonce out and one that keeps the top bit each miss a tag.
#[test]
fn the_closing_steps_give_rfc_8452_s_tags_for_its_polyval_results() {
    for (key, nonce, sum, tag) in [
        (
            "0100000000000000000000000000000000000000000000000000000000000000",
            "030000000000000000000000",
            "00000000000000000000000000000000",
            "07f5f4169bbf55a8400cd47ea6fd400f",
        ),
        (
            "0100000000000000000000000000000000000000000000000000000000000000",
            "030000000000000000000000",
            "899b6381b3d46f0def7aa0517ba188f5",
            "e819e63abcd020b006a976397632eb5d",
        ),
        (
            "bae8e37fc83441b16034566b7a806c46bb91c3c5aedb64a6c590bc84d1a5e269",
            "e4b47801afc0577e34699b9e",
            "b91f91f96b159a7c611c05035b839e92",
            "93da9bb81333aee0c785b240d319719d",
        ),
        (
            "a44102952ef94b02b805249bac80e6f61455bfac8308a2d40d8c845117808235",
            "5c9e940fea2f582950a70d5a",
            "cc86ee22c861e1fd474c84676b42739c",
            "404099c2587f64979f21826706d497d5",
        ),
    ] {
        let siv = SivKey::new(&hex(key), hex(nonce));
        assert_eq!(siv.close(hex(sum)), hex::<16>(tag), "the sum {sum}");
    }
}

/// Every row's frame has the row's tag, whether its tag is computed alone or with the other rows'.
#[test]
fn a_frame_s_tag_is_the_aes_256_gcm_siv_tag_of_its_covered_bytes() {
    let siv = SivKey::new(&KEY, NONCE);
    let headers = TAGS.map(|(kind, ..)| header(kind));
    let bodies = TAGS.map(|(_, _, len, ..)| body(len));
    let inputs: Vec<MacInput<'_>> = TAGS
        .iter()
        .zip(&headers)
        .zip(&bodies)
        .map(|((&(_, way, _, first, _), header), body)| {
            let (first, second) = body.split_at(first);
            MacInput {
                endpoint: ENDPOINT,
                direction: direction(way),
                header,
                body: [first, second],
            }
        })
        .collect();
    for (input, &(kind, way, len, first, tag)) in inputs.iter().zip(&TAGS) {
        assert_eq!(
            siv.tag(input),
            hex::<16>(tag),
            "kind {kind}, direction {way}, a covered body of {len} bytes, {first} in the first slice"
        );
    }
    let mut together = [[0; 16]; TAGS.len()];
    assert_eq!(siv.tags(&inputs, &mut together), Some(()));
    assert_eq!(together, TAGS.map(|(.., tag)| hex::<16>(tag)));
    assert_eq!(
        siv.tags(&inputs, &mut together[1..]),
        None,
        "sixteen places for seventeen inputs"
    );
}

/// A covered body has one tag wherever its two slices divide it: every division of a 70-byte body, which ends inside a block, and of a DATA frame's 16-byte digest has the tag of the undivided body, a row of the table.
#[test]
fn a_tag_does_not_depend_on_where_the_covered_body_s_slices_divide() {
    let siv = SivKey::new(&KEY, NONCE);
    for (kind, way, len, tag) in [
        (1, 1, 70, "496382c60553af7d67488810a5319f82"),
        (7, 2, 16, "64c03d9bb070ba3f12a8c9829415165f"),
    ] {
        assert!(
            TAGS.contains(&(kind, way, len, len, tag)),
            "premise: the undivided body is a row of the table"
        );
        let (header, body) = (header(kind), body(len));
        for first in 0..=len {
            let (first, second) = body.split_at(first);
            let input = MacInput {
                endpoint: ENDPOINT,
                direction: direction(way),
                header: &header,
                body: [first, second],
            };
            assert_eq!(
                siv.tag(&input),
                hex::<16>(tag),
                "kind {kind}, {} of {len} bytes in the first slice",
                first.len()
            );
        }
    }
}
