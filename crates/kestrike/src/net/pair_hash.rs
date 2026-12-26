//! A pair digest of a GET DATA body under a session's pair key: a 16-byte almost-universal hash that multiplies the body's blocks by each other, two at a time, where POLYVAL multiplies each block by a power of its key.
//!
//! Nothing outside this module's cases builds a [`PairHash`]: a DATA frame's tag covers its body through [`DataHash`](super::data_hash::DataHash), and this digest is another function of the body under another key, so a frame whose tag covered it would be another wire format, one both endpoints and the simulated ones share.
//!
//! The digest, with `dot(a, b)` the product `a * b * x^-128` modulo `x^128 + x^127 + x^126 + x^121 + 1`, POLYVAL's product (RFC 8452), over 16-byte blocks read as little-endian polynomials:
//!
//! - The body's two slices are one stream, zero-padded to whole 32-byte pairs of blocks, and the stream is cut into spans of 64 pairs, 2,048 bytes, the last span shorter when the stream ends inside it.
//! - The key is 2,064 bytes: 128 mask blocks `K[0]` to `K[127]`, then the block `H`.
//! - A span whose pairs are `(a[i], b[i])` has the value `y`, the sum over its pairs of `dot(a[i] + K[2i], b[i] + K[2i + 1])`.
//! - From `acc = 0`, each span in order gives `acc = dot(acc, H) + y`, and the digest is the last `acc`: the spans' values as the coefficients of a polynomial in `H`, the last span's the constant, so a body of one span has that span's value and an empty body 16 zero bytes.
//!
//! A pair's product is Winograd's pairing of an inner product's terms (S. Winograd, *A New Algorithm for Inner Product*, IEEE Transactions on Computers C-17, 1968), which message authentication took up as the NH family of UMAC (Black, Halevi, Krawczyk, Krovetz and Rogaway, CRYPTO 1999): one field multiplication covers two blocks of the body, where a polynomial hash spends one on each.
//!
//! Collision bound. Take two different bodies of one length, the length a DATA header carries beside the digest, under a key drawn uniformly. They have the same count of pairs in every span and differ in some block of some pair. Fix every key block but the mask of that pair's other block: the two span values then differ by `dot(k, d) + c`, for that mask `k`, the bodies' nonzero difference `d` in the block where they differ, and a `c` that `k` does not enter, so the values agree for exactly one of the `2^128` values of `k`. Bodies whose values differ in some span collide only where `H` is a root of a nonzero polynomial of degree at most `J - 1`, for the span count `J`. So two such bodies collide with probability at most `J / 2^128`, against `ceil(len / 16) / 2^128` for POLYVAL of the body: 4 against 512 for an 8,192-byte body.
//!
//! Invariants owned by this module:
//!
//! - [`PairHash::digest`] returns the value above on every CPU and allocates nothing.
//! - On aarch64 with `neon`, `aes` and `sha3`, a pair costs four carry-less multiplications, its four half products, where a pair of POLYVAL blocks costs six, and a span reduces once.
//! - A hash's key and accumulator stay in the hash and the computation; the type has no `Debug`.

use polyval::Polyval;
use polyval::universal_hash::UniversalHash;

use super::frame::DATA_DIGEST_LEN;

/// Bytes of a block.
const BLOCK: usize = 16;

/// Bytes of a pair of blocks.
const PAIR: usize = 2 * BLOCK;

/// Pairs of a whole span.
const PAIRS: usize = 64;

/// Bytes of a whole span, and of a key's mask blocks.
const SPAN: usize = PAIRS * PAIR;

/// Bytes the vector engine's unrolled passes take at once, a whole number of which make a span.
const STRIDE: usize = 1024;

const _: () = assert!(SPAN.is_multiple_of(STRIDE));

/// Bytes of a pair key: the mask blocks, then `H`.
pub(super) const PAIR_KEY_LEN: usize = SPAN + BLOCK;

