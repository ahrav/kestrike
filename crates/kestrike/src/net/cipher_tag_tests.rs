//! The cipher tag's cases: the cipher against the vectors of FIPS 197 and SP 800-38A on both round paths, the derived keys and whole tags against values from the OpenSSL command and the `polyval` crate's own hash, the bits a tag covers against the bits the HMAC tag covers, bodies that differ in length alone, and a group against its inputs' own tags.

use super::auth::{KEY_LEN, keyed};
use super::auth_tests::{ENDPOINT, KEY, rings};
use super::cipher_tag::{CIPHER_LABEL, Cipher, CipherTags, HASH_LABEL, derived, detected};
use super::datagram::PeerId;
use super::frame::{AUTHENTICATED_LEN, Direction, KIND_AT, Kind, MacInput};

fn hex<const N: usize>(text: &str) -> [u8; N] {
    assert_eq!(text.len(), 2 * N);
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

/// A header whose byte `i` is `7 i + 3` modulo 256, with `kind` at the kind byte: every byte differs from its neighbours, so a layout that takes a byte from another place gives another hash.
fn header(kind: Kind) -> [u8; AUTHENTICATED_LEN] {
    let mut header = std::array::from_fn(|at| (7 * at + 3) as u8);
    header[KIND_AT] = kind as u8;
    header
}

/// `count` bytes from `first` upward.
fn counted(first: u8, count: usize) -> Vec<u8> {
    (0..count).map(|at| first.wrapping_add(at as u8)).collect()
}

/// A 64-bit xorshift stream, for inputs with no structure.
fn stream(mut state: u64) -> impl FnMut() -> u8 {
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as u8
    }
}

/// The cipher is AES-256 on the path a tag takes and on the table rounds: the example of FIPS 197, appendix C.3, and the four blocks of SP 800-38A, section F.1.5, alone and as one group. On a host whose CPU reports `neon` and `aes` the path a tag takes is the instruction rounds, so both paths meet the vectors there. A wrong S-box entry, key word, row shift, column mix or round count fails a vector.
#[test]
fn both_round_paths_are_aes_256_of_the_published_vectors() {
    let example = Cipher::new(&hex(
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
    ));
    #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
    let host = std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("aes");
    #[cfg(not(all(target_arch = "aarch64", target_endian = "little", not(miri))))]
    let host = false;
    assert_eq!(example.instructions, host);
    assert_eq!(detected(), host);
    let plain: [u8; 16] = hex("00112233445566778899aabbccddeeff");
    let sealed: [u8; 16] = hex("8ea2b7ca516745bfeafc49904b496089");
    assert_eq!(example.table_rounds(plain), sealed);
    let mut block = [plain];
    example.encrypt(&mut block);
    assert_eq!(block, [sealed]);

    let modes = Cipher::new(&hex(
        "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4",
    ));
    let plain: [[u8; 16]; 4] = [
        hex("6bc1bee22e409f96e93d7e117393172a"),
        hex("ae2d8a571e03ac9c9eb76fac45af8e51"),
        hex("30c81c46a35ce411e5fbc1191a0a52ef"),
        hex("f69f2445df4f9b17ad2b417be66c3710"),
    ];
    let sealed: [[u8; 16]; 4] = [
        hex("f3eed1bdb5d2a03c064b5a7e3db181f8"),
        hex("591ccb10d410ed26dc5ba74a31362870"),
        hex("b6ed21b99ca6f4f9f153e7b1beafed1d"),
        hex("23304b7a39f9f3ff067d8d8f9e24ecc7"),
    ];
    assert_eq!(plain.map(|block| modes.table_rounds(block)), sealed);
    let mut group = plain;
    modes.encrypt(&mut group);
    assert_eq!(group, sealed);
    for (block, sealed) in plain.into_iter().zip(sealed) {
        let mut alone = [block];
        modes.encrypt(&mut alone);
        assert_eq!(alone, [sealed]);
    }
}

