//! The caps of the two throughput rows, against figures worked by hand from the rule's text:
//! the kind's four classes at the kind's sustained rate, the same mix at another rate, another
//! mix and an object of a whole count of payloads with one a byte longer, a rate that carries
//! less than one byte of body, and a product outside 128 bits.

use super::{Caps, caps};
use crate::measure::workload::Workload;

/// A workload file of the kind `io2` with `sizes` as the three lists of its classes, bodies,
/// metadata and weights, and `large` as its large object's size.
fn workload(sizes: [&str; 3], large: u64) -> Workload {
    let [bodies, metadata, weights] = sizes;
    let text = format!(
        r#"{{"kind": "io2", "inputs": [],
 "sizes": {{"object_bytes": {bodies}, "metadata_bytes": {metadata}, "weights": {weights},
  "large_object_bytes": {large}, "volume_gib": 1, "population_objects": 64, "keys": "uniform"}},
 "rates": {{"concurrency": 4, "requests_per_second": 400, "miss_share": 0.25, "raw_flush": false}},
 "durations": {{"steady_s": 8, "saturation_s": 1, "restart_span_s": 8, "refill_cap_s": 1}},
 "seeds": [1, 2]}}"#
    );
    Workload::read(text.as_bytes()).expect("the workload reads")
}

/// The kind's four classes at one weight each.
fn kind() -> Workload {
    let sizes = ["[8192, 15743, 241011, 8076]", "[48, 48, 48, 0]"];
    workload([sizes[0], sizes[1], "[1, 1, 1, 1]"], 241_011)
}

/// The kind's mix holds 273,022 body bytes. With its metadata an object of each class is
/// 8,240, 15,791, 241,059 and 8,076 bytes, in 2, 2, 30 and 1 DATA datagrams of at most 8,192
/// bytes, 35 in all, so a hit of the mix costs 273,166 + 35 * 234 = 281,356 bytes on the wire
/// and a fill four header datagrams more, 282,292. At 3,750,000,000 bits a second, 468,750,000
/// bytes a second, the caps are 468,750,000 * 273,022 / 281,356 = 454,865,233 for hits and
/// 468,750,000 * 273,022 / 282,292 = 453,357,029 for fills, each rounded down. A rule that
/// left out the link's 42 bytes, the header's 192, the metadata or the fill's further
/// datagram, or that rounded up, gives another figure.
#[test]
fn the_kind_s_classes_at_the_kind_s_sustained_rate_give_the_two_caps_of_the_rule() {
    let caps = caps(&kind(), 3_750_000_000);
    let expected = Caps {
        hit: 454_865_233,
        fill: 453_357_029,
    };
    assert_eq!(caps, Some(expected));
}

/// The caps follow the rate and hold no literal of one: at twice the kind's rate the same mix
/// gives 937,500,000 * 273,022 / 281,356 = 909,730,466 and / 282,292 = 906,714,058. Each cap
/// is rounded down by itself and not scaled from another rate's: at a hundred times the
/// kind's rate, 46,875,000,000 bytes a second, the caps are 45,486,523,301 and 45,335,702,924,
/// where a hundred times the kind's two caps are 45,486,523,300 and 45,335,702,900. A rate of
/// 8 bits a
/// second carries one byte a second on the wire and no whole byte of body, a cap of 0, and a
/// rate of 9 carries one: 9 * 273,022 = 2,457,198 stands above both 8 * 281,356 = 2,250,848
/// and 8 * 282,292 = 2,258,336 and under twice either, so both caps are 1.
#[test]
fn the_caps_follow_the_sustained_rate_each_rounded_down_by_itself() {
    let kind = kind();
    let twice = Caps {
        hit: 909_730_466,
        fill: 906_714_058,
    };
    assert_eq!(caps(&kind, 7_500_000_000), Some(twice));
    let hundredfold = Caps {
        hit: 45_486_523_301,
        fill: 45_335_702_924,
    };
    assert_eq!(caps(&kind, 375_000_000_000), Some(hundredfold));
    assert_eq!(caps(&kind, 8), Some(Caps { hit: 0, fill: 0 }));
    assert_eq!(caps(&kind, 9), Some(Caps { hit: 1, fill: 1 }));
}