/// A session's pair key as a keyed hash.
pub(super) struct PairHash {
    engine: Engine,
}

/// The implementation computing a hash's digest, chosen once when the hash is built.
enum Engine {
    /// The `polyval` crate's product, one field multiplication a call.
    Portable([u8; PAIR_KEY_LEN]),
    /// The key's mask blocks and `H` on a cache-line boundary, which each pair multiplies with `pmull`.
    #[cfg(target_arch = "aarch64")]
    Pmull(pmull::Keys),
}

impl PairHash {
    /// The hash keyed by `key`, on the vector engine where the CPU has its features.
    pub(super) fn new(key: &[u8; PAIR_KEY_LEN]) -> Self {
        #[cfg(target_arch = "aarch64")]
        if let Some(keys) = pmull::Keys::new(key) {
            return Self {
                engine: Engine::Pmull(keys),
            };
        }
        Self::portable(key)
    }

    /// The hash keyed by `key` on the `polyval` crate, whatever the CPU.
    pub(super) fn portable(key: &[u8; PAIR_KEY_LEN]) -> Self {
        Self {
            engine: Engine::Portable(*key),
        }
    }

    /// The pair digest of `body`, its two slices read as one stream zero-padded to whole pairs.
    pub(super) fn digest(&self, body: [&[u8]; 2]) -> [u8; DATA_DIGEST_LEN] {
        match &self.engine {
            Engine::Portable(key) => portable(key, body),
            #[cfg(target_arch = "aarch64")]
            Engine::Pmull(keys) => keys.digest(body),
        }
    }

    /// Whether the hash runs on the vector engine.
    #[cfg(test)]
    pub(super) fn is_vector(&self) -> bool {
        !matches!(self.engine, Engine::Portable(_))
    }
}

/// A body as runs of whole pairs, in stream order.
struct Runs<'a> {
    /// The first slice's whole pairs.
    whole: &'a [u8],
    /// When the first slice ends inside a pair, the pair its last bytes start, completed by the second slice's first bytes and, where those run out, by zeros.
    straddle: Option<[u8; PAIR]>,
    /// The whole pairs of the second slice's bytes after those the straddling pair took.
    rest: &'a [u8],
    /// When the stream ends inside a pair, its last bytes followed by zeros.
    last: Option<[u8; PAIR]>,
}

