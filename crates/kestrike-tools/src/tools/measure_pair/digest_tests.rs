//! The samples file's digest against the measuring programs' own SHA-256.

use super::hex;
use crate::measure::sha256;

/// `hex` gives the digest that `measure::sha256::hex` gives, in the form `is_hex` takes, for an
/// empty slice, one byte, a slice that ends on a block of 64 bytes and one a byte past it. The
/// empty slice's digest is also the published one, which neither implementation computed.
#[test]
fn the_digest_is_the_measuring_programs_own_around_a_block_s_end() {
    for length in [0_usize, 1, 64, 65] {
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(length).collect();
        let digest = hex(&bytes);
        assert_eq!(digest, sha256::hex(&bytes), "{length} bytes");
        assert!(sha256::is_hex(&digest), "{length} bytes: {digest}");
    }
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert_eq!(hex(&[]), empty);
}