/// The caps follow the workload file's mix. Three classes of 8,192, 15,743 and 8,076 bytes with
/// 48, 48 and 0 of metadata at the weights 3, 1 and 1, and a fourth class at the weight 0,
/// which no request draws: the mix holds 3 * 8,192 + 15,743 + 8,076 = 48,395 body bytes in
/// five objects; a hit costs 3 * (8,240 + 2 * 234) + (15,791 + 2 * 234) + (8,076 + 234) =
/// 50,693 bytes and a fill five header datagrams more, 51,863. At the kind's rate the caps are
/// 468,750,000 * 48,395 / 50,693 = 447,500,764 and 468,750,000 * 48,395 / 51,863 =
/// 437,405,399. A rule that counted a class of no weight, each class once whatever its
/// weight, or a fill's further datagram once a class and not once an object, gives another
/// figure.
///
/// An object whose bytes are a whole count of the greatest payload takes that count of DATA
/// datagrams and not one more: one class of 8,192 bytes with no metadata is one datagram, a
/// hit of 8,426 bytes on the wire and a fill of 8,660. At 67,408 bits a second, 8,426 bytes a
/// second, the caps are 8,192 and 8,426 * 8,192 / 8,660 = 7,970.
///
/// The greatest payload is 8,192 bytes and not one more: an object a byte longer, 8,193 bytes
/// with no metadata, takes two datagrams, a hit of 8,193 + 2 * 234 = 8,661 bytes on the wire
/// and a fill of 8,895. At 69,288 bits a second, 8,661 bytes a second, the caps are 8,193 and
/// 8,661 * 8,193 / 8,895 = 7,977. A rule whose payload held 8,193 bytes sends that object in
/// one datagram, a hit of 8,427 bytes, and gives 8,420 for the hits.
#[test]
fn the_caps_follow_the_weights_of_the_workload_file_s_classes() {
    let sizes = [
        "[8192, 15743, 241011, 8076]",
        "[48, 48, 48, 0]",
        "[3, 1, 0, 1]",
    ];
    let mix = workload(sizes, 241_011);
    let expected = Caps {
        hit: 447_500_764,
        fill: 437_405_399,
    };
    assert_eq!(caps(&mix, 3_750_000_000), Some(expected));
    let whole = workload(["[8192]", "[0]", "[1]"], 8_192);
    let expected = Caps {
        hit: 8_192,
        fill: 7_970,
    };
    assert_eq!(caps(&whole, 67_408), Some(expected));
    let longer = workload(["[8193]", "[0]", "[1]"], 8_193);
    let expected = Caps {
        hit: 8_193,
        fill: 7_977,
    };
    assert_eq!(caps(&longer, 69_288), Some(expected));
}

/// A workload file's sizes are bounded by 64 bits alone, so a mix can hold more body bytes than
/// a rate of 64 bits multiplies inside 128: two objects of the greatest size at the greatest
/// rate. The rule gives no cap there, and gives one for the same mix at a rate that fits.
///
/// The greatest rate by itself gives a cap beside a mix that fits, and the cap is exact where
/// it stands past 2^53: one object of 234 bytes with no metadata costs 468 bytes toward the
/// client and 702 from it, so at 2^64 - 1 bits a second the caps are that rate over 16 and
/// over 24, each rounded down: 1,152,921,504,606,846,975 and 768,614,336,404,564,650. A rule
/// that refused the greatest rate whatever the mix, or that divided in floating point, gives
/// another answer.
#[test]
fn a_product_outside_128_bits_gives_no_cap() {
    let greatest = u64::MAX;
    let sizes = [format!("[{greatest}]"), "[0]".to_owned(), "[2]".to_owned()];
    let mix = workload([&sizes[0], &sizes[1], &sizes[2]], greatest);
    assert_eq!(caps(&mix, u64::MAX), None);
    assert!(caps(&mix, 3_750_000_000).is_some());
    let small = workload(["[234]", "[0]", "[1]"], 234);
    let expected = Caps {
        hit: 1_152_921_504_606_846_975,
        fill: 768_614_336_404_564_650,
    };
    assert_eq!(caps(&small, u64::MAX), Some(expected));
}