impl<'a> Runs<'a> {
    #[inline]
    fn of(body: [&'a [u8]; 2]) -> Self {
        let [first, second] = body;
        let (whole, tail) = first.split_at(first.len() / PAIR * PAIR);
        let (join, rest) = second.split_at((tail.len().wrapping_neg() % PAIR).min(second.len()));
        let (rest, end) = rest.split_at(rest.len() / PAIR * PAIR);
        Self {
            whole,
            straddle: (!tail.is_empty()).then(|| padded(tail, join)),
            rest,
            last: (!end.is_empty()).then(|| padded(end, &[])),
        }
    }

    /// The four runs, an absent pair as an empty run.
    #[inline]
    fn each(&self) -> [&[u8]; 4] {
        fn run(pair: &Option<[u8; PAIR]>) -> &[u8] {
            pair.as_ref().map_or(&[], |pair| pair)
        }
        [self.whole, run(&self.straddle), self.rest, run(&self.last)]
    }
}

/// `start` then `more`, together shorter than a pair or a whole one, followed by zeros.
#[inline]
fn padded(start: &[u8], more: &[u8]) -> [u8; PAIR] {
    let mut pair = [0; PAIR];
    pair[..start.len()].copy_from_slice(start);
    pair[start.len()..start.len() + more.len()].copy_from_slice(more);
    pair
}

/// `dot(a, b)`: the `polyval` crate's POLYVAL of the one block `a` under the key `b`.
fn dot(a: &[u8; BLOCK], b: &[u8; BLOCK]) -> [u8; BLOCK] {
    let mut product = Polyval::new(&(*b).into());
    product.update_padded(a);
    product.finalize().into()
}

/// The sum of two blocks.
fn sum(a: &[u8; BLOCK], b: &[u8; BLOCK]) -> [u8; BLOCK] {
    std::array::from_fn(|at| a[at] ^ b[at])
}

/// The pair digest of `body` under `key`, one [`dot`] a pair and one a span.
fn portable(key: &[u8; PAIR_KEY_LEN], body: [&[u8]; 2]) -> [u8; DATA_DIGEST_LEN] {
    let (masks, h) = key.split_at(SPAN);
    let (masks, []) = masks.as_chunks::<BLOCK>() else {
        unreachable!("the mask blocks are whole")
    };
    let Some(h) = h.first_chunk::<BLOCK>() else {
        unreachable!("a pair key ends with the block H")
    };
    let runs = Runs::of(body);
    let (mut acc, mut value, mut at) = ([0; BLOCK], [0; BLOCK], 0);
    for run in runs.each() {
        for pair in run.as_chunks::<PAIR>().0 {
            let (Some(a), Some(b)) = (pair.first_chunk(), pair.last_chunk()) else {
                unreachable!("a pair holds two blocks")
            };
            let product = dot(&sum(a, &masks[2 * at]), &sum(b, &masks[2 * at + 1]));
            value = sum(&value, &product);
            at += 1;
            if at == PAIRS {
                acc = sum(&dot(&acc, h), &value);
                (value, at) = ([0; BLOCK], 0);
            }
        }
    }
    if at != 0 {
        acc = sum(&dot(&acc, h), &value);
    }
    acc
}

/// The pair digest with the `pmull` carry-less multiply and three-way `eor3` sums in NEON registers.
#[cfg(target_arch = "aarch64")]
mod pmull {
    use std::arch::aarch64::{
        uint8x16_t, vdupq_n_u8, vdupq_n_u64, veorq_u8, vld1q_u8, vreinterpretq_u8_u64, vst1q_u8,
    };

    use super::{BLOCK, DATA_DIGEST_LEN, PAIR, PAIR_KEY_LEN, PAIRS, Runs, SPAN, STRIDE, padded};

    /// Bytes of two pairs, which one pass of the loop takes.
    const DOUBLE: usize = 2 * PAIR;

    /// x^63 + x^62 + x^57: modulo x^128 + x^127 + x^126 + x^121 + 1, x^-64 equals x^64 plus this polynomial.
    const P1: u64 = 0xC200_0000_0000_0000;

    /// A pair key's mask blocks on a 64-byte boundary, so a pass's four masks fill one cache line, then `H`.
    ///
    /// Only [`Keys::new`] builds one, after runtime detection reported `neon`, `aes` and `sha3`, every CPU feature this module's functions enable.
    #[repr(C, align(64))]
    pub(super) struct Keys {
        masks: [u8; SPAN],
        h: [u8; BLOCK],
    }

    impl Keys {
        /// `key` on a CPU that reports `neon`, `aes` and `sha3`; `None` on every other CPU.
        pub(super) fn new(key: &[u8; PAIR_KEY_LEN]) -> Option<Self> {
            let detected = std::arch::is_aarch64_feature_detected!("neon")
                && std::arch::is_aarch64_feature_detected!("aes")
                && std::arch::is_aarch64_feature_detected!("sha3");
            let (Some(masks), Some(h)) = (key.first_chunk(), key.last_chunk()) else {
                unreachable!("a pair key holds its mask blocks and H")
            };
            detected.then_some(Self {
                masks: *masks,
                h: *h,
            })
        }

        /// The pair digest of `body`, its two slices read as one stream zero-padded to whole pairs.
        pub(super) fn digest(&self, body: [&[u8]; 2]) -> [u8; DATA_DIGEST_LEN] {
            // SAFETY: only `new` builds a `Keys`, after runtime detection reported every CPU feature `short` and `digest` enable.
            unsafe {
                match body {
                    [first, []] if first.len() < STRIDE => short(self, first),
                    _ => digest(self, body),
                }
            }
        }
    }

