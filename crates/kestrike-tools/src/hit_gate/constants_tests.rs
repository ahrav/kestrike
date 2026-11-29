//! Each constant against the script's value and each pattern against the script's match, both recorded
//! at the base under Python 3.9.25 (`python3 -I`); a pattern's row holds the text and its groups.

use super::*;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

#[test]
fn each_constant_holds_the_scripts_value() {
    assert_eq!(MANIFEST, "scripts/hardware-profiles.json");
    assert_eq!(OBLIGATIONS, "verification/obligations.json");
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("hit-gate")));
    assert_eq!(*ENVELOPE, Value::Object(envelope));
    assert_eq!(PHASES, ["idle", "publish", "takeover", "scan"]);
    assert_eq!(NOMINAL, "request-weighted");
    assert_eq!(
        QUANTILES,
        [
            ("p50", (1, 2)),
            ("p90", (9, 10)),
            ("p99", (99, 100)),
            ("p999", (999, 1000))
        ]
    );
    assert_eq!(GATED, ["p90", "p99"]);
    let mut keys = QUALIFICATION_KEYS;
    keys.sort_unstable();
    #[rustfmt::skip]
    assert_eq!(keys, ["build_environment", "cell", "interface", "min_hits", "offered_rate", "pacing", "phases",
        "preservation", "profile", "protocol", "recovery", "workloads"]);
    assert_eq!(
        PROTOCOL_COUNTS,
        [
            "null_blocks",
            "blocks",
            "repeats",
            "requests",
            "max_lag_us",
            "position_hits"
        ]
    );
    assert_eq!(PROTOCOL_KEYS[..6], PROTOCOL_COUNTS);
    let mut keys = PROTOCOL_KEYS;
    keys.sort_unstable();
    #[rustfmt::skip]
    assert_eq!(keys, ["band_coverage", "blocks", "max_lag_us", "max_non_hits", "null_blocks", "position_hits",
        "repeats", "requests", "tolerance_ms"]);
    assert_eq!(STRATA, ["hit", "miss", "refused", "error"]);
    let mut keys = HEADER_KEYS;
    keys.sort_unstable();
    #[rustfmt::skip]
    assert_eq!(keys, ["previous", "rate", "records", "requests", "seed", "slots", "source", "started_unix_ms",
        "weights", "workload"]);
    assert_eq!(
        RUN_FIELDS,
        [
            "campaign", "workload", "phase", "permille", "block", "slot", "repeat"
        ]
    );
    assert_eq!(
        [INTENDED, ATTEMPTED, ADMITTED, END, RECORD, STRATUM, SOURCE],
        [0, 1, 2, 3, 4, 5, 6]
    );
    assert_eq!(U64.to_string(), "18446744073709551616");
    assert_eq!(GAMMA, 0x9e37_79b9_7f4a_7c15);
    assert_eq!(READ_LIMIT, 1_073_741_824);
    assert_eq!(MAX_REQUESTS, 4_194_304);
    assert_eq!(MAX_RUNS, 4096);
    assert_eq!(MAX_CELL_SAMPLES, 33_554_432);
    assert_eq!(SERVE_MARGIN_S, 120);
    assert_eq!(OPT_LEVEL, "CARGO_PROFILE_DEV_OPT_LEVEL");
}

const HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A digit of the samples line is a code point of category `Nd` of any script: `٣` (U+0663) and `𝟎`
/// (U+1D7CE) match and `²` (U+00B2) does not. The whole text must match, so a newline, a leading space or
/// a digest of 63 or 65 digits gives none, and a lone surrogate stops a run of digits.
#[test]
fn the_samples_pattern_matches_the_whole_line_and_gives_its_groups() {
    let line = |count: &str, hits: &str, digest: &str| {
        Text::from(format!("samples {count} hits {hits} sha256 {digest}"))
    };
    let groups =
        |count: &str, hits: &str| Some([Text::from(count), Text::from(hits), Text::from(HEX)]);
    assert_eq!(SAMPLES.fullmatch(&line("10", "5", HEX)), groups("10", "5"));
    assert_eq!(
        SAMPLES.fullmatch(&line("\u{663}", "\u{661}\u{662}", HEX)),
        groups("\u{663}", "\u{661}\u{662}")
    );
    assert_eq!(SAMPLES.fullmatch(&line("0", "0", HEX)), groups("0", "0"));
    assert_eq!(
        SAMPLES.fullmatch(&line("\u{1d7ce}", "5", HEX)),
        groups("\u{1d7ce}", "5")
    );
    assert_eq!(
        SAMPLES.fullmatch(&line("1\u{661}", "5", HEX)),
        groups("1\u{661}", "5")
    );
    // U+16AC0 is a digit of category Nd from Unicode 14.0 on. Python 3.9.25, under Unicode 13.0, finds
    // no match for this line; the library's digits follow its Unicode 16.0 tables.
    assert_eq!(
        SAMPLES.fullmatch(&line("\u{16ac0}", "5", HEX)),
        groups("\u{16ac0}", "5")
    );
    let upper = HEX.to_uppercase();
    let none = [
        line("\u{b2}", "5", HEX),
        line("10", "5", &upper),
        line("10", "5", &HEX[1..]),
        line("10", "5", &format!("{HEX}\n")),
        Text::from(format!(" samples 10 hits 5 sha256 {HEX}")),
        line("", "5", HEX),
        line("10", "5", &format!("{HEX}0")),
    ];
    for text in &none {
        assert_eq!(SAMPLES.fullmatch(text), None, "{}", text.repr());
    }
    let mut spliced = Text::from("samples 1");
    spliced
        .push_code_point(0xd800)
        .expect("a surrogate is a code point");
    spliced.push_str(&format!(" hits 5 sha256 {HEX}"));
    assert_eq!(SAMPLES.fullmatch(&spliced), None, "{}", spliced.repr());
}

#[test]
fn the_digest_pattern_matches_64_lowercase_hexadecimal_digits() {
    assert!(DIGEST.fullmatch(&Text::from(HEX)));
    let upper = HEX.to_uppercase();
    for refused in [
        upper.as_str(),
        &HEX[1..],
        &format!("{HEX}0"),
        &format!("{HEX}\n"),
        &"g".repeat(64),
        "",
    ] {
        assert!(!DIGEST.fullmatch(&Text::from(refused)), "{refused:?}");
    }
}
