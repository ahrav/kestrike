//! The cases of the wire's limit and of the regime's word. The client class's two rates are figures the cases
//! are given, as an order gives them: the caps and the thresholds they expect are worked by hand from those
//! rates and the byte costs of the workload's classes, and each word and each reason has one made part.

use super::{FRAME_BYTES, Given, HEADER_BYTES, Mix, Named, Regime, control, named, risen};
use crate::measure::workload::Workload;
use crate::rust_text::code;
use crate::tools::measure_raw_pair::raw::tests::{WORKLOAD, workload};
use crate::tools::measure_raw_pair::raw::{Counts, Snapshot};

/// The four values the cases pass `lines`, as an order's flags: a sustained rate of 3.75 Gbit a second, a peak
/// rate of 15 Gbit a second, a share of a twentieth and a rule's name.
pub(crate) const GIVEN: [&str; 8] = [
    "--sustained-bits-per-s",
    "3750000000",
    "--peak-bits-per-s",
    "15000000000",
    "--share",
    "1/20",
    "--rule",
    "regime-by-counter-and-tenths",
];

/// [`GIVEN`] as the command reads it.
pub(crate) fn given() -> Given {
    Given {
        sustained_bits: 3_750_000_000,
        peak_bits: 15_000_000_000,
        share: (1, 20),
        rule: "regime-by-counter-and-tenths".to_owned(),
    }
}

/// The fixture workload with `sizes` in the place of its four classes' sizes, metadata, weights and large
/// object.
fn sized(sizes: &str) -> Workload {
    let classes = r#""object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011"#;
    assert_eq!(WORKLOAD.matches(classes).count(), 1);
    let text = WORKLOAD.replace(classes, sizes);
    Workload::read(text.as_bytes()).expect("the made workload reads")
}

/// The cap, the peak's term and the threshold of `mix` under `given`, each rounded down.
fn terms(mix: &Mix, given: &Given) -> [u128; 3] {
    [
        mix.carried(given.sustained_bits),
        mix.carried(given.peak_bits),
        mix.carried(given.peak_bits) / 2,
    ]
}

/// The four classes of the kind, bodies of 8,192, 15,743, 241,011 and 8,076 bytes with 48, 48, 48 and 0 bytes
/// of metadata at equal weights, carry 273,022 body bytes in 2, 2, 30 and 1 DATA datagrams. Four hits cost
/// 273,166 bytes and 35 frames of 234 header bytes toward the client, 281,356 bytes, and four fills four
/// requests more toward the owner, 282,292. At 3.75 Gbit a second, 468,750,000 bytes a second on the wire, the
/// caps are 454,865,233 and 453,357,029 body bytes a second, and at a peak of 15 Gbit a second the thresholds
/// are 909,730,466 and 906,714,058, each rounded down. Another pair of rates moves both caps and both
/// thresholds, and other weights move the costs, so the tool holds no literal of a term.
#[test]
fn the_caps_and_the_thresholds_follow_the_given_rates_and_the_workload_s_byte_costs() {
    let kind = workload();
    let (hits, fills) = (Mix::of(&kind, false), Mix::of(&kind, true));
    assert_eq!((hits.body, hits.wire), (273_022, 273_166 + 35 * 234));
    assert_eq!((fills.body, fills.wire), (273_022, 281_356 + 4 * 234));
    let hit = [454_865_233, 1_819_460_932, 909_730_466];
    let fill = [453_357_029, 1_813_428_116, 906_714_058];
    assert_eq!(
        [terms(&hits, &given()), terms(&fills, &given())],
        [hit, fill]
    );
    let slower = Given {
        sustained_bits: 1_000_000_000,
        peak_bits: 1_500_000_000,
        ..given()
    };
    let hit = [121_297_395, 181_946_093, 90_973_046];
    let fill = [120_895_207, 181_342_811, 90_671_405];
    assert_eq!([terms(&hits, &slower), terms(&fills, &slower)], [hit, fill]);
    // A rate that is no multiple of 8 is carried whole: 3,750,000,007 bits a second carry 453,357,030.09
    // body bytes a second of fills, where 468,750,000 whole bytes a second on the wire carry 453,357,029.25.
    assert_eq!(fills.carried(3_750_000_007), 453_357_030);
    // The quotient holds where both sums are scaled alike: the four classes at a weight of 2^30 each carry the
    // same caps and thresholds, by products that pass 64 bits.
    let scaled = sized(
        r#""object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1073741824,1073741824,1073741824,1073741824],"large_object_bytes":241011"#,
    );
    let wide = [Mix::of(&scaled, false), Mix::of(&scaled, true)];
    assert_eq!(wide[0].body, 273_022 << 30);
    assert_eq!(
        wide.map(|mix| terms(&mix, &given())),
        [
            [454_865_233, 1_819_460_932, 909_730_466],
            [453_357_029, 1_813_428_116, 906_714_058]
        ]
    );
    // The first class at twice its weight: 8,192 body bytes more, and one object of 8,240 bytes in two
    // frames more toward the client; five requests toward the owner.
    let doubled = sized(
        r#""object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[2,1,1,1],"large_object_bytes":241011"#,
    );
    let (hits, fills) = (Mix::of(&doubled, false), Mix::of(&doubled, true));
    assert_eq!((hits.body, hits.wire), (281_214, 290_064));
    assert_eq!((fills.body, fills.wire), (281_214, 291_234));
    let hit = [454_448_199, 1_817_792_797, 908_896_398];
    let fill = [452_622_504, 1_810_490_018, 905_245_009];
    assert_eq!(
        [terms(&hits, &given()), terms(&fills, &given())],
        [hit, fill]
    );
}