    /// The digest of `body`, one slice shorter than a stride, under `keys`: each pair through [`Open::pair`], the last one zero-padded when the body ends inside it, then one close. It runs none of the unrolled passes, whose register sets cost a call the saving of every register they clobber.
    #[target_feature(enable = "neon,aes,sha3")]
    fn short(keys: &Keys, body: &[u8]) -> [u8; DATA_DIGEST_LEN] {
        #[cfg(test)]
        crate::isa_witness::ran(crate::isa_witness::Kernel::PairPmull);
        debug_assert!(body.len() < STRIDE);
        let mut open = Open::new(keys);
        let (pairs, tail) = body.as_chunks::<PAIR>();
        let (masks, _) = keys.masks.as_chunks::<PAIR>();
        for (pair, mask) in pairs.iter().zip(masks) {
            open.pair(pair, mask);
        }
        if !tail.is_empty() {
            // A body shorter than a stride holds fewer whole pairs than a span has pairs of masks.
            open.pair(&padded(tail, &[]), &masks[pairs.len()]);
        }
        if !body.is_empty() {
            open.close();
        }
        let mut bytes = [0; BLOCK];
        // SAFETY: the store writes the 16 bytes of `bytes`.
        unsafe { vst1q_u8(bytes.as_mut_ptr(), open.acc) };
        bytes
    }

    /// The digest of `first` then `second` under `keys`: each run of whole pairs in stream order through [`Open::absorb`], then the open span's close.
    #[target_feature(enable = "neon,aes,sha3")]
    fn digest(keys: &Keys, body: [&[u8]; 2]) -> [u8; DATA_DIGEST_LEN] {
        #[cfg(test)]
        crate::isa_witness::ran(crate::isa_witness::Kernel::PairPmull);
        let runs = Runs::of(body);
        let mut open = Open::new(keys);
        for run in runs.each() {
            open.absorb(run);
        }
        if open.at != 0 {
            open.close();
        }
        let mut bytes = [0; BLOCK];
        // SAFETY: the store writes the 16 bytes of `bytes`.
        unsafe { vst1q_u8(bytes.as_mut_ptr(), open.acc) };
        bytes
    }

