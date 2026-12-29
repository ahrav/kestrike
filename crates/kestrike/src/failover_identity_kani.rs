//! Kani controls of the volume field's and the ownership key's proofs in `failover::identity`. Each cover runs the
//! production function with one input changed and is the negation of an assertion of its proof, so a cover that is met
//! shows that the proof refuses the planted form.
//!
//! Bounds: the length byte, the name's bytes and both raw keys are symbolic over the whole of their types, as in the
//! proofs. The rules the covers compare with are the ones the proofs assert.

#[cfg(kani)]
mod verification {
    use crate::failover::identity::verification::{grammar, refusal};
    use crate::failover::identity::{Key, MAX_VOLUME_LEN, is_volume_field};

    /// A check that reads the low seven bits of each byte takes a byte past ASCII for a digit. One that leaves out the
    /// last digit, and one that leaves out the bytes behind the name, admits any value there. One that counts the
    /// digits one short refuses a name of the grammar.
    #[kani::proof]
    #[kani::unwind(22)]
    fn each_planted_volume_check_differs_from_the_grammar() {
        let (len, name): (u8, [u8; MAX_VOLUME_LEN]) = (kani::any(), kani::any());
        let admitted = grammar(len, &name);
        let low = name.map(|byte| byte & 0x7F);
        kani::cover!(is_volume_field(len, &low) && !admitted);
        let mut last = name;
        if usize::from(len) == MAX_VOLUME_LEN {
            last[MAX_VOLUME_LEN - 1] = b'0';
        }
        kani::cover!(is_volume_field(len, &last) && !admitted);
        let mut cleared = name;
        for (at, byte) in cleared.iter_mut().enumerate() {
            if at >= usize::from(len) {
                *byte = 0;
            }
        }
        kani::cover!(is_volume_field(len, &cleared) && !admitted);
        kani::cover!(!is_volume_field(len.wrapping_sub(1), &name) && admitted);
    }

    /// A codec that takes the halves of the raw key the other way round names another refusal, encodes another raw key
    /// and orders by the incarnation first. A decoder that reads a zero incarnation as 1 admits an unusable key.
    #[kani::proof]
    fn each_planted_key_codec_breaks_an_assertion_of_the_proof() {
        let (raw, other): (u64, u64) = (kani::any(), kani::any());
        let expected = refusal(raw);
        let swapped = Key::decode(raw.rotate_left(32));
        kani::cover!(swapped.is_err_and(|error| Some(error) != expected));
        kani::cover!(swapped.is_ok_and(|key| key.encode() != raw));
        let second = Key::decode(other.rotate_left(32));
        kani::cover!(matches!((swapped, second), (Ok(a), Ok(b)) if a.cmp(&b) != raw.cmp(&other)));
        kani::cover!(Key::decode(raw | 1).is_ok() && expected.is_some());
    }
}
