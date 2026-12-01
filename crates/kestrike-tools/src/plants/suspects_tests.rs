//! For class `panic` and a key starting with `panic: `, `test_source_panic` recognizes `tests` and
//! `*_tests` directories anywhere in the path, checkout ancestors included, and the file names `tests.rs`
//! and `*_tests.rs`.

use super::test_source_panic;

const ROWS: &[(&str, &str, bool)] = &[
    (
        "panic",
        "panic: crates/kestrike-tools/tests/plant_runner/fixture.rs:10:5",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike-tools/src/plant_runner/fixture.rs:10:5",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history_tests/fleet/cycles.rs:1631:9",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/takeover_history/fleet/cycles.rs:1631:9",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/tests.rs:12:3",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/sim/unwind.rs:12:3",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put.rs:130:39",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/storage/owner_fixture.rs:482:10",
        false,
    ),
    (
        "panic",
        "panic: /home/tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    (
        "panic",
        "panic: /srv/a_tests/checkout/crates/kestrike/src/net/put.rs:130:39",
        true,
    ),
    ("panic", "panic: crates/kestrike/src/contests.rs:1:1", false),
    (
        "panic",
        "panic: crates/kestrike/src/contests/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/testsuite/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests_of/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/net/put_tests.rs.bak:1:1",
        false,
    ),
    ("panic", "panic: tests/put.rs:1:1", true),
    ("panic", "panic: a_tests/put.rs:1:1", true),
    ("panic", "panic: tests.rs:1:1", true),
    ("panic", "panic: put_tests.rs:1:1", true),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests_data/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/tests.rs/put.rs:1:1",
        false,
    ),
    (
        "panic",
        "panic: crates/kestrike/src/put_tests.rs/put.rs:1:1",
        false,
    ),
    ("panic", "panic: an unknown location", false),
    ("panic", "panic: h", false),
    ("panic", "panic: ", false),
    ("panic", "panic: crates/kestrike/src/net/", false),
    ("panic", "panic: crates/kestrike-tools/", false),
    ("panic", "panic: crates/kestrike-tools/te", false),
    ("panic", "panic: crates/kestrike-tools/tests", false),
    ("panic", "panic: crates/kestrike-tools/tests/", true),
    ("panic", "panic: crates/kestrike/src/net/put_tests.rs", true),
    ("panic", "panic: crates/kestrike/src/net/put_te", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests", false),
    ("panic", "panic: crates/kestrike/src/net/put_tests.r", false),
    ("panic", "other", false),
    (
        "panic",
        "violation: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "panic: crates/kestrike/src/net/put_tests.rs:130:39",
        false,
    ),
    (
        "violation",
        "violation: crates/kestrike-tools/tests/plants.rs",
        false,
    ),
    ("violation", "violation: reads stale bytes", false),
];

#[test]
fn each_key_reads_its_source() {
    for &(class, key, test_source) in ROWS {
        assert_eq!(
            test_source_panic(class.as_bytes(), key.as_bytes()),
            test_source,
            "{class} {key}"
        );
    }
}