    // Loads the two pairs at `$first` and `$second` bytes from `{data}` and their masks from the same places of `{masks}`, sums each block with its mask into `$a` to `$d`, and runs `$swap_b` and `$swap_d`, the `ext` of each pair's second factor that swaps its halves into the register the multiplications read: ten vector instructions.
    macro_rules! gather {
        ($first:literal, $second:literal, $a:literal, $b:literal, $c:literal, $d:literal, $swap_b:literal, $swap_d:literal) => {
            concat!(
                "ldp q",
                $a,
                ", q",
                $b,
                ", [{data}, #",
                $first,
                "]\n",
                "ldp q20, q21, [{masks}, #",
                $first,
                "]\n",
                "ldp q",
                $c,
                ", q",
                $d,
                ", [{data}, #",
                $second,
                "]\n",
                "ldp q22, q23, [{masks}, #",
                $second,
                "]\n",
                "eor v",
                $a,
                ".16b, v",
                $a,
                ".16b, v20.16b\n",
                "eor v",
                $b,
                ".16b, v",
                $b,
                ".16b, v21.16b\n",
                "eor v",
                $c,
                ".16b, v",
                $c,
                ".16b, v22.16b\n",
                "eor v",
                $d,
                ".16b, v",
                $d,
                ".16b, v23.16b\n",
                $swap_b,
                $swap_d,
            )
        };
    }
    // The eight half products of two gathered pairs into v26 to v31, v6 and v7, and four `eor3`, each adding two products to one of the four sums; the second pair's middle products have a sum of their own, so no sum waits on more than one `eor3` a pass.
    macro_rules! multiply {
        ($a:literal, $b:literal, $c:literal, $d:literal, $bs:literal, $ds:literal) => {
            concat!(
                "pmull v26.1q, v",
                $a,
                ".1d, v",
                $b,
                ".1d\n",
                "pmull2 v27.1q, v",
                $a,
                ".2d, v",
                $b,
                ".2d\n",
                "pmull v28.1q, v",
                $a,
                ".1d, v",
                $bs,
                ".1d\n",
                "pmull2 v29.1q, v",
                $a,
                ".2d, v",
                $bs,
                ".2d\n",
                "pmull v30.1q, v",
                $c,
                ".1d, v",
                $d,
                ".1d\n",
                "pmull2 v31.1q, v",
                $c,
                ".2d, v",
                $d,
                ".2d\n",
                "pmull v6.1q, v",
                $c,
                ".1d, v",
                $ds,
                ".1d\n",
                "pmull2 v7.1q, v",
                $c,
                ".2d, v",
                $ds,
                ".2d\n",
                "eor3 {low:v}.16b, {low:v}.16b, v26.16b, v30.16b\n",
                "eor3 {high:v}.16b, {high:v}.16b, v27.16b, v31.16b\n",
                "eor3 {even:v}.16b, {even:v}.16b, v28.16b, v29.16b\n",
                "eor3 {odd:v}.16b, {odd:v}.16b, v6.16b, v7.16b\n",
            )
        };
    }
    // A stride's passes alternate between two sets of registers, so one pass gathers while the pass before it multiplies and a multiplication enters the processor's window with its factors under way: an even pass keeps its factors in v16 to v19, v24 and v25.
    macro_rules! gather_a {
        ($first:literal, $second:literal) => {
            gather!(
                $first,
                $second,
                "16",
                "17",
                "18",
                "19",
                "ext v24.16b, v17.16b, v17.16b, #8\n",
                "ext v25.16b, v19.16b, v19.16b, #8\n"
            )
        };
    }
    macro_rules! multiply_a {
        () => {
            multiply!("16", "17", "18", "19", "24", "25")
        };
    }
    // An odd pass keeps its factors in v0 to v5.
    macro_rules! gather_b {
        ($first:literal, $second:literal) => {
            gather!(
                $first,
                $second,
                "0",
                "1",
                "2",
                "3",
                "ext v4.16b, v1.16b, v1.16b, #8\n",
                "ext v5.16b, v3.16b, v3.16b, #8\n"
            )
        };
    }
    macro_rules! multiply_b {
        () => {
            multiply!("0", "1", "2", "3", "4", "5")
        };
    }

    /// The stream's state between runs: the accumulator of the closed spans, and the unreduced sums of the open span's pairs with the count of those pairs. For factors A and B with 64-bit halves A0, A1, B0 and B1, `low` sums A0·B0, `high` sums A1·B1 and `middle` sums A0·B1 + A1·B0 in two halves, so the sum of the products A·B is low + middle·x^64 + high·x^128.
    struct Open<'k> {
        keys: &'k Keys,
        acc: uint8x16_t,
        low: uint8x16_t,
        high: uint8x16_t,
        middle: [uint8x16_t; 2],
        at: usize,
    }

    impl<'k> Open<'k> {
        #[inline]
        #[target_feature(enable = "neon")]
        fn new(keys: &'k Keys) -> Self {
            let zero = vdupq_n_u8(0);
            Self {
                keys,
                acc: zero,
                low: zero,
                high: zero,
                middle: [zero; 2],
                at: 0,
            }
        }

