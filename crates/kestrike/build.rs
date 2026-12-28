//! Records the compiler that built the crate, so the hashing audit test can
//! name the toolchain whose `RandomState` it certified, and sets
//! `cfg(kestrike_asan)` for a build under address sanitizer, whose
//! tests then include the capture-cell lifetime control that needs its
//! reports, and `cfg(kestrike_tsan)` for a build under thread sanitizer,
//! whose tests then include the gate's planted race that needs its reports.
//!
//! The script also checks each profile the compiler flags name with
//! `-C profile-use`: its bytes are those of the committed profile,
//! `profile/aarch64.profdata`, and the compiler is the one the record
//! `profile/aarch64.json` states, or the build ends here. A profile names
//! functions by the compiler's symbol names, which hold the crate's hash, and
//! the compiler passes over a profile that names none of its functions without
//! a word. Under the two conditions the committed profile's names are the
//! build's. A build whose flags name no profile passes the check untouched. A
//! trial of another profile names itself in [`TRIAL`]: the build then goes on
//! and states the trial, the profile and both digests in one warning.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "rustc version unavailable".to_owned());
    println!("cargo::rustc-env=KESTRIKE_RUSTC_VERSION={version}");
    guard_profile(&version);
    println!("cargo::rerun-if-env-changed=RUSTC");
    println!("cargo::rustc-check-cfg=cfg(kestrike_asan)");
    println!("cargo::rustc-check-cfg=cfg(kestrike_tsan)");
    let sanitizers = std::env::var("CARGO_CFG_SANITIZE").unwrap_or_default();
    for sanitizer in sanitizers.split(',') {
        match sanitizer {
            "address" => println!("cargo::rustc-cfg=kestrike_asan"),
            "thread" => println!("cargo::rustc-cfg=kestrike_tsan"),
            _ => {}
        }
    }
}

/// A trial's name is 1 to 64 ASCII letters, digits, `-`, `_` or `.`.
const TRIAL: &str = "KESTRIKE_PROFILE_TRIAL";

/// `guard_profile` reads the flags Cargo hands the build script in `CARGO_ENCODED_RUSTFLAGS` and ends
/// the process with status 1 and one sentence on standard error where they name a profile by a
/// relative path, one it cannot read, one whose bytes differ from the committed profile's, or, with
/// the committed bytes, where `compiler`, the line of `rustc --version`, differs from the record's.
/// Under a valid [`TRIAL`] the last two conditions give one `cargo::warning` in place of the refusal.
fn guard_profile(compiler: &str) {
    println!("cargo::rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");
    println!("cargo::rerun-if-env-changed={TRIAL}");
    let flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let named = profiles(&flags);
    if named.is_empty() {
        return;
    }
    let directory = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo names the package's directory"),
    )
    .join("profile");
    let committed = directory.join("aarch64.profdata");
    let record = directory.join("aarch64.json");
    let trial = std::env::var(TRIAL).ok().filter(|name| !name.is_empty());
    if let Some(name) = &trial {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
        if name.len() > 64 || !name.bytes().all(plain) {
            refuse(&format!(
                "{TRIAL} names no trial: a name is 1 to 64 ASCII letters, digits, '-', '_' or '.'"
            ));
        }
    }
    let expected = read(&committed);
    let stated = stated_compiler(&record);
    for path in named {
        if !path.is_absolute() || path.to_string_lossy().chars().any(char::is_control) {
            refuse(&format!(
                "the flags name the profile {path:?}, which is no absolute path free of control \
                 characters; the compiler and this script would read a relative one from two directories"
            ));
        }
        println!("cargo::rerun-if-changed={}", path.display());
        let bytes = read(&path);
        let differs = match (bytes == expected, compiler == stated) {
            (false, _) => format!(
                "the profile {path:?} (sha256 {}) in place of the committed profile {committed:?} \
                 (sha256 {})",
                sha256(&bytes),
                sha256(&expected)
            ),
            (true, false) => format!(
                "the committed profile {committed:?} (sha256 {}), recorded under {stated:?}, under \
                 the compiler {compiler:?}, whose crate hashes the profile's names do not hold",
                sha256(&expected)
            ),
            (true, true) => continue,
        };
        match &trial {
            Some(name) => println!(
                "cargo::warning=kestrike profile guard: trial {name}: the build reads {differs}"
            ),
            None => refuse(&format!(
                "the flags give the build {differs}; scripts/release-build.sh builds a release \
                 with the committed profile, and a trial names itself in {TRIAL}"
            )),
        }
    }
}

/// `profiles` returns each path the flags give `-C profile-use`, as one word or as two.
fn profiles(flags: &str) -> Vec<PathBuf> {
    let words: Vec<&str> = flags.split('\x1f').collect();
    let mut named = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let option = match word.strip_prefix("-C") {
            Some("") => words.get(at + 1).copied().unwrap_or_default(),
            Some(option) => option,
            None => continue,
        };
        if let Some(path) = option.strip_prefix("profile-use=") {
            named.push(PathBuf::from(path));
        }
    }
    named
}

fn refuse(sentence: &str) -> ! {
    eprintln!("kestrike profile guard: {sentence}");
    std::process::exit(1);
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path)
        .unwrap_or_else(|error| refuse(&format!("the profile {path:?} cannot be read: {error}")))
}

/// `stated_compiler` returns the value of the record's one line `"compiler": "VALUE",`, as the tool
/// that writes the record lays it out, and refuses a record that holds no such line or several.
fn stated_compiler(record: &Path) -> String {
    let text = std::fs::read_to_string(record)
        .unwrap_or_else(|error| refuse(&format!("the record {record:?} cannot be read: {error}")));
    let mut stated = text.lines().filter_map(|line| {
        let value = line.trim().strip_prefix("\"compiler\": \"")?;
        value
            .strip_suffix("\",")
            .filter(|value| !value.contains(['"', '\\']))
    });
    match (stated.next(), stated.next()) {
        (Some(compiler), None) => compiler.to_owned(),
        _ => refuse(&format!(
            "the record {record:?} holds no single line \"compiler\": \"VALUE\","
        )),
    }
}

/// The first 32 bits of the fractional parts of the cube roots of the first 64 primes (FIPS 180-4,
/// section 4.2.2).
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

/// `sha256` returns the SHA-256 of `bytes` (FIPS 180-4) as 64 lowercase hexadecimal digits. The build
/// script has no dependency, so the digests of a refusal come from this function.
fn sha256(bytes: &[u8]) -> String {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bits = u64::try_from(bytes.len())
        .expect("a length fits 64 bits")
        .wrapping_mul(8);
    let mut message = bytes.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bits.to_be_bytes());
    for block in message.as_chunks::<64>().0 {
        let mut w = [0_u32; 64];
        for (word, four) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*four);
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
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[t])
                .wrapping_add(w[t]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (word, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *word = word.wrapping_add(add);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}