/// The source of the transport's datagram, which declares the two lengths a limit counts beside a datagram's
/// own bytes.
const DATAGRAM: &str = include_str!("../../../../kestrike/src/net/datagram.rs");

/// The 234 bytes a frame costs beside its payload are the transport's: the header every datagram of the raw
/// wire carries and the Ethernet, IPv4 and UDP headers in front of it, each declared once in the transport's
/// file as a whole line outside comments and literals. So a length that changes in the transport alone fails
/// here, and not as a cap worked from a stale cost.
#[test]
fn a_frame_s_costs_are_the_transport_s_declared_lengths() {
    let view = code(DATAGRAM);
    for (declaration, stated, held) in [
        ("pub const HEADER_LEN: usize = 192;", 192, HEADER_BYTES),
        (
            "pub const FRAME_OVERHEAD: usize = 14 + 20 + 8;",
            14 + 20 + 8,
            FRAME_BYTES,
        ),
    ] {
        let lines = view.lines().filter(|line| line.trim() == declaration);
        assert_eq!(
            lines.count(),
            1,
            "the transport declares `{declaration}` once"
        );
        assert_eq!(held, stated, "the tool's copy of `{declaration}`");
    }
}

/// A count rises by the later reading less the earlier. It has no rise where either snapshot holds none of the
/// port and where the later reading stands lower, which is a reset: no such count is given a rise of zero.
#[test]
fn a_count_that_is_missing_or_was_reset_has_no_rise() {
    let rises = risen(Some([1, 2, 3, 4, 5]), Some([1, 5, 3, 9, u64::MAX]));
    assert_eq!(rises, [0, 3, 0, 5, u64::MAX - 5].map(Some));
    assert_eq!(risen(None, Some([1; 5])), [None; 5]);
    assert_eq!(risen(Some([1; 5]), None), [None; 5]);
    assert_eq!(risen(None, None), [None; 5]);
    let reset = risen(Some([4; 5]), Some([5, 3, 4, 0, 9]));
    assert_eq!(reset, [Some(1), None, Some(0), None, Some(5)]);
}

/// A port's counts whose inbound bandwidth count is `bw_in` and whose outbound one is `bw_out`.
fn counts(bw_in: u64, bw_out: u64) -> Counts {
    Some([bw_in, bw_out, 0, 0, 0])
}

/// The snapshots ahead of a part and behind it that hold `ahead` and `behind` for the client port and none of
/// the owner's, which the rule does not read.
fn bounds(ahead: Counts, behind: Counts) -> [Snapshot; 2] {
    [ahead, behind].map(|client| Snapshot {
        client,
        owner: None,
    })
}

/// What the rule names for the kind's `hit` part under the cases' four values, with the client port's counts
/// `ahead` and `behind` and the part's `rate` and `tenths`.
fn hit(ahead: Counts, behind: Counts, rate: u128, tenths: [u128; 10]) -> Named {
    let mix = Mix::of(&workload(), false);
    let rate = Some((rate, tenths));
    named(false, &bounds(ahead, behind), rate, &given(), &mix)
}