/// Under keys and blocks with no structure, a group of one to four blocks through the path a tag takes gives each block the table rounds' value, so the instruction rounds keep each block's rounds to that block.
#[test]
fn a_group_of_blocks_takes_each_block_through_its_own_rounds() {
    let mut next = stream(0x9E37_79B9_7F4A_7C15);
    for _ in 0..64 {
        let cipher = Cipher::new(&std::array::from_fn(|_| next()));
        let blocks: [[u8; 16]; 4] = std::array::from_fn(|_| std::array::from_fn(|_| next()));
        let expected = blocks.map(|block| cipher.table_rounds(block));
        let mut four = blocks;
        cipher.encrypt(&mut four);
        assert_eq!(four, expected);
        let mut three = [blocks[0], blocks[1], blocks[2]];
        cipher.encrypt(&mut three);
        assert_eq!(three, [expected[0], expected[1], expected[2]]);
        let mut two = [blocks[2], blocks[3]];
        cipher.encrypt(&mut two);
        assert_eq!(two, [expected[2], expected[3]]);
        let mut one = [blocks[3]];
        cipher.encrypt(&mut one);
        assert_eq!(one, [expected[3]]);
    }
}

/// The keys and three whole tags equal values made outside the crate: the HMAC-SHA256 of each label and the AES-256 block from the OpenSSL command, and the POLYVAL from the `polyval` crate's own hash, over the stream the module's text states, written out byte by byte. The three inputs take the three layouts: no covered body, a covered body of 21 bytes in one slice and in two, and a DATA frame's body digest. A layout that orders the body behind the fixed bytes, pads the suffix otherwise, leaves a length out or takes a key from another label gives other values.
#[test]
fn the_keys_and_three_tags_equal_the_values_of_openssl_and_the_polyval_crate() {
    let pads = keyed(&KEY);
    assert_eq!(
        derived(&pads, CIPHER_LABEL),
        hex("e79cd7ffde63bc5444b7795bb4e439be1ca453a4ee8a7db8d625e167fcfe61d2"),
    );
    assert_eq!(
        derived(&pads, HASH_LABEL)[..16],
        hex::<16>("513ea9186c2f681202b6872f45f8577d"),
    );
    let tags = CipherTags::new(&KEY);

    let get = header(Kind::Get);
    let input = MacInput {
        endpoint: ENDPOINT,
        direction: Direction::ClientToOwner,
        header: &get,
        body: [&[], &[]],
    };
    assert_eq!(tags.tag(&input), hex("645ccfa180e6e58d5edd30aba9289059"));

    let start = header(Kind::Start);
    let body = counted(0xA0, 21);
    for split in [0, 5, 16, 21] {
        let (first, second) = body.split_at(split);
        let input = MacInput {
            endpoint: ENDPOINT,
            direction: Direction::OwnerToClient,
            header: &start,
            body: [first, second],
        };
        assert_eq!(
            tags.tag(&input),
            hex("6324dce8f62ae4f2070e115f30592315"),
            "split at {split}"
        );
    }

    let data = header(Kind::Data);
    let digest = counted(0xD0, 16);
    for split in [0, 7, 16] {
        let (first, second) = digest.split_at(split);
        let input = MacInput {
            endpoint: ENDPOINT,
            direction: Direction::OwnerToClient,
            header: &data,
            body: [first, second],
        };
        assert_eq!(
            tags.tag(&input),
            hex("410d0d6b5468aeb89ad79fc51db7b320"),
            "split at {split}"
        );
    }
}

/// The input of one frame in `direction` with its covered body in one slice.
fn input_of<'b>(
    direction: Direction,
    header: &'b [u8; AUTHENTICATED_LEN],
    body: &'b [u8],
) -> MacInput<'b> {
    MacInput {
        endpoint: ENDPOINT,
        direction,
        header,
        body: [body, &[]],
    }
}

