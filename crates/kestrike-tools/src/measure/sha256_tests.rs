use sha2::{Digest, Sha256};

use super::{digest, hex};

#[test]
fn the_standard_vectors_give_their_digests() {
    let million = vec![b'a'; 1_000_000];
    let vectors: [(&[u8], &str); 5] = [
        (
            b"",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
        (
            b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        ),
        (
            &million,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
    ];
    for (message, expected) in vectors {
        assert_eq!(hex(message), expected, "{} bytes", message.len());
    }
}

/// Lengths 0 to 300 cross the padding cases at 55, 56 and 64 bytes several times.
#[test]
fn every_padding_length_agrees_with_an_independent_implementation() {
    let message: Vec<u8> = (0..300u32).map(|at| (at * 31 + 7) as u8).collect();
    for length in 0..=message.len() {
        let expected: [u8; 32] = Sha256::digest(&message[..length]).into();
        assert_eq!(digest(&message[..length]), expected, "{length} bytes");
    }
}
