//! A recovery over an edited checkpoint slot or edited journal blocks refuses, or installs entries of the stored image alone, no input panics, and what a decoder accepts encodes back to what it was read from.
//!
//! The target hands each input to `judge_recovery`, whose module in `kestrike::storage` states the properties, and requires agreement. An input is an image: a slot of 12,288 bytes or two journal blocks of 8,192 bytes, judged beside the stored generation of its length that differs from it in the fewest units. An input of another length is refused with no load. The slot decode and the block decode are both reached from here, each by the images of its length.
//!
//! Run from `crates/kestrike` with `cargo +nightly fuzz run recovery <an empty scratch directory> src/storage/recovery/fixtures -- -max_total_time=600`. The first directory takes the inputs the run adds. The second holds the seeds, the stored generations and one root block of 4,096 bytes, which no generation's length admits; the run reads them and writes none, and no corpus is committed. On aarch64, cargo-fuzz sets `RUSTFLAGS` for its build in place of the flags of `.cargo/config.toml` and appends the caller's value, so the command runs as `env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="-C target-feature=+lse" cargo +nightly fuzz run recovery ...`, since a set `CARGO_ENCODED_RUSTFLAGS` would replace both. No lane builds or runs this target.

#![no_main]

use kestrike::storage::{RecoveryVerdict, judge_recovery};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|image: &[u8]| {
    let verdict = judge_recovery(image);
    assert!(
        matches!(verdict, RecoveryVerdict::Agree { .. }),
        "a recovery over the edited image fails its property: {verdict:?}"
    );
});