fn unnamed(reasons: &[&str]) -> Named {
    Err(reasons.iter().map(|reason| (*reason).to_owned()).collect())
}

/// The hits' threshold is 909,730,466.03 bytes a second. A part whose inbound bandwidth count rose and whose
/// tenths stand together under the threshold names `baseline`, also where its rate of 600,000,000 stands above
/// the cap of 454,865,233: the word reads no rate against the cap. One whose tenths stand together at or above
/// the threshold names `peak`.
#[test]
fn a_part_whose_count_rose_and_whose_tenths_stand_on_one_side_names_its_regime() {
    let (ahead, behind) = (counts(7, 0), counts(12, 0));
    let baseline = hit(ahead, behind, 600_000_000, [600_000_000; 10]);
    assert_eq!(baseline, Ok(Regime::Baseline));
    let peak = hit(ahead, behind, 1_000_000_000, [1_000_000_000; 10]);
    assert_eq!(peak, Ok(Regime::Peak));
    // The rule reads the count of the part's direction alone: a hit whose outbound count stands lower behind
    // the part than ahead of it, and a fill whose inbound count does, name their words.
    let other = hit(counts(7, 9), counts(12, 3), 600_000_000, [600_000_000; 10]);
    assert_eq!(other, Ok(Regime::Baseline));
    let fills = Mix::of(&workload(), true);
    let reset = bounds(counts(9, 7), counts(3, 12));
    let rate = Some((600_000_000, [600_000_000; 10]));
    assert_eq!(
        named(true, &reset, rate, &given(), &fills),
        Ok(Regime::Baseline)
    );
}

/// A part names no regime, and gives the reason in words, where the client port's inbound bandwidth count did
/// not rise, where it stands lower behind the part than ahead of it, and where a snapshot holds none of the
/// port: a count that is missing or was reset is never read as a rise of zero. A hit reads the inbound count
/// alone: a rise of the outbound count is no rise of its direction.
#[test]
fn a_part_whose_count_did_not_rise_was_reset_or_is_missing_names_no_regime() {
    let tenths = [600_000_000; 10];
    let named = |ahead, behind| hit(ahead, behind, 600_000_000, tenths);
    let still = "the client port's bw_in_allowance_exceeded did not rise between the part's bounds";
    assert_eq!(named(counts(7, 0), counts(7, 0)), unnamed(&[still]));
    assert_eq!(named(counts(7, 0), counts(7, 9)), unnamed(&[still]));
    let reset = "the client port's bw_in_allowance_exceeded stands lower behind the part than ahead of it, \
                 3 under 9, so its difference is missing";
    assert_eq!(named(counts(9, 0), counts(3, 0)), unnamed(&[reset]));
    for (ahead, behind, bounds) in [
        (None, counts(12, 0), "ahead of the part"),
        (counts(7, 0), None, "behind the part"),
        (None, None, "ahead of the part and behind it"),
    ] {
        let missing = format!(
            "the client port's bw_in_allowance_exceeded is missing {bounds}, so its difference is missing"
        );
        assert_eq!(named(ahead, behind), unnamed(&[&missing]));
    }
}

