//! The reference tag implements the MAC input layouts from `net/frame.rs` and the tag definition from `net/auth.rs` with independent offsets, constants, SHA-256, HMAC and POLYVAL.
//!
//! [`tag`] returns the leftmost 16 bytes of HMAC-SHA256 (RFC 2104) over [`mac_input`] using `key`. [`sha256`] implements FIPS 180-4 §§4.1.2, 4.2.2, 5.1.1, 5.3.3 and 6.2.2. [`polyval`] implements RFC 8452 §3 using GHASH multiplication (NIST SP 800-38D, algorithm 1).

/// `direction` is 1 for client-to-owner frames and 2 for owner-to-client frames.
///
/// # Panics
///
/// - If `header` holds fewer than 176 bytes.
pub fn mac_input(endpoint: u32, direction: u8, header: &[u8], covered: &[u8]) -> Vec<u8> {
    let mut input = Vec::new();
    input.extend_from_slice(&endpoint.to_be_bytes());
    input.push(direction);
    input.extend_from_slice(&header[168..176]);
    input.extend_from_slice(&[0, 0, 0]);
    input.extend_from_slice(&header[..112]);
    let digested = header[10] == 7 || header[10] == 16;
    if digested && covered.len() == 16 {
        input.extend_from_slice(&header[128..160]);
        input.extend_from_slice(covered);
        input.extend_from_slice(&header[164..168]);
    } else if !digested && covered.is_empty() {
        input.extend_from_slice(&header[112..160]);
        input.extend_from_slice(&header[164..168]);
    } else {
        input.extend_from_slice(&header[112..176]);
        input.extend_from_slice(covered);
    }
    input
}

pub fn tag(key: &[u8], endpoint: u32, direction: u8, header: &[u8], covered: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let input = mac_input(endpoint, direction, header, covered);
    out.copy_from_slice(&hmac_sha256(key, &input)[..16]);
    out
}

/// Derives a session's data key: the owner-to-client tag, with an empty covered body, of a 176-byte block holding the label `IMGNET01DATA KEY`, the owner boot nonce, the client boot nonce and zeros.
pub fn data_key(key: &[u8], endpoint: u32, owner: [u8; 16], client: [u8; 16]) -> [u8; 16] {
    let mut block = [0u8; 176];
    block[..16].copy_from_slice(b"IMGNET01DATA KEY");
    block[16..32].copy_from_slice(&owner);
    block[32..48].copy_from_slice(&client);
    tag(key, endpoint, 2, &block, &[])
}

pub fn data_tag(key: &[u8], endpoint: u32, header: &[u8], body: &[u8]) -> [u8; 16] {
    let mut owner = [0u8; 16];
    owner.copy_from_slice(&header[24..40]);
    let mut client = [0u8; 16];
    client.copy_from_slice(&header[40..56]);
    let digest = polyval(data_key(key, endpoint, owner, client), body);
    tag(key, endpoint, 2, header, &digest)
}

/// The client-to-owner tag covers header fields and the POLYVAL digest of `body`. The boot nonces in `header` identify the session data key for POLYVAL.
pub fn put_data_tag(key: &[u8], endpoint: u32, header: &[u8], body: &[u8]) -> [u8; 16] {
    let mut owner = [0u8; 16];
    owner.copy_from_slice(&header[24..40]);
    let mut client = [0u8; 16];
    client.copy_from_slice(&header[40..56]);
    let digest = polyval(data_key(key, endpoint, owner, client), body);
    tag(key, endpoint, 1, header, &digest)
}

/// The header tag's MAC input is 116 bytes.
///
/// # Panics
///
/// - If `header` holds fewer than 192 bytes.
pub fn header_tag_input(endpoint: u32, direction: u8, header: &[u8]) -> Vec<u8> {
    let mut input = Vec::new();
    input.extend_from_slice(&endpoint.to_be_bytes());
    input.push(direction);
    input.extend_from_slice(&header[168..176]);
    input.extend_from_slice(&[0x48, 0, 0]);
    input.extend_from_slice(&header[8..72]);
    input.extend_from_slice(&header[88..96]);
    input.extend_from_slice(&header[104..112]);
    input.extend_from_slice(&header[164..168]);
    input.extend_from_slice(&header[176..192]);
    input
}

pub fn header_tag(key: &[u8], endpoint: u32, direction: u8, header: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    let input = header_tag_input(endpoint, direction, header);
    out.copy_from_slice(&hmac_sha256(key, &input)[..16]);
    out
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::new();
    let mut outer = Vec::new();
    for byte in block {
        inner.push(byte ^ 0x36);
        outer.push(byte ^ 0x5c);
    }
    inner.extend_from_slice(data);
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

fn parameters() -> ([u32; 64], [u32; 8]) {
    let mut constants = [0u32; 64];
    let mut state = [0u32; 8];
    let mut found = 0;
    let mut candidate = 2u128;
    while found < 64 {
        if (2..candidate).all(|divisor| !candidate.is_multiple_of(divisor)) {
            if found < 8 {
                state[found] = fraction(candidate, 2);
            }
            constants[found] = fraction(candidate, 3);
            found += 1;
        }
        candidate += 1;
    }
    (constants, state)
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    static PARAMETERS: std::sync::OnceLock<([u32; 64], [u32; 8])> = std::sync::OnceLock::new();
    let (constants, mut state) = *PARAMETERS.get_or_init(parameters);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 64];
        for t in 0..16 {
            w[t] = u32::from_be_bytes([
                block[4 * t],
                block[4 * t + 1],
                block[4 * t + 2],
                block[4 * t + 3],
            ]);
        }
        for t in 16..64 {
            let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
            let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
            w[t] = w[t - 16]
                .wrapping_add(s0)
                .wrapping_add(w[t - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for t in 0..64 {
            let big1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(big1)
                .wrapping_add(choose)
                .wrapping_add(constants[t])
                .wrapping_add(w[t]);
            let big0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = big0.wrapping_add(majority);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }
    let mut digest = [0u8; 32];
    for (at, word) in state.iter().enumerate() {
        digest[4 * at..4 * at + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// `fraction` returns the first 32 fractional bits of the `degree`th root of `prime`. FIPS 180-4 uses square roots for the initial state (§5.3.3) and cube roots for round constants (§4.2.2).
fn fraction(prime: u128, degree: u32) -> u32 {
    let target = prime << (32 * degree);
    let (mut low, mut high) = (0u128, 1u128 << 40);
    while high - low > 1 {
        let middle = (low + high) / 2;
        if middle.pow(degree) <= target {
            low = middle;
        } else {
            high = middle;
        }
    }
    low as u32
}

pub fn polyval(key: [u8; 16], data: &[u8]) -> [u8; 16] {
    let reversed = |mut block: [u8; 16]| {
        block.reverse();
        u128::from_be_bytes(block)
    };
    let by_x = |v: u128| (v >> 1) ^ if v & 1 == 1 { 0xE1 << 120 } else { 0 };
    let h = by_x(reversed(key));
    let mut sum = 0u128;
    for chunk in data.chunks(16) {
        let mut block = [0u8; 16];
        block[..chunk.len()].copy_from_slice(chunk);
        let x = sum ^ reversed(block);
        let (mut product, mut v) = (0u128, h);
        for bit in 0..128 {
            if x >> (127 - bit) & 1 == 1 {
                product ^= v;
            }
            v = by_x(v);
        }
        sum = product;
    }
    let mut out = sum.to_be_bytes();
    out.reverse();
    out
}
