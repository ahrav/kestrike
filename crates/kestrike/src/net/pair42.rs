include!("lazy42.rs");

impl Powers {
    pub(super) fn digest_pair(&self, bodies: [&[u8]; 2]) -> [[u8; BLOCK]; 2] {
        assert!(
            std::arch::is_aarch64_feature_detected!("neon")
                && std::arch::is_aarch64_feature_detected!("aes")
                && std::arch::is_aarch64_feature_detected!("sha3")
        );
        unsafe { pair(self, bodies) }
    }
}

#[target_feature(enable = "neon,aes,sha3")]
fn pair(powers: &Powers, bodies: [&[u8]; 2]) -> [[u8; BLOCK]; 2] {
    let entries = &powers.entries;
    let blocks = bodies.map(|body| body.len().div_ceil(BLOCK));
    let count = blocks[0] / STEP;
    if count == 0 || count != blocks[1] / STEP {
        return bodies.map(|body| absorb(powers, 0, body, &[]));
    }
    let mut sums = [0u128; 2];
    let mut at = [std::ptr::null(); 2];
    let mut last = [std::ptr::null(); 2];
    let mut assembled = [[0u8; PAIR_LEN]; 2];
    for k in 0..2 {
        let (head, steps) = bodies[k].split_at(blocks[k] % STEP * BLOCK);
        if !head.is_empty() {
            sums[k] = u128::from_le_bytes(fold(entries, 0, head, &[]));
        }
        let (whole, tail) = steps.split_at(steps.len() / BLOCK * BLOCK);
        at[k] = steps.as_ptr();
        last[k] = match (whole.last_chunk::<BLOCK>(), steps.last_chunk::<BLOCK>()) {
            (Some(before), Some(end)) if !tail.is_empty() => {
                let padded = ending(end, tail.len().wrapping_neg());
                // SAFETY: the load reads the 16 bytes of `before`, and the two stores write the 32 bytes of `assembled[k]`.
                unsafe {
                    vst1q_u8(assembled[k].as_mut_ptr(), vld1q_u8(before.as_ptr()));
                    vst1q_u8(assembled[k].as_mut_ptr().add(BLOCK), padded);
                }
                assembled[k].as_ptr()
            }
            _ => steps[steps.len() - PAIR_LEN..].as_ptr(),
        };
    }
    // SAFETY: each run holds `count` steps, the last of them 992 bytes or more, and each `last` points at 32 readable
    // bytes that outlive the call: the end of its run or its row of `assembled`.
    let sums = unsafe { steps_lazy(entries, sums, at, 2 * count, last) };
    sums.map(u128::to_le_bytes)
}