        /// Adds `run`, a whole number of pairs, to the stream: each pair takes the masks of its place in its span, and a span that reaches 64 pairs closes.
        #[inline]
        #[target_feature(enable = "neon,aes,sha3")]
        fn absorb(&mut self, mut run: &[u8]) {
            debug_assert!(run.len().is_multiple_of(PAIR));
            while !run.is_empty() {
                if self.at.is_multiple_of(STRIDE / PAIR)
                    && let Some((stride, later)) = run.split_first_chunk::<STRIDE>()
                {
                    let keys = self.keys;
                    let Some(masks) = keys.masks[self.at * PAIR..].first_chunk::<STRIDE>() else {
                        unreachable!(
                            "an open span that holds whole strides has a stride of masks left"
                        )
                    };
                    self.stride(stride, masks);
                    self.at += STRIDE / PAIR;
                    if self.at == PAIRS {
                        self.close();
                    }
                    run = later;
                    continue;
                }
                let (now, later) = run.split_at(((PAIRS - self.at) * PAIR).min(run.len()));
                let masks = &self.keys.masks[self.at * PAIR..][..now.len()];
                let (doubles, single) = now.as_chunks::<DOUBLE>();
                let (masks, mask) = masks.as_chunks::<DOUBLE>();
                if !doubles.is_empty() {
                    // SAFETY: `doubles` holds `doubles.len()` passes of 64 readable bytes, at least one, and `masks`, cut from the same length, as many.
                    unsafe {
                        self.passes(
                            doubles.as_ptr().cast(),
                            masks.as_ptr().cast(),
                            doubles.len(),
                        )
                    };
                }
                if let (Some(data), Some(mask)) =
                    (single.first_chunk::<PAIR>(), mask.first_chunk::<PAIR>())
                {
                    self.pair(data, mask);
                }
                self.at += now.len() / PAIR;
                if self.at == PAIRS {
                    self.close();
                }
                run = later;
            }
        }

        /// Adds the one pair `data`, under the masks `mask`, to the open span's sums; the caller counts the pair.
        #[inline]
        #[target_feature(enable = "neon,aes")]
        fn pair(&mut self, data: &[u8; PAIR], mask: &[u8; PAIR]) {
            let [a, b] = [0, 1].map(|at| {
                // SAFETY: each load reads 16 of the 32 bytes of `data` or of `mask`.
                unsafe {
                    veorq_u8(
                        vld1q_u8(data.as_ptr().add(at * BLOCK)),
                        vld1q_u8(mask.as_ptr().add(at * BLOCK)),
                    )
                }
            });
            let [low, high, cross, other] = products(a, b);
            self.low = veorq_u8(self.low, low);
            self.high = veorq_u8(self.high, high);
            self.middle[0] = veorq_u8(self.middle[0], veorq_u8(cross, other));
        }

        /// Adds `count` passes of two pairs, 64 bytes at `data` under the 64 bytes at `masks` each, to the open span's sums, in one assembly loop that gathers a pass and multiplies it.
        ///
        /// # Safety
        ///
        /// `count` is at least one, and `data` and `masks` each point to `64 * count` readable bytes.
        #[inline]
        #[target_feature(enable = "neon,aes,sha3")]
        unsafe fn passes(&mut self, data: *const u8, masks: *const u8, count: usize) {
            // SAFETY: the loop reads the `64 * count` bytes at `data` and at `masks`, which the caller made readable, and writes only the named registers.
            unsafe {
                std::arch::asm!(
                    "2:",
                    gather_a!("0", "32"),
                    multiply_a!(),
                    "add {data}, {data}, #64",
                    "add {masks}, {masks}, #64",
                    "subs {count}, {count}, #1",
                    "b.ne 2b",
                    data = inout(reg) data => _,
                    masks = inout(reg) masks => _,
                    count = inout(reg) count => _,
                    low = inout(vreg) self.low,
                    high = inout(vreg) self.high,
                    even = inout(vreg) self.middle[0],
                    odd = inout(vreg) self.middle[1],
                    out("v0") _, out("v1") _, out("v2") _, out("v3") _,
                    out("v4") _, out("v5") _, out("v6") _, out("v7") _,
                    out("v16") _, out("v17") _, out("v18") _, out("v19") _,
                    out("v20") _, out("v21") _, out("v22") _, out("v23") _,
                    out("v24") _, out("v25") _, out("v26") _, out("v27") _,
                    out("v28") _, out("v29") _, out("v30") _, out("v31") _,
                    options(readonly, nostack),
                );
            }
        }

