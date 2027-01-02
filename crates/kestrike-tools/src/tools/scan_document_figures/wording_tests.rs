use super::{SHARE, bare, figure, opens, plain, quantity, share, tells};

fn refused(text: &str) -> bool {
    let read = plain(&bare(text));
    quantity(&read) && tells(&read)
}

#[test]
fn a_sentence_that_tells_of_a_run_beside_a_time_a_rate_or_a_share_is_a_reading() {
    for text in [
        "A pass took 11 ms.",
        "The owner wrote 1,111, 2,222 and 3,333 MB/s.",
        "The owner published 111,111 uploads a second there.",
        "On that volume 90 of 100 reads ended within 2.2 ms in 8 pieces and within 3.3 in 4.",
        "Raw writes in three places read a 99th percentile of 22.2 ms.",
        "Over 2.2 million slots nothing moved: 111,111 uploads a second.",
        "An owner then carried 11.1 MB/s.",
        "Published 1,111 a second.",
        "With both the 99th percentile stays at 22.2 us.",
        "On a volume of that rate, plan at most 1,111 PUTs a second.",
        "The 1,111 are 0.2 of the stated operations: an inference from these readings.",
        "On one local drive, 22 of 100 uploads wait.",
        "On that drive the owner's uploads read 0.22 of raw.",
        "The owner missed 3 in 100 GETs.",
        "Of the reads 11 in 1,000,000 were late, and 2 in a thousand of the writes.",
        "The owner sent 1,111 ops/s.",
        "Latency dropped from 22 to 11 ms.",
        "The pass took 11–22 `ms`.",
        "The pass took 11 `ms`.",
        "The client was held to 1,111 `gets/s`.",
        "The client was held to 1,111 `gets/sec`.",
        "The pass took _11_ ms, and the next **22** ms.",
        "The cache hit ratio was 2/3.",
        "The cache hit ratio was 2/3 during recovery.",
        "The cache hit ratio was 2/3 requests.",
        "The hit rate was 0.22 there.",
        "The hit rate was 0.22 during recovery.",
        "The median was 11, and raw's was 22.",
        "Of the two sides the median was 1.1 times raw's.",
    ] {
        assert!(refused(text), "{text}");
    }
}

#[test]
fn a_sentence_with_no_word_of_a_run_or_no_time_rate_or_share_is_no_reading() {
    for text in [
        "The least room left in a region of 4,096 blocks was 111 in one life and 222 in another.",
        "The command exits 2 where a digest was read twice.",
        "The field read 3 from the change that added 4 rows.",
        "The field read 3 in 4 rows.",
        "The build put 4 forms on the page and its largest file held 11 MiB.",
        "A call ends within 4,000 microseconds.",
        "A pass is charged 330 microseconds a block.",
        "The stated 1,111 operations bound the plan.",
        "An owner has held 22 slots since its open.",
        "Where a volume has stood full for 2 turns, a put leaves in one command.",
        "The plan's reads need 22 slots, and no pass may exceed 33.",
        "It leaves to read 1,111 bytes to the next turn.",
        "The bound dropped from 22 to 11 blocks.",
        "The median object size was 11 KiB.",
        "The median was taken over 11 runs.",
        "The hit ratio was read in 11 cases.",
    ] {
        assert!(!refused(text), "{text}");
    }
}

/// A count and a word of a run stand in each sentence of the first list, or the digits at the end of a name alone, so those
/// digits decide there ahead of `of` or `in`. The shares of the second end in such digits too, behind a number that a
/// hyphen, a low line or a slash goes through or behind a bracket.
#[test]
fn the_digits_at_the_end_of_a_name_make_no_share() {
    for text in [
        "Record the SHA-256 of the file as read, and keep 2 copies.",
        "Of 2 files the SHA-256 of its first was kept.",
        "The 2 sums were a SipHash-1-3 of the key.",
        "The 2 pages were read by step P1 of the guide.",
        "The 2 keys were AES-256 in 1,000 blocks.",
        "The SHA\u{2011}256 of the file was recorded.",
        "The SHA\u{2010}256 of the file was recorded.",
        "The map was loaded from slot/2 of the standby.",
        "The 2 keys were those of TLS1.3 of the peer.",
        "The 2 maps were read on node-2 of the zone.",
    ] {
        assert!(!refused(text), "{text}");
    }
    for text in [
        "Of the gets 11-22 of 100 were late.",
        "The gets were late (3 of the reads).",
        "Of the gets 11_000 of 100_000 were late.",
        "Of the gets 11\u{2011}22 of 100 were late.",
        "Of the gets 11\u{2013}22 of 100 were late.",
        "By the end 1/2 of the reads were late.",
        "Of the gets 12 of 100 were late.",
    ] {
        assert!(refused(text), "{text}");
    }
}

