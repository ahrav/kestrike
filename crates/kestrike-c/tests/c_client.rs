//! The values that the C programs of `native` state again stand in their
//! Rust sources as the lines the C lines follow.
//!
//! The crate's two C programs, the service of the hosted client's exercise
//! and its reload host, read the words of `kestrike-client serve` through
//! `native/c_words.h` and build the record that program builds. The
//! members of the record that no word gives are constants of the hosted
//! client's program, private to the cache crate, so the header states each
//! again. The case reads both texts and needs no compiler.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

#[expect(
    dead_code,
    reason = "the case reads sources alone, so the helper's build of the library and its runs of a program stay unused"
)]
mod shipped;

/// The values the programs state again in C, one a line: the Rust source
/// that declares the value, below the cache crate's `src`, its declaration
/// there, the C source below this crate's `native`, and the line of it
/// that follows the declaration, with ` :: ` between the four. The
/// pairing is the table's own: a case reads text and evaluates no
/// expression of either language. The rows: the members of the record that
/// the hosted client's program writes from constants of its own, and the
/// key file's bound.
const STATED: &str = "\
native/hosted.rs :: const WINDOW: u32 = 4; :: c_words.h :: #define WINDOW 4
native/hosted.rs :: const UPLOAD_RETRY_US: u64 = FetchConfig::DEFAULT_RETRY_US; :: c_words.h :: #define UPLOAD_RETRY_US KESTRIKE_FETCH_RETRY_US_DEFAULT
native/hosted.rs :: const UPLOAD_ATTEMPTS: u32 = 20; :: c_words.h :: #define UPLOAD_ATTEMPTS 20
native/hosted.rs :: const BOOTSTRAP_RETRY_US: u64 = 5_000; :: c_words.h :: #define BOOTSTRAP_RETRY_US 5000
net/session.rs :: pub const CONFIRM_REPEATS: u32 = 2; :: c_words.h :: #define CONFIRM_REPEATS 2
native/hosted.rs :: const BOOTSTRAP_ATTEMPTS: u32 = CONFIRM_REPEATS + 2; :: c_words.h :: #define BOOTSTRAP_ATTEMPTS (CONFIRM_REPEATS + 2)
native/hosted.rs :: const BACKOFF_CEILING_US: u64 = 4 * (BOOTSTRAP_ATTEMPTS as u64 + 1) * BOOTSTRAP_RETRY_US; :: c_words.h :: #define BACKOFF_CEILING_US (4 * (BOOTSTRAP_ATTEMPTS + 1) * BOOTSTRAP_RETRY_US)
native/hosted.rs :: const SILENCE_FLOOR_US: u64 = UPLOAD_RETRY_US; :: c_words.h :: #define SILENCE_FLOOR_US UPLOAD_RETRY_US
net/driver/mod.rs :: pub(crate) const INVALIDATED_INBOX: u32 = 64; :: c_words.h :: #define INVALIDATED_INBOX 64
host/keys.rs :: pub const EPOCH: u32 = 1; :: c_words.h :: #define EPOCH 1
host/config.rs :: pub const FILE_BYTES: u64 = 64 << 10; :: c_words.h :: #define FILE_BYTES (64 << 10)
native/hosted/words.rs :: pub(crate) const ENTRIES: u32 = 8; :: c_words.h :: #define ENTRIES 8
native/hosted/words.rs :: pub(crate) const METADATA: u32 = 48; :: c_words.h :: #define METADATA 48
native/hosted/words.rs :: pub(crate) const BODY_CAP: u32 = 1 << 18; :: c_words.h :: #define BODY_CAP (1 << 18)
";

/// The cases stand in a module of their own, so the test inventory names
/// them as cases the target must hold.
mod program {
    use std::fs;
    use std::path::PathBuf;

    use super::{STATED, shipped};

    /// Each value of [`STATED`] stands once in its Rust source, as the
    /// whole line the table states, and once in its C source, as the whole
    /// line that follows it: a declaration that changes fails here until
    /// the C line and the table move with it.
    #[test]
    fn each_value_the_programs_state_again_stands_once_in_its_rust_source_and_once_in_c() {
        let stands = |path: PathBuf, line: &str| {
            let text = fs::read_to_string(&path);
            let text = text.unwrap_or_else(|error| panic!("{path:?}: {error}"));
            text.lines().filter(|held| held.trim() == line).count()
        };
        for row in STATED.lines() {
            let parts: Vec<&str> = row.split(" :: ").collect();
            let [rust, declared, c, follows] = parts[..] else {
                panic!("`{row}` holds no four parts");
            };
            let declaring = shipped::crate_dir().join("../kestrike/src").join(rust);
            assert_eq!(stands(declaring, declared), 1, "`{declared}` in {rust}");
            let stating = shipped::crate_dir().join("native").join(c);
            assert_eq!(stands(stating, follows), 1, "`{follows}` in {c}");
        }
    }
}