        /// Adds the 16 passes of `stride`, under `masks`, to the open span's sums: the passes in a row with no branch between them, each gathered while the pass before it multiplies.
        #[inline]
        #[target_feature(enable = "neon,aes,sha3")]
        fn stride(&mut self, stride: &[u8; STRIDE], masks: &[u8; STRIDE]) {
            // SAFETY: the passes read the 1,024 bytes of `stride` and of `masks` and write only the named registers.
            unsafe {
                std::arch::asm!(
                    gather_a!("0", "32"),
                    gather_b!("64", "96"),
                    multiply_a!(),
                    gather_a!("128", "160"),
                    multiply_b!(),
                    gather_b!("192", "224"),
                    multiply_a!(),
                    gather_a!("256", "288"),
                    multiply_b!(),
                    gather_b!("320", "352"),
                    multiply_a!(),
                    gather_a!("384", "416"),
                    multiply_b!(),
                    gather_b!("448", "480"),
                    multiply_a!(),
                    gather_a!("512", "544"),
                    multiply_b!(),
                    gather_b!("576", "608"),
                    multiply_a!(),
                    gather_a!("640", "672"),
                    multiply_b!(),
                    gather_b!("704", "736"),
                    multiply_a!(),
                    gather_a!("768", "800"),
                    multiply_b!(),
                    gather_b!("832", "864"),
                    multiply_a!(),
                    gather_a!("896", "928"),
                    multiply_b!(),
                    gather_b!("960", "992"),
                    multiply_a!(),
                    multiply_b!(),
                    data = in(reg) stride.as_ptr(),
                    masks = in(reg) masks.as_ptr(),
                    low = inout(vreg) self.low,
                    high = inout(vreg) self.high,
                    even = inout(vreg) self.middle[0],
                    odd = inout(vreg) self.middle[1],
                    out("v0") _, out("v1") _, out("v2") _, out("v3") _,
                    out("v4") _, out("v5") _, out("v6") _, out("v7") _,
                    out("v16") _, out("v17") _, out("v18") _, out("v19") _,
                    out("v20") _, out("v21") _, out("v22") _, out("v23") _,
                    out("v24") _, out("v25") _, out("v26") _, out("v27") _,
                    out("v28") _, out("v29") _, out("v30") _, out("v31") _,
                    options(readonly, nostack, preserves_flags),
                );
            }
        }

