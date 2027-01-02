use std::num::NonZeroU8;
use std::time::Duration;

use super::super::release_tests::ran_pair as pair;
use super::super::{BoundConfig, SMOKE_BOUND, SoakConfig, SoakFailure};
use super::{RecordedHost, concluded_line, json_string, run_line};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::storage::AttachShape;

const CONFIG: SoakConfig = SoakConfig {
    seed: 7,
    keys: NonZeroU8::new(32).unwrap(),
    body_cap: 200_000,
    capacity: 12,
    pressure: 4,
    cut_every: 64,
    patience: Duration::from_secs(30),
};
const SERIAL: &str = "vol0123456789abcdef0";
const SESSION: u64 = 4_294_967_298;

fn binding(serial: &str) -> NvmeBinding {
    NvmeBinding {
        volume: "vol-0123456789abcdef0".to_owned(),
        bdf: "0000:00:1f.0".to_owned(),
        nsid: 1,
        sector_size: 4096,
        capacity: 1 << 30,
        original_driver: "nvme".to_owned(),
        original_override: None,
        kind: DeviceKind::Ebs,
        serial: serial.to_owned(),
        pci: (0x1d0f, 0x8061),
    }
}

fn host() -> RecordedHost {
    RecordedHost {
        instance: "i-0123456789abcdef0".to_owned(),
        boot: "8d3c1b2a-0000-4000-8000-000000000001".to_owned(),
        mark: None,
    }
}

type Row = (SoakConfig, BoundConfig, RecordedHost, NvmeBinding, u64);

fn bound(seconds: u64) -> BoundConfig {
    BoundConfig {
        run: Duration::from_secs(seconds),
        ..SMOKE_BOUND
    }
}

fn written_under((config, bound, host, nvme, session): &Row, shape: &AttachShape) -> String {
    run_line(
        config,
        bound,
        (host, Some(1_798_210_000)),
        nvme,
        Reach::Shared,
        *session,
        shape,
    )
}

fn written(row: &Row) -> String {
    written_under(row, &AttachShape::EBS)
}

const AHEAD_OF_THE_ATTACH: &str = "{\"envelope\": {\"version\": 1, \"section\": \"soak\"}, \"soak\": {\"run\": {\"seed\": 7, \"seconds\": 90, \"keys\": 32, \"body_cap\": 200000, \"capacity\": 12, \"pressure\": 4, \"cut_every\": 64, \"patience_ms\": 30000}, \"device\": {\"kind\": \"ebs\", \"volume\": \"vol-0123456789abcdef0\", \"serial\": \"vol0123456789abcdef0\", \"pci_address\": \"0000:00:1f.0\", \"reach\": \"Shared\", \"occupied_bytes\": 67108864, \"volume_bytes\": 1073741824}, \"host\": {\"instance\": \"i-0123456789abcdef0\", \"boot\": \"8d3c1b2a-0000-4000-8000-000000000001\", \"own_wall_clock_unix_seconds\": 1798210000}, \"tenure_session\": 4294967298";

#[test]
fn the_run_line_states_the_run_the_device_the_host_the_session_and_the_shape_of_the_attach() {
    let base: Row = (CONFIG, bound(90), host(), binding(SERIAL), SESSION);
    assert_eq!(
        written(&base),
        format!(
            "{AHEAD_OF_THE_ATTACH}, \"attach\": {{\"buffer_bytes\": 262144, \"table_depth\": 16, \"read_ahead\": 0}}}}}}"
        ),
        "a grant of 262,144 bytes or more"
    );
    let smaller = AttachShape::select(131_072, 8192).expect("a grant that holds the chunk");
    assert_eq!(
        written_under(&base, &smaller),
        format!(
            "{AHEAD_OF_THE_ATTACH}, \"attach\": {{\"buffer_bytes\": 131072, \"table_depth\": 24, \"read_ahead\": 1}}}}}}"
        ),
        "a grant of 131,072 bytes"
    );
}