/// Each of these is a share by its last digit, in a form of a number that the rule for a name does not know. The digits at
/// the end of a name are a share too where the whole behind them is in digits.
#[test]
fn a_number_in_a_form_that_no_rule_knows_is_a_share_by_its_last_digit() {
    for text in [
        "After replay, .5e2 of 100 reads were late.",
        "After replay, .5e2 of the reads were late.",
        "After replay, 0b11 of the reads were late.",
        "After replay, 0o17 of 100 reads were late.",
        "After replay, 0x1_02 of the reads were late.",
        "After replay, 1_000e2 of the reads were late.",
        "After replay, 1e2-200 of 1000 reads were late.",
        "After replay, 1e2/200 of the reads were late.",
        "Batch A,12 of 100 reads were late.",
        "Of 200 in batch A,12 of the reads were late.",
        "After replay, p/12 OF 100 reads were late.",
        "After replay, p/1,200 of 2,000 reads were late.",
        "After replay, p/1.5 of 20 reads were late.",
        "After replay, 1.23.456 in 1000000 reads were late.",
        "The 2 maps were read on node-2 of 3.",
        "The cache was cold--3 of the 10 reads missed.",
        "Seven failed; 7 of 2FA's 100 probes were late.",
        "Only 7 of 2FA-Gateway's 100 probes were answered.",
        "Only 7 of 3DES/EDE's 100 probes were answered.",
        "The cache was able to load version 1.2.3 in 100 out of 120 recovery attempts.",
        "The cache was loaded in **100** out of 120 attempts.",
        "Seven failed; 7 of 2FA’s 100 probes were late.",
    ] {
        assert!(refused(text), "{text}");
    }
}

/// A share that is found by its last digit is set aside for one of three reasons. The first sentence of each pair has the
/// reason, and the second differs from it in that reason alone. A rate behind a name is a rate.
#[test]
fn a_share_found_by_its_last_digit_is_set_aside_for_three_reasons_and_no_fourth() {
    for (text, other) in [
        (
            "The 2 maps were kept on node-2 of the zone.",
            "The 2 maps were kept on node,2 of the zone.",
        ),
        (
            "The 2 maps were kept on node-2 of the zone.",
            "The 2 maps were kept on node_2 of the zone.",
        ),
        (
            "The 2 maps were kept in slot/2 of the zone.",
            "The 2 maps were kept in slot=2 of the zone.",
        ),
        (
            "The 2 maps were kept under TLS1.3 of the peer.",
            "The 2 maps were kept under 11.3 of the peer.",
        ),
        (
            "The 2 maps were kept by step P1 of the guide.",
            "The 2 maps were kept by step 11 of the guide.",
        ),
        (
            "The 2 maps were kept on node-2 of the zone.",
            "The 2 maps were kept on node-2 of 3.",
        ),
        (
            "The client was on step 1 of 2FA enrollment.",
            "The client was on step 1 of 2FB enrollment.",
        ),
        (
            "The 2 maps were kept by release 1.2.3 of the crate.",
            "The 2 maps were kept by owner 1.2.3 of the crate.",
        ),
        (
            "The 2 maps were kept by version 1.2.3 of the crate.",
            "The 2 maps were kept by version 1.2 of the crate.",
        ),
    ] {
        assert!(!refused(text), "{text}");
        assert!(refused(other), "{other}");
    }
    let rate = "The 2 sums were made by SHA-2 of the files a second.";
    assert!(refused(rate), "{rate}");
}

#[test]
fn a_share_is_read_through_signs_of_emphasis_and_a_denominator_grouped_by_a_blank() {
    for text in [
        "After replay, **12** of 100 reads were late.",
        "After replay, 12 of **100** reads were late.",
        "After replay, **12** of the reads were late.",
        "Of the gets _12_ in 1,000 were late.",
        "Of the gets _12_ in every 1,000 were late.",
        "At restart, 3 in 1 000 reads were late.",
        "At restart, 3 in 1\u{2009}000 reads were late.",
        "At restart, 3 in 1\u{a0}000\u{a0}000 reads were late.",
        "At restart, 3 in 10 000 reads were late.",
        "At restart, 3 in 100 000 reads were late.",
        "At restart, 3 in **1,000** reads were late.",
        "At restart, 3 in every **1,000** reads were late.",
        "At restart, 3 in a **thousand** reads were late.",
        "Of the gets 3 of a **hundred** were late.",
    ] {
        assert!(refused(text), "{text}");
    }
    let text = "The field read 3 in 1 row and 000 in another.";
    assert!(!refused(text), "{text}");
}