/// A part whose tenths straddle the threshold names no regime, and the reason names both tenths and the
/// threshold: the least stands under 909,730,466.03 and the greatest at or above it, a byte a second apart.
/// A part whose tenths differ by more than the share of its rate names none: a twentieth of 600,000,000 is
/// 30,000,000, and tenths 30,000,001 apart differ by more. Tenths that differ by the share itself take a word.
/// The share is the one given, both of its numbers, and no term of its test is rounded: three sevenths of
/// that rate are 257,142,857.14, so tenths 257,142,857 apart take a word and tenths 257,142,858 apart do not.
/// A part with no rate names none either, and each reason that holds is given.
#[test]
fn tenths_that_straddle_the_threshold_or_spread_past_the_share_name_no_regime() {
    let (ahead, behind) = (counts(7, 0), counts(12, 0));
    let mut tenths = [909_730_466; 10];
    tenths[4] = 909_730_467;
    let straddle = "the tenths straddle the threshold of 909730466 bytes a second, rounded down: the \
                    least, 909730466, stands under it and the greatest, 909730467, at or above it";
    let straddling = hit(ahead, behind, 909_730_466, tenths);
    assert_eq!(straddling, unnamed(&[straddle]));
    let mut tenths = [600_000_000; 10];
    (tenths[0], tenths[9]) = (585_000_000, 615_000_000);
    let limit = hit(ahead, behind, 600_000_000, tenths);
    assert_eq!(limit, Ok(Regime::Baseline), "the share itself");
    tenths[9] += 1;
    let spread = "the tenths differ by 30000001 bytes a second, more than 1/20 of the part's rate of \
                  600000000";
    let past = hit(ahead, behind, 600_000_000, tenths);
    assert_eq!(past, unnamed(&[spread]));
    let mix = Mix::of(&workload(), false);
    let sevenths = Given {
        share: (3, 7),
        ..given()
    };
    let wider = |tenths: [u128; 10]| {
        let rate = Some((600_000_000, tenths));
        named(false, &bounds(ahead, behind), rate, &sevenths, &mix)
    };
    (tenths[0], tenths[9]) = (471_428_572, 728_571_429);
    assert_eq!(wider(tenths), Ok(Regime::Baseline), "under three sevenths");
    tenths[9] += 1;
    let spread = "the tenths differ by 257142858 bytes a second, more than 3/7 of the part's rate of \
                  600000000";
    assert_eq!(wider(tenths), unnamed(&[spread]));
    // A division by the share's first number would lose a remainder: seven times a spread of 257,142,859 is
    // 1,800,000,013, one above three times a rate of 600,000,004, the mean of these tenths rounded down.
    let mut tenths = [600_000_005; 10];
    (tenths[0], tenths[9]) = (471_428_572, 728_571_431);
    let rate = Some((600_000_004, tenths));
    let spread = "the tenths differ by 257142859 bytes a second, more than 3/7 of the part's rate of \
                  600000004";
    assert_eq!(
        named(false, &bounds(ahead, behind), rate, &sevenths, &mix),
        unnamed(&[spread])
    );
    // Each reason that holds: a count that did not rise, tenths that spread and tenths that straddle.
    let mut tenths = [909_730_466; 10];
    tenths[0] = 1_000_000_000;
    let still = "the client port's bw_in_allowance_exceeded did not rise between the part's bounds";
    let spread = "the tenths differ by 90269534 bytes a second, more than 1/20 of the part's rate of \
                  918757419";
    let straddle = "the tenths straddle the threshold of 909730466 bytes a second, rounded down: the \
                    least, 909730466, stands under it and the greatest, 1000000000, at or above it";
    let each = hit(ahead, ahead, 918_757_419, tenths);
    assert_eq!(each, unnamed(&[still, spread, straddle]));
    let empty = named(false, &bounds(ahead, ahead), None, &given(), &mix);
    let unrated = "the part holds no counting row that ends inside its saturation_s, so it has no rate \
                   and no tenths";
    assert_eq!(empty, unnamed(&[still, unrated]));
}