#[test]
fn the_run_line_states_the_host_s_own_clock_at_the_start_and_null_where_it_read_none() {
    let base: Row = (CONFIG, bound(90), host(), binding(SERIAL), SESSION);
    let read = written(&base);
    assert!(
        read.contains("\"own_wall_clock_unix_seconds\": 1798210000}, \"tenure_session\""),
        "a clock that read a second states it: {read}"
    );
    let unread = run_line(
        &CONFIG,
        &bound(90),
        (&host(), None),
        &binding(SERIAL),
        Reach::Shared,
        SESSION,
        &AttachShape::EBS,
    );
    assert!(
        unread.contains("\"own_wall_clock_unix_seconds\": null}, \"tenure_session\""),
        "a clock that reads ahead of the epoch states no second: {unread}"
    );
}

#[test]
fn runs_that_differ_in_one_input_or_identity_write_two_run_lines() {
    let base: Row = (CONFIG, bound(90), host(), binding(SERIAL), SESSION);
    let other_seed = SoakConfig { seed: 8, ..CONFIG };
    let other_volume = NvmeBinding {
        volume: "vol-0fedcba9876543210".to_owned(),
        ..binding(SERIAL)
    };
    let other_boot = RecordedHost {
        boot: "8d3c1b2a-0000-4000-8000-000000000002".to_owned(),
        ..host()
    };
    let other_size = NvmeBinding {
        capacity: 2 << 30,
        ..binding(SERIAL)
    };
    let other_span = BoundConfig {
        raw_bytes: 128 << 20,
        ..bound(90)
    };
    let varied: [Row; 7] = [
        (other_seed, bound(90), host(), binding(SERIAL), SESSION),
        (CONFIG, bound(91), host(), binding(SERIAL), SESSION),
        (CONFIG, other_span, host(), binding(SERIAL), SESSION),
        (CONFIG, bound(90), host(), other_volume, SESSION),
        (CONFIG, bound(90), host(), other_size, SESSION),
        (CONFIG, bound(90), other_boot, binding(SERIAL), SESSION),
        (CONFIG, bound(90), host(), binding(SERIAL), SESSION + 1),
    ];
    for row in &varied {
        assert_ne!(written(row), written(&base), "{row:?}");
    }
}

#[test]
fn a_text_member_stands_as_one_json_string() {
    assert_eq!(json_string("plain-1"), "\"plain-1\"");
    assert_eq!(json_string("a\"b"), "\"a\\\"b\"");
    assert_eq!(json_string("a\\b"), "\"a\\\\b\"");
    assert_eq!(
        json_string("a\nb\u{7f}c\u{1}"),
        "\"a\\u000ab\\u007fc\\u0001\""
    );
    assert_eq!(json_string("é"), "\"é\"");
    let line = run_line(
        &CONFIG,
        &bound(1),
        (&host(), None),
        &binding("S\", \"volume\": \"vol-f"),
        Reach::Instance,
        1,
        &AttachShape::EBS,
    );
    assert!(
        line.contains("\"serial\": \"S\\\", \\\"volume\\\": \\\"vol-f\", \"pci_address\""),
        "{line}"
    );
    assert_eq!(
        line.matches("\"volume\": ").count(),
        1,
        "the serial's text adds no member: {line}"
    );
    assert!(line.contains("\"reach\": \"Instance\""), "{line}");
}

