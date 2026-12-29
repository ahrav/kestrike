//! SHA-256 as FIPS 180-4 defines it, of a slice by [`hex`] and of a stream by [`Digested`].

use std::io::{self, Read};

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

pub(crate) struct Sha256 {
    state: [u32; 8],
    held: [u8; 64],
    bytes: u64,
}

impl Sha256 {
    pub(crate) fn new() -> Self {
        Self {
            state: INITIAL,
            held: [0; 64],
            bytes: 0,
        }
    }

    pub(crate) fn update(&mut self, mut input: &[u8]) {
        let filled = (self.bytes % 64) as usize;
        self.bytes = self.bytes.wrapping_add(input.len() as u64);
        if filled > 0 {
            let taken = input.len().min(64 - filled);
            self.held[filled..filled + taken].copy_from_slice(&input[..taken]);
            input = &input[taken..];
            if filled + taken < 64 {
                return;
            }
            compress(&mut self.state, &self.held);
        }
        let (blocks, rest) = input.as_chunks::<64>();
        for block in blocks {
            compress(&mut self.state, block);
        }
        self.held[..rest.len()].copy_from_slice(rest);
    }

    /// `hex` returns the digest of every byte taken as 64 lowercase hexadecimal digits.
    pub(crate) fn hex(mut self) -> String {
        let filled = (self.bytes % 64) as usize;
        let mut tail = [0u8; 128];
        tail[..filled].copy_from_slice(&self.held[..filled]);
        tail[filled] = 0x80;
        let padded = if filled < 56 { 64 } else { 128 };
        tail[padded - 8..padded].copy_from_slice(&self.bytes.wrapping_mul(8).to_be_bytes());
        for block in tail[..padded].as_chunks::<64>().0 {
            compress(&mut self.state, block);
        }
        let words = self.state.iter();
        words.map(|word| format!("{word:08x}")).collect()
    }
}

pub(crate) fn hex(input: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(input);
    digest.hex()
}

/// `Digested` takes the digest of the bytes that are read through it.
pub(crate) struct Digested<R> {
    source: R,
    digest: Sha256,
}

impl<R> Digested<R> {
    pub(crate) fn new(source: R) -> Self {
        let digest = Sha256::new();
        Self { source, digest }
    }

    pub(crate) fn hex(self) -> String {
        self.digest.hex()
    }
}

impl<R: Read> Digested<R> {
    pub(crate) fn drained(mut self) -> io::Result<String> {
        io::copy(&mut self, &mut io::sink())?;
        Ok(self.hex())
    }
}

impl<R: Read> Read for Digested<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(into)?;
        self.digest.update(&into[..read]);
        Ok(read)
    }
}

fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for t in 16..64 {
        let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
        let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
        w[t] = w[t - 16]
            .wrapping_add(s0)
            .wrapping_add(w[t - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (constant, word) in K.iter().zip(w) {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choice = (e & f) ^ (!e & g);
        let first = h
            .wrapping_add(s1)
            .wrapping_add(choice)
            .wrapping_add(*constant)
            .wrapping_add(word);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let second = s0.wrapping_add(majority);
        (h, g, f, e) = (g, f, e, d.wrapping_add(first));
        (d, c, b, a) = (c, b, a, first.wrapping_add(second));
    }
    for (word, added) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *word = word.wrapping_add(added);
    }
}