#[test]
fn a_version_and_a_word_that_begins_with_a_digit_make_no_share_of_another_count() {
    for text in [
        "The client was on step 1 of 2FA enrollment.",
        "The key was the first 1 of 3DES.",
        "The build was from release 1.2.3 of the crate and had 2 owners.",
        "The build was from release **1.2.3** of the crate and had 2 owners.",
        "The client was on step 1/2 **of** 2FA enrollment.",
        "The operator was on step 0xff of the guide.",
        "The median was unavailable in release 1.234.567.",
        "Version 1.128.256 of the driver was installed.",
        "Version 1.128.256 was installed on the A10s.",
        "No median was available on host 192.168.100.101.",
        "The operator was on step 0XFF of the guide.",
        "The operator was on step **2** of the guide.",
        "The last 2 out of the zone were kept.",
    ] {
        assert!(!refused(text), "{text}");
    }
    for text in [
        "The build of version 1.2.3 served 5 of 100 reads late.",
        "The build was 1.2.3 of 5 of 100 hosts.",
        "Of the gets 3 of 10k were late.",
        "Of the gets 3 of 10M were late.",
        "Of the gets 3 of 1e6 were late.",
        "Of the gets 12 of 4KiB reads were late.",
        "Of the gets 12 of 0x40 were late.",
        "Of the gets 2 of 5GB were late.",
        "Of the gets 2 of 5XX were late.",
        "Of the gets 2 of 5PB were late.",
        "Of the gets 3 of 5RPS were late.",
        "Of the gets 1e2 of 200 were late.",
        "Of the gets 1.5e+3 of 2000 were late.",
        "Of the gets 0x1f of 0x40 were late.",
        "Of the gets p/12 of 100 were late.",
        "Of the gets 1.234.567 of 2000000 were late.",
        "Of the gets 1.234.567 of 2 million were late.",
        "Of the gets 1.234.567 of the 2,000,000 were late.",
        "Of the gets 1.234.567 of the late ones were cold.",
        "The driver of version 2 served 1.128.256 of the gets late.",
        "At step 3 in 1 000 reads were late.",
        "In step 12 of **100** reads were late.",
    ] {
        assert!(refused(text), "{text}");
    }
    let untold = "Of the gets 3 of 100.";
    assert!(quantity(&plain(&bare(untold))), "{untold}");
}

#[test]
fn a_whole_of_grouped_zeros_is_read_to_its_end_and_a_grouped_number_is_no_version() {
    for whole in [
        "3 in 100 000",
        "3 in 10,000",
        "3 in 1,000,000",
        "3 in 10 000 000",
    ] {
        let text = format!("{whole} reads");
        let found = SHARE.find(&text).map(|found| found.as_str());
        assert_eq!(found, Some(whole));
    }
    for number in ["1.5e+3", "1.5e-3", "0x1f"] {
        let text = format!("{number} of 2000");
        let found = SHARE.captures(&text).expect("a share");
        assert_eq!(&found["number"], number);
    }
    for number in [
        "1.234.567",
        "12.345.678",
        "123.456.789",
        "1.128.255",
        "192.168.100.256",
    ] {
        assert!(figure(number), "{number}");
    }
    for number in ["1234.567.890", "1.2.3", "192.168.100.255"] {
        assert!(!figure(number), "{number}");
    }
    assert!(share("1.2.3 of 5"));
    for text in [
        "We ran version 1.2.3 in 100 of the deployments.",
        "The median was 1.234.567.",
    ] {
        assert!(refused(text), "{text}");
    }
    assert!(!refused("The median was read in 1.2.3."));
}

#[test]
fn a_run_told_in_words_or_in_names_holds_no_figure() {
    for text in [
        "The owner took every upload.",
        "The run of 30 December 2026 was the last, and that of 2026-12-31 was none.",
        "The pass took `1,111` and [this](page.md#22-ms) long.",
        "The 99th percentile was not read.",
        "The median was read on an i9g.48xlarge.",
        "The median was read by 1.2.3, on the 11th.",
        "The median of 11 runs was read by 1.2.3.",
        "The median was unavailable in version 1.2.",
        "The median was unavailable in versions 1.2 and 1.3.",
        "The median stood in rows 4, 11 and 22.",
        "The median was unavailable on December 31, 2026.",
        "The median was unavailable from 31 December to May 2027 and on May 11.",
        "The median is that of row 4.",
        "The ratio was written as `2/3`.",
        "The page at https://example.com/11 was read.",
    ] {
        assert!(!refused(text), "{text}");
    }
}

#[test]
fn a_cell_opens_with_its_number_or_holds_it_behind_words() {
    for cell in [
        " 11 ",
        "1,111",
        "~2.2 us",
        "2.2 million, by a pass over half of the drive",
        "**11**",
        "_11_",
        " _~11_ ",
    ] {
        assert!(opens(&plain(&bare(cell))), "{cell}");
    }
    for cell in [
        "",
        "none",
        "1.234.567",
        "`11`",
        "step 11",
        "11th",
        "_11th_",
        "the 4 rows that the page lists",
    ] {
        assert!(!opens(&plain(&bare(cell))), "{cell}");
    }
}

#[test]
fn a_name_is_written_over_byte_for_byte() {
    let text = "é `a b` on 1 May 2026.";
    assert_eq!(bare(text), "é XXXXX on XXXXXXXXXX.");
    assert_eq!(bare(text).len(), text.len());
    let unit = "é 11 `µs` and `µs x`";
    assert_eq!(bare(unit), "é 11  µs  and XXXXXXX");
    assert_eq!(bare(unit).len(), unit.len());
    assert_eq!(plain("é _11_ **a_b**"), "é  11    a_b  ");
}