        /// Closes the open span: the accumulator's four half products with `H` join the span's sums, which reduce once to the new accumulator, in one assembly block of 20 vector instructions whose sums are two-way `eor` alone.
        ///
        /// The reduction is (low + middle·x^64 + high·x^128)·x^-128 modulo x^128 + x^127 + x^126 + x^121 + 1, in two carry-less multiplications by [`P1`]. With T0 to T3 the sum's 64-bit limbs, x^-64 = x^64 + P1 gives T·x^-64 = (T1 + V0) + (T2 + V1 + T0)·x^64 + T3·x^128 for V = T0·P1, and the same step on that sum with W = (T1 + V0)·P1 gives the result (T2 + V1 + T0 + W0) + (T3 + W1 + T1 + V0)·x^64. V starts from `low`, whose low half is T0, beside the limbs' sums.
        #[inline]
        #[target_feature(enable = "neon,aes,sha3")]
        fn close(&mut self) {
            let zero = vdupq_n_u8(0);
            let h = block(&self.keys.h);
            let p1 = vreinterpretq_u8_u64(vdupq_n_u64(P1));
            // SAFETY: the instructions read and write only the named registers.
            unsafe {
                std::arch::asm!(
                    "ext {hs:v}.16b, {h:v}.16b, {h:v}.16b, #8",
                    "pmull {t0:v}.1q, {acc:v}.1d, {h:v}.1d",
                    "pmull2 {t1:v}.1q, {acc:v}.2d, {h:v}.2d",
                    "pmull {t2:v}.1q, {acc:v}.1d, {hs:v}.1d",
                    "pmull2 {t3:v}.1q, {acc:v}.2d, {hs:v}.2d",
                    "eor {even:v}.16b, {even:v}.16b, {odd:v}.16b",
                    "eor {low:v}.16b, {low:v}.16b, {t0:v}.16b",
                    "eor {high:v}.16b, {high:v}.16b, {t1:v}.16b",
                    "eor {t2:v}.16b, {t2:v}.16b, {t3:v}.16b",
                    "eor {even:v}.16b, {even:v}.16b, {t2:v}.16b",
                    "pmull {t0:v}.1q, {low:v}.1d, {p1:v}.1d",
                    "ext {t1:v}.16b, {zero:v}.16b, {even:v}.16b, #8",
                    "ext {t2:v}.16b, {even:v}.16b, {zero:v}.16b, #8",
                    "eor {low:v}.16b, {low:v}.16b, {t1:v}.16b",
                    "eor {high:v}.16b, {high:v}.16b, {t2:v}.16b",
                    "ext {t0:v}.16b, {t0:v}.16b, {t0:v}.16b, #8",
                    "eor {low:v}.16b, {low:v}.16b, {t0:v}.16b",
                    "pmull2 {t1:v}.1q, {low:v}.2d, {p1:v}.2d",
                    "eor {high:v}.16b, {high:v}.16b, {low:v}.16b",
                    "eor {acc:v}.16b, {high:v}.16b, {t1:v}.16b",
                    acc = inout(vreg) self.acc,
                    h = in(vreg) h,
                    p1 = in(vreg) p1,
                    zero = in(vreg) zero,
                    low = inout(vreg) self.low => _,
                    high = inout(vreg) self.high => _,
                    even = inout(vreg) self.middle[0] => _,
                    odd = in(vreg) self.middle[1],
                    hs = out(vreg) _,
                    t0 = out(vreg) _,
                    t1 = out(vreg) _,
                    t2 = out(vreg) _,
                    t3 = out(vreg) _,
                    options(pure, nomem, nostack, preserves_flags),
                );
            }
            (self.low, self.high, self.middle, self.at) = (zero, zero, [zero; 2], 0);
        }
    }

    /// The four half products of `a` and `b`: A0·B0, A1·B1, A0·B1 and A1·B0, the last two against `b` with its halves swapped by `ext`, as the five vector instructions written here.
    #[inline]
    #[target_feature(enable = "neon,aes")]
    fn products(a: uint8x16_t, b: uint8x16_t) -> [uint8x16_t; 4] {
        let (low, high, cross, other): (uint8x16_t, uint8x16_t, uint8x16_t, uint8x16_t);
        // SAFETY: the instructions read and write only the named registers.
        unsafe {
            std::arch::asm!(
                "ext {swapped:v}.16b, {b:v}.16b, {b:v}.16b, #8",
                "pmull {low:v}.1q, {a:v}.1d, {b:v}.1d",
                "pmull2 {high:v}.1q, {a:v}.2d, {b:v}.2d",
                "pmull {cross:v}.1q, {a:v}.1d, {swapped:v}.1d",
                "pmull2 {other:v}.1q, {a:v}.2d, {swapped:v}.2d",
                a = in(vreg) a,
                b = in(vreg) b,
                swapped = out(vreg) _,
                low = out(vreg) low,
                high = out(vreg) high,
                cross = out(vreg) cross,
                other = out(vreg) other,
                options(pure, nomem, nostack, preserves_flags),
            );
        }
        [low, high, cross, other]
    }

    /// `bytes` loaded as one block.
    #[inline]
    #[target_feature(enable = "neon")]
    fn block(bytes: &[u8; BLOCK]) -> uint8x16_t {
        // SAFETY: the load reads the 16 bytes of `bytes`.
        unsafe { vld1q_u8(bytes.as_ptr()) }
    }
}
