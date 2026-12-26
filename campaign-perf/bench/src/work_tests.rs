use crate::samples_tests::{CLEAN, samples};
use crate::work::{digest, folded};

const FOLDED: &str = "judge-seed 9\nkind ebs\nseed 3\nworkload ab\n\
phase load\nfill 0 8192 acked\nfill 1 15743 acked\n\
phase steady\nfill acked\nget hit\nget miss\n\
phase saturation\nget 0 8192 hit\nget 1 15743 hit\n\
phase restart\nget hit\n\
phase refill\nfill 0 8192 acked\nfill 1 15743 acked\n";

#[test]
fn the_folded_text_holds_the_seeds_the_workload_and_each_phase_s_rows_or_pairs() {
    assert_eq!(folded(9, &samples(CLEAN)), FOLDED);
    assert_eq!(
        digest(9, &samples(CLEAN)),
        crate::sha256::hex(FOLDED.as_bytes())
    );
}

#[test]
fn the_digest_stays_under_another_clock_another_order_and_another_count_of_cycled_gets() {
    let same = [
        (
            "[6,6,16,\"get\",1,15743,\"hit\"]",
            "[60,61,99,\"get\",1,15743,\"hit\"]",
        ),
        (
            "[6,6,16,\"get\",1,15743,\"hit\"]\n[6,7,10,\"get\",0,8192,\"hit\"]\n",
            "[6,7,10,\"get\",0,8192,\"hit\"]\n[6,6,16,\"get\",1,15743,\"hit\"]\n",
        ),
        ("[7,8,9,\"get\",1,15743,\"hit\"]\n", ""),
        (
            "[7,8,9,\"get\",1,15743,\"hit\"]\n",
            "[7,8,9,\"get\",1,15743,\"hit\"]\n[7,8,9,\"get\",0,8192,\"hit\"]\n",
        ),
        (
            "[22,22,23,\"get\",0,8192,\"hit\"]",
            "[22,22,23,\"get\",1,15743,\"hit\"]",
        ),
        (
            "[3,3,4,\"get\",0,8192,\"hit\"]",
            "[3,3,4,\"get\",1,15743,\"hit\"]",
        ),
        ("\"run\":\"check-1-2-3\"", "\"run\":\"check-4-5-6\""),
    ];
    for (from, to) in same {
        assert!(CLEAN.contains(from), "{from}");
        let other = samples(&CLEAN.replacen(from, to, 1));
        assert_eq!(
            digest(9, &other),
            digest(9, &samples(CLEAN)),
            "{from} -> {to}"
        );
    }
}

#[test]
fn the_digest_moves_with_the_seeds_the_workload_and_each_row_s_key_bytes_and_outcome() {
    let clean = digest(9, &samples(CLEAN));
    assert_ne!(digest(10, &samples(CLEAN)), clean);
    let moved = [
        ("\"seed\":3", "\"seed\":4"),
        ("\"workload_sha256\":\"ab\"", "\"workload_sha256\":\"ac\""),
        ("\"kind\":\"ebs\"", "\"kind\":\"nvme\""),
        (
            "[1,1,2,\"fill\",1,15743,\"acked\"]",
            "[1,1,2,\"fill\",1,15744,\"acked\"]",
        ),
        (
            "[1,1,2,\"fill\",1,15743,\"acked\"]",
            "[1,1,2,\"fill\",2,15743,\"acked\"]",
        ),
        (
            "[1,1,2,\"fill\",1,15743,\"acked\"]",
            "[1,1,2,\"fill\",1,15743,\"refused\"]",
        ),
        (
            "[3,3,4,\"get\",7,8076,\"miss\"]",
            "[3,3,4,\"get\",7,8076,\"error\"]",
        ),
        (
            "[3,3,4,\"get\",0,8192,\"hit\"]",
            "[3,3,4,\"get\",0,8192,\"mismatched\"]",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",0,8192,\"miss\"]",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",0,8192,\"error\"]",
        ),
        (
            "[6,7,10,\"get\",0,8192,\"hit\"]",
            "[6,7,10,\"get\",5,8192,\"hit\"]",
        ),
        (
            "[7,8,9,\"get\",1,15743,\"hit\"]",
            "[7,8,9,\"get\",1,15743,\"refused\"]",
        ),
        (
            "[22,22,23,\"get\",0,8192,\"hit\"]",
            "[22,22,23,\"get\",0,8192,\"miss\"]",
        ),
        (
            "[26,26,27,\"fill\",1,15743,\"acked\"]",
            "[26,26,27,\"fill\",1,15743,\"error\"]",
        ),
        ("[26,26,27,\"fill\",1,15743,\"acked\"]\n", ""),
    ];
    for (from, to) in moved {
        assert!(CLEAN.contains(from), "{from}");
        let other = samples(&CLEAN.replacen(from, to, 1));
        assert_ne!(digest(9, &other), clean, "{from} -> {to}");
    }
}