/// In each layout, a changed bit of the header, of the body, of the endpoint or of the direction changes the cipher tag exactly where it changes the HMAC tag of the same key: the cipher tag covers every bit the HMAC tag covers and no other. The layouts of 180 fixed bytes have bits of both kinds, so neither side of their comparison is empty. A hash that skips a covered byte, such as the body crc or the session epoch of the domain block, keeps its tag where the HMAC tag changes.
#[test]
fn a_bit_changes_the_cipher_tag_exactly_where_it_changes_the_hmac_tag() {
    let (ring, _) = rings();
    let tags = CipherTags::new(&KEY);
    let both = |input: &MacInput<'_>| (ring.tag(PeerId(0), input).unwrap(), tags.tag(input));
    let bodies = [Vec::new(), counted(0x40, 37), counted(0xD0, 16)];
    let layouts = [
        (Kind::Get, Direction::ClientToOwner, &bodies[0], true),
        (Kind::Start, Direction::OwnerToClient, &bodies[1], false),
        (Kind::Data, Direction::OwnerToClient, &bodies[2], true),
        (Kind::PutData, Direction::ClientToOwner, &bodies[2], true),
    ];
    for (kind, direction, body, short) in layouts {
        let base = header(kind);
        let (hmac, cipher) = both(&input_of(direction, &base, body));
        let (mut covered, mut free) = (0, 0);
        for bit in 0..8 * AUTHENTICATED_LEN {
            let mut changed = base;
            changed[bit / 8] ^= 1 << (bit % 8);
            let (other_hmac, other_cipher) = both(&input_of(direction, &changed, body));
            assert_eq!(
                other_hmac == hmac,
                other_cipher == cipher,
                "{kind:?}: header bit {bit}"
            );
            if other_hmac == hmac {
                free += 1;
            } else {
                covered += 1;
            }
        }
        assert!(
            covered > 0 && (free > 0) == short,
            "{kind:?}: {covered} covered, {free} free"
        );
        for bit in 0..8 * body.len() {
            let mut changed = body.clone();
            changed[bit / 8] ^= 1 << (bit % 8);
            let (other_hmac, other_cipher) = both(&input_of(direction, &base, &changed));
            assert_ne!(other_hmac, hmac, "{kind:?}: body bit {bit}");
            assert_ne!(other_cipher, cipher, "{kind:?}: body bit {bit}");
        }
        let mut elsewhere = input_of(direction, &base, body);
        elsewhere.endpoint ^= 1;
        assert_ne!(tags.tag(&elsewhere), cipher, "{kind:?}: the endpoint");
        let mut reversed = input_of(direction, &base, body);
        reversed.direction = match direction {
            Direction::ClientToOwner => Direction::OwnerToClient,
            Direction::OwnerToClient => Direction::ClientToOwner,
        };
        assert_ne!(tags.tag(&reversed), cipher, "{kind:?}: the direction");
    }
}

/// Under one header, bodies of zero bytes of every length from none to 48 have pairwise different tags, for a kind whose body the tag covers whole and for a DATA frame, whose body of 16 bytes stands in the fixed bytes as a digest: zero bytes pad a body to whole blocks and fill the short layout's last block, so only the length block tells these inputs apart. A hash that leaves a length out of that block gives two of them one tag.
#[test]
fn bodies_that_differ_in_length_alone_have_different_tags() {
    let tags = CipherTags::new(&KEY);
    let zeros = [0; 48];
    for kind in [Kind::Start, Kind::Data] {
        let header = header(kind);
        let mut seen: Vec<[u8; 16]> = Vec::new();
        for len in 0..=zeros.len() {
            let tag = tags.tag(&MacInput {
                endpoint: ENDPOINT,
                direction: Direction::OwnerToClient,
                header: &header,
                body: [&zeros[..len], &[]],
            });
            assert!(!seen.contains(&tag), "{kind:?}: a body of {len} zero bytes");
            seen.push(tag);
        }
    }
}

/// A group of two, three or four inputs of mixed layouts gets each input's own tag, in the inputs' order.
#[test]
fn a_group_s_tags_are_its_inputs_own_tags() {
    let tags = CipherTags::new(&[0x5A; KEY_LEN]);
    let headers = [Kind::Get, Kind::Start, Kind::Data, Kind::Ack].map(header);
    let bodies = [Vec::new(), counted(1, 70), counted(9, 16), Vec::new()];
    let inputs: [MacInput<'_>; 4] = std::array::from_fn(|at| MacInput {
        endpoint: ENDPOINT + at as u32,
        direction: Direction::OwnerToClient,
        header: &headers[at],
        body: [&bodies[at], &[]],
    });
    let own = inputs.each_ref().map(|input| tags.tag(input));
    assert_eq!(tags.tags(inputs.each_ref()), own);
    assert_eq!(
        tags.tags([&inputs[2], &inputs[0], &inputs[1]]),
        [own[2], own[0], own[1]]
    );
    assert_eq!(tags.tags([&inputs[3], &inputs[1]]), [own[3], own[1]]);
    for (at, tag) in own.iter().enumerate() {
        assert!(!own[..at].contains(tag), "input {at}");
    }
}