/// No term is rounded ahead of the threshold's test. One class of 8,192 body bytes and no metadata costs 8,426
/// bytes a hit on the wire, so a peak of 42,130,000,000 bits a second gives a whole threshold, 2,560,000,000
/// bytes a second: a part whose tenths all equal it names `peak`, and one a byte a second under it
/// `baseline`. With the kind's own costs the fills' threshold is 906,714,058.49: a part of fills whose tenths
/// stand at 906,714,058 stands under it and names `baseline`, and one at 906,714,059 names `peak`, which a
/// test against the threshold rounded down would not tell apart. A fill reads the outbound count.
#[test]
fn a_tenth_is_held_to_the_unrounded_threshold() {
    let one = sized(
        r#""object_bytes":[8192],"metadata_bytes":[0],"weights":[1],"large_object_bytes":8192"#,
    );
    let whole = Given {
        peak_bits: 42_130_000_000,
        ..given()
    };
    let mix = Mix::of(&one, false);
    assert_eq!(
        (mix.body, mix.wire, mix.carried(whole.peak_bits) / 2),
        (8192, 8426, 2_560_000_000)
    );
    let risen = bounds(counts(0, 0), counts(1, 0));
    let at = |tenth: u128| named(false, &risen, Some((tenth, [tenth; 10])), &whole, &mix);
    assert_eq!(at(2_560_000_000), Ok(Regime::Peak));
    assert_eq!(at(2_559_999_999), Ok(Regime::Baseline));
    // Half of an odd peak rate is no whole number: under 42,130,000,001 bits a second the threshold stands a
    // fraction above 2,560,000,000, which a test that halves the rate first, rounded down, would not tell.
    let odd = Given {
        peak_bits: 42_130_000_001,
        ..given()
    };
    let under = Some((2_560_000_000, [2_560_000_000; 10]));
    assert_eq!(
        named(false, &risen, under, &odd, &mix),
        Ok(Regime::Baseline)
    );
    let fills = Mix::of(&workload(), true);
    let risen = bounds(counts(0, 3), counts(0, 4));
    let at = |tenth: u128| named(true, &risen, Some((tenth, [tenth; 10])), &given(), &fills);
    assert_eq!(fills.carried(given().peak_bits) / 2, 906_714_058);
    assert_eq!(at(906_714_058), Ok(Regime::Baseline));
    assert_eq!(at(906_714_059), Ok(Regime::Peak));
    let inbound = bounds(counts(3, 0), counts(4, 0));
    let still =
        "the client port's bw_out_allowance_exceeded did not rise between the part's bounds";
    let read = named(true, &inbound, Some((1, [1; 10])), &given(), &fills);
    assert_eq!(read, unnamed(&[still]));
}

/// The rule tells the two regimes apart only where the threshold, half the peak's term, stands above the cap:
/// where the peak rate is more than twice the sustained rate. Under 3,750,000,000 and 7,500,000,000 bits a
/// second the hits' threshold is the cap itself, 454,865,233.01, and a part whose count rose and whose tenths
/// all stand at 600,000,000, which every other test of the rule passes, names no regime, with that one reason
/// in words. One bit a second more of peak rate puts the threshold at 454,865,233.07, above the cap, and the
/// part, whose tenths stand above it, names `peak`.
#[test]
fn a_pair_whose_peak_rate_is_at_or_under_twice_the_sustained_rate_names_no_regime() {
    let mix = Mix::of(&workload(), false);
    let risen = bounds(counts(7, 0), counts(12, 0));
    let rate = Some((600_000_000, [600_000_000; 10]));
    let twice = Given {
        peak_bits: 7_500_000_000,
        ..given()
    };
    let level = "the peak rate of 7500000000 bits a second is not more than twice the sustained rate of \
                 3750000000, so the threshold does not stand above the cap and the rule tells no regime \
                 apart";
    assert_eq!(named(false, &risen, rate, &twice, &mix), unnamed(&[level]));
    let above = Given {
        peak_bits: 7_500_000_001,
        ..given()
    };
    assert_eq!(named(false, &risen, rate, &above, &mix), Ok(Regime::Peak));
    // Twice a sustained rate of 64 bits does not wrap: the greatest peak rate stands under it.
    let wide = Given {
        sustained_bits: u64::MAX,
        peak_bits: u64::MAX,
        ..given()
    };
    let level = "the peak rate of 18446744073709551615 bits a second is not more than twice the sustained \
                 rate of 18446744073709551615, so the threshold does not stand above the cap and the rule \
                 tells no regime apart";
    let none = named(false, &risen, None, &wide, &mix);
    let unrated = "the part holds no counting row that ends inside its saturation_s, so it has no rate \
                   and no tenths";
    assert_eq!(none, unnamed(&[level, unrated]));
}

/// A control takes no word, whatever its readings: with one exchange in flight its depth can hold its rate.
/// Its record says so in words, and says where its rate stands above the cap: 600,000,000 is 145,134,767
/// above the hits' 454,865,233. A control at the cap, and one with no rate, give the one reason.
#[test]
fn a_control_takes_no_word_and_states_its_excess_over_the_cap() {
    let depth = "the part hit-1 is a control: with one exchange in flight its depth, and not the \
                 allowance, can hold its rate";
    let excess = "its rate stands 145134767 bytes a second above the cap of 454865233, which refutes \
                  nothing";
    let cap = 454_865_233;
    assert_eq!(control("hit-1", Some(600_000_000), cap), [depth, excess]);
    assert_eq!(control("hit-1", Some(cap), cap), [depth]);
    assert_eq!(control("hit-1", None, cap), [depth]);
}
