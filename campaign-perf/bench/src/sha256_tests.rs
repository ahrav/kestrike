use std::io::Read as _;

use crate::sha256::{Digested, Sha256, hex};

#[test]
fn the_digest_equals_the_standard_s_vectors() {
    assert_eq!(
        hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        hex(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn a_length_on_each_side_of_a_block_s_padding_bound_gives_the_reference_digest() {
    let reference = [
        (
            55,
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
        ),
        (
            56,
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
        ),
        (
            63,
            "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
        ),
        (
            64,
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
        ),
        (
            65,
            "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0",
        ),
        (
            119,
            "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
        ),
        (
            120,
            "2f3d335432c70b580af0e8e1b3674a7c020d683aa5f73aaaedfdc55af904c21c",
        ),
    ];
    for (length, digest) in reference {
        assert_eq!(hex(&vec![b'a'; length]), digest, "{length}");
    }
}

#[test]
fn a_digest_taken_in_pieces_or_through_a_reader_is_the_digest_of_the_whole() {
    let bytes: Vec<u8> = (0..1000u32).map(|at| (at % 251) as u8).collect();
    let whole = hex(&bytes);
    for piece in [1, 7, 55, 63, 64, 65, 128, 999] {
        let mut digest = Sha256::new();
        bytes.chunks(piece).for_each(|bytes| digest.update(bytes));
        assert_eq!(digest.hex(), whole, "{piece}");
    }
    let mut reader = Digested::new(&bytes[..]);
    let mut read = Vec::new();
    reader.read_to_end(&mut read).expect("reads");
    assert_eq!((reader.hex(), read), (whole, bytes));
}
