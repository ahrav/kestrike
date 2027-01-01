//! The sum of products over GF(2) on the CPU's carry-less multiply: PMULL on AArch64, PCLMULQDQ on x86-64.
//!
//! Detection and the call it covers stand in one function, so a caller needs no `unsafe` and reaches no kernel that its CPU lacks.

#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

/// The sum of the products of `weights` and the little-endian `words`, pair by pair and unreduced, or `None` where this build has no kernel for the CPU.
pub(crate) fn sum(weights: &[u64], words: &[[u8; 8]]) -> Option<u128> {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("pmull")
    {
        // SAFETY: the CPU supports the function's NEON and AES target features and the
        // 64-bit PMULL instruction, which Linux reports separately from AES.
        return Some(unsafe { pmull(weights, words) });
    }
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("pclmulqdq") {
        // SAFETY: the CPU supports PCLMULQDQ, the function's one target feature beyond those of every x86-64.
        return Some(unsafe { clmul(weights, words) });
    }
    let _ = (weights, words);
    None
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,aes")]
fn pmull(weights: &[u64], words: &[[u8; 8]]) -> u128 {
    use std::arch::aarch64::{
        vdupq_n_u64, veorq_u64, vmull_p64, vreinterpretq_p128_u64, vreinterpretq_u64_p128,
    };
    // In one sum each addition would wait for the one ahead of it.
    let mut sums = [vdupq_n_u64(0); 8];
    for (weights, words) in weights.chunks(8).zip(words.chunks(8)) {
        for ((sum, weight), word) in sums.iter_mut().zip(weights).zip(words) {
            let product = vmull_p64(*weight, u64::from_le_bytes(*word));
            *sum = veorq_u64(*sum, vreinterpretq_u64_p128(product));
        }
    }
    vreinterpretq_p128_u64(
        sums.into_iter()
            .fold(vdupq_n_u64(0), |a, b| veorq_u64(a, b)),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "pclmulqdq")]
fn clmul(weights: &[u64], words: &[[u8; 8]]) -> u128 {
    use std::arch::x86_64::{
        _mm_clmulepi64_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_setzero_si128,
        _mm_srli_si128, _mm_xor_si128,
    };
    // In one sum each addition would wait for the one ahead of it.
    let mut sums = [_mm_setzero_si128(); 8];
    for (weights, words) in weights.chunks(8).zip(words.chunks(8)) {
        for ((sum, weight), word) in sums.iter_mut().zip(weights).zip(words) {
            let weight = _mm_cvtsi64_si128(*weight as i64);
            let word = _mm_cvtsi64_si128(u64::from_le_bytes(*word) as i64);
            *sum = _mm_xor_si128(*sum, _mm_clmulepi64_si128::<0x00>(weight, word));
        }
    }
    let all = sums
        .into_iter()
        .fold(_mm_setzero_si128(), |a, b| _mm_xor_si128(a, b));
    let low = _mm_cvtsi128_si64(all) as u64;
    let high = _mm_cvtsi128_si64(_mm_srli_si128::<8>(all)) as u64;
    (u128::from(high) << 64) | u128::from(low)
}
