//! The caps of the two throughput rows, against figures worked by hand from the rule's text:
//! the kind's four classes at the kind's sustained rate, the same mix at another rate, another
//! mix, a rate that carries less than one byte of body, and a product outside 128 bits.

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
/// gives 937,500,000 * 273,022 / 281,356 = 909,730,466 and / 282,292 = 906,714,058, which are
/// not the kind's caps doubled, since each is rounded down by itself. A rate of 8 bits a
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
    assert_eq!(caps(&kind, 8), Some(Caps { hit: 0, fill: 0 }));
    assert_eq!(caps(&kind, 9), Some(Caps { hit: 1, fill: 1 }));
}

/// The caps follow the workload file's mix. Three classes of 8,192, 15,743 and 8,076 bytes with
/// 48, 48 and 0 of metadata at the weights 2, 1 and 1, and a fourth class at the weight 0,
/// which no request draws: the mix holds 2 * 8,192 + 15,743 + 8,076 = 40,203 body bytes; a
/// hit costs 2 * (8,240 + 2 * 234) + (15,791 + 2 * 234) + (8,076 + 234) = 41,985 bytes and a
/// fill four header datagrams more, 42,921. At the kind's rate the caps are
/// 468,750,000 * 40,203 / 41,985 = 448,854,501 and 468,750,000 * 40,203 / 42,921 =
/// 439,066,104. A rule that counted a class of no weight, or each class once whatever its
/// weight, gives another figure.
#[test]
fn the_caps_follow_the_weights_of_the_workload_file_s_classes() {
    let sizes = [
        "[8192, 15743, 241011, 8076]",
        "[48, 48, 48, 0]",
        "[2, 1, 0, 1]",
    ];
    let mix = workload(sizes, 241_011);
    let expected = Caps {
        hit: 448_854_501,
        fill: 439_066_104,
    };
    assert_eq!(caps(&mix, 3_750_000_000), Some(expected));
}

/// A workload file's sizes are bounded by 64 bits alone, so a mix can hold more body bytes than
/// a rate of 64 bits multiplies inside 128: two objects of the greatest size at the greatest
/// rate. The rule gives no cap there, and gives one for the same mix at a rate that fits.
#[test]
fn a_product_outside_128_bits_gives_no_cap() {
    let greatest = u64::MAX;
    let sizes = [format!("[{greatest}]"), "[0]".to_owned(), "[2]".to_owned()];
    let mix = workload([&sizes[0], &sizes[1], &sizes[2]], greatest);
    assert_eq!(caps(&mix, u64::MAX), None);
    assert!(caps(&mix, 3_750_000_000).is_some());
}