/// The widest first write, worked by hand. No run reaches it: timing inputs of 20 digits pass their sum's bound.
///
/// The inputs' line, 2,293 bytes: its head 93 with a revision of 70; ten numbers, their names 188, and for each 32 of
/// form and 20 digits; the switch, its name 23 with 38 of form and value; two paths, their names 38, 2 between them,
/// and for each 32 of form, 512 of text, 96 of the cut's mark with its 4 digits and its digest of 64, and 19 of the
/// other mark; 3 behind them.
///
/// The run line, 727 bytes: 483 of form and of the shipped run's constants; 243 of values, which are seed 20, seconds
/// 20, kind 4, volume 21, serial 40 (20 quotes of 2), PCI address 12, reach 8, volume bytes 20, instance 19, boot 36,
/// clock 20, session 20 and read-ahead 3; its line feed.
#[test]
fn the_first_write_of_two_cut_paths_with_every_mark_and_the_widest_records_fits_the_room_of_its_open()
 {
    use super::super::inputs::{Given, InForce, tests::nowhere};
    const REVISION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef-dirty";
    crate::exact_child::run(
        "soak::run_lines::tests::the_first_write_of_two_cut_paths_with_every_mark_and_the_widest_records_fits_the_room_of_its_open",
        Duration::from_secs(60),
        || {
            nowhere();
            // 2 plain bytes and 170 line feeds of 3 are the 512 of text, out of 2 + 4,084 + 9 bytes.
            let path = format!("dd{}/mappings", "\n".repeat(4084));
            let widest = Given {
                value: u64::MAX,
                given: true,
            };
            let off = Given {
                value: false,
                given: false,
            };
            let inputs = InForce::soak(Some(REVISION), widest, widest, off, |name| match name {
                "KESTRIKE_MAPPINGS" | "KESTRIKE_SOAK_RECEIPT" => Some(path.clone().into()),
                _ => Some(u64::MAX.to_string().into()),
            });
            let config = SoakConfig {
                seed: u64::MAX,
                ..super::super::SMOKE
            };
            let nvme = NvmeBinding {
                capacity: u64::MAX,
                kind: DeviceKind::Nvme,
                ..binding(&"\"".repeat(20))
            };
            let shape = AttachShape {
                read_ahead: u8::MAX,
                ..AttachShape::EBS
            };
            let run = run_line(
                &config,
                &bound(u64::MAX),
                (&host(), Some(u64::MAX)),
                &nvme,
                Reach::Instance,
                u64::MAX,
                &shape,
            );
            let widths = (inputs.receipt_line().len(), run.len() + 1);
            assert!(widths.0 + widths.1 <= 4096, "{widths:?}");
            assert_eq!(widths, (2293, 727));
        },
    );
}

#[test]
fn the_concluded_line_states_a_pass_a_failure_by_its_kind_and_an_error_by_its_text() {
    const HEAD: &str = "{\"envelope\": {\"version\": 1, \"section\": \"soak\"}, \"soak\": {";
    assert_eq!(
        concluded_line(&Ok(None), None),
        format!("{HEAD}\"concluded\": \"passed\"}}}}")
    );
    assert_eq!(
        concluded_line(
            &Ok(Some(SoakFailure::Bytes {
                key: 2,
                generation: 9
            })),
            None
        ),
        format!(
            "{HEAD}\"concluded\": \"failed\", \"failure\": \"Bytes {{ key: 2, generation: 9 }}\"}}}}"
        )
    );
    let error = "finalize: Blocked(\"a gate\")\nsecond line";
    assert_eq!(
        concluded_line(&Err(error.to_owned()), None),
        format!(
            "{HEAD}\"concluded\": \"error\", \"error\": \"finalize: Blocked(\\\"a gate\\\")\\u000asecond line\"}}}}"
        )
    );
    assert_eq!(
        concluded_line(&Err("unregister: Busy".to_owned()), Some(pair())),
        format!(
            "{HEAD}\"concluded\": \"error\", \"error\": \"unregister: Busy\", \"unregister_sent\": false, \"registration_may_remain\": {{\"host_id\": \"01010101010101010101010101010101\", \"key\": \"0x0000000100000001\"}}}}}}"
        ),
        "a stop refused behind a failure that left its pair"
    );
}

#[test]
fn an_error_of_any_length_ends_in_a_concluded_line_within_the_receipt_s_line_limit() {
    for text in ["\u{1}".repeat(5000), "é".repeat(5000), "e".repeat(5000)] {
        let line = concluded_line(&Err(text.clone()), None);
        let kept: String = text.chars().take(512).collect();
        assert!(
            line.len() < super::super::receipt::LINE_LIMIT,
            "{} bytes",
            line.len()
        );
        assert!(
            line.ends_with(&format!("\"error\": {}}}}}", json_string(&kept))),
            "the line holds the error's first 512 characters: {line}"
        );
    }
}
