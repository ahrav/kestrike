//! "For a chain of `n` tags whose words are independent draws among the words of four bits, an absent tag's
//! four bits are all present with probability `sum over j in 0..=4 of (-1)^j C(4, j) (C(64 - j, 4) / C(64, 4))^n`:
//! 0.015 for a chain of seven tags, 0.062 for a chain of eleven and 0.120 for a chain of fourteen. A tag that
//! shares its bits 3..16 with a tag of the chain is admitted with it, which adds about `7 n / 65536`."
//!
//! The first test draws chains of eleven distinct tags from a seeded generator, builds each chain's summary word
//! as an insert does, the union of `summary_bits` over the chain's tags, and asks `excludes` about tags that
//! are not among the eleven. The rate at which `excludes` fails to exclude such a tag is the probability the
//! property states. Every absent tag counts, one whose four bits equal a member's included: a reader holding
//! such a tag scans the chain like any other admitted one.
//!
//! The chains' distinctness and the probes' absence are premises, checked where the inputs are drawn. The
//! member tags' admission is the control: it holds whatever bits the selectors read, so it separates a filter
//! that admits too often from one that is unsound.

use std::sync::OnceLock;

use crate::storage::seeded::SplitMix64;

use super::{SUMMARY_BITS, excludes, summary_bits};

/// Tags of one chain, the length the property names.
const CHAIN: usize = 11;
/// Chains drawn.
const CHAINS: usize = 50_000;
/// Absent tags asked of each chain's word.
const PROBES: usize = 64;
/// The generator's seed: every run draws the same chains and probes.
const SEED: u64 = 0x1307;
/// The rate the test holds a chain of eleven tags under: the property's 0.062 and the share of tags that
/// carry a member's bits, 0.001, with room for the patterns being 128 fixed words and not independent draws.
const BOUND: f64 = 0.066;

/// One chain of [`CHAIN`] distinct tags and the union of their summary bits.
fn chain(rng: &mut SplitMix64) -> ([u16; CHAIN], u64) {
    let mut tags = [0u16; CHAIN];
    let mut drawn = 0;
    while drawn < CHAIN {
        let tag = rng.next_u64() as u16;
        if !tags[..drawn].contains(&tag) {
            tags[drawn] = tag;
            drawn += 1;
        }
    }
    let word = tags.iter().fold(0, |word, &tag| word | summary_bits(tag));
    (tags, word)
}

/// What the sample measured: the probes asked, the probes the words admitted, and the member tags a chain's
/// own word excluded.
struct Measured {
    probes: u64,
    admitted: u64,
    members_excluded: u64,
}

impl Measured {
    fn rate(&self) -> f64 {
        self.admitted as f64 / self.probes as f64
    }
}

/// Runs the whole sample from [`SEED`].
fn sample() -> Measured {
    let mut rng = SplitMix64::new(SEED);
    let mut measured = Measured {
        probes: 0,
        admitted: 0,
        members_excluded: 0,
    };
    for _ in 0..CHAINS {
        let (tags, word) = chain(&mut rng);
        for (at, tag) in tags.iter().enumerate() {
            assert!(
                !tags[..at].contains(tag),
                "premise: a chain holds eleven distinct tags, {tags:?}"
            );
            measured.members_excluded += u64::from(excludes(word, *tag));
        }
        let mut asked = 0;
        while asked < PROBES {
            let probe = rng.next_u64() as u16;
            if tags.contains(&probe) {
                continue;
            }
            asked += 1;
            measured.probes += 1;
            measured.admitted += u64::from(!excludes(word, probe));
        }
    }
    assert_eq!(
        measured.probes,
        (CHAINS * PROBES) as u64,
        "premise: every chain was asked its absent tags"
    );
    measured
}

/// The sample, run once a process; both tests read the one result. A premise that fails inside the sample
/// leaves the cell empty, so each test that asks runs the sample and reports the failure itself.
fn measure() -> &'static Measured {
    static MEASURED: OnceLock<Measured> = OnceLock::new();
    MEASURED.get_or_init(sample)
}

/// `C(n, k)` as a float, for the property's formula.
fn choose(n: u32, k: u32) -> f64 {
    (0..k).fold(1.0, |product, i| {
        product * f64::from(n - i) / f64::from(i + 1)
    })
}

/// The summary of a chain of eleven distinct tags admits a tag that is not among them at a rate under 0.066,
/// and within 0.003 of the value the property gives for eleven tags: its formula's 0.0624 and the share of
/// tags that carry a member's bits. The sample's standard error is under 0.0003: the binomial part is at most
/// `sqrt(0.066 * 0.934 / 3_200_000)`, about 0.00014, and the spread between chains, about 0.018 a chain, adds
/// 0.00008 over 50,000 chains. A code of two bits a tag, at 0.087, fails both.
#[test]
fn an_absent_tag_is_admitted_by_a_chain_of_eleven_at_a_rate_under_0_066() {
    let measured = measure();
    let rate = measured.rate();
    let all_present: f64 = (0..=4u32)
        .map(|j| {
            let sign = if j % 2 == 0 { 1.0 } else { -1.0 };
            let avoiding = choose(SUMMARY_BITS - j, 4) / choose(SUMMARY_BITS, 4);
            sign * choose(4, j) * avoiding.powi(CHAIN as i32)
        })
        .sum();
    assert!(
        (0.0624..0.0625).contains(&all_present),
        "premise: the formula's value for eleven tags over 64 bits is 0.0624, computed {all_present}"
    );
    let disclosed = all_present + 7.0 * CHAIN as f64 / 65536.0;
    assert!(
        rate < BOUND,
        "a chain of eleven tags admitted an absent tag at rate {rate} ({} of {}), not under {BOUND}",
        measured.admitted,
        measured.probes
    );
    assert!(
        (rate - disclosed).abs() < 0.003,
        "the admission rate {rate} is not about the disclosed {disclosed}"
    );
}

/// Every member tag is admitted by its own chain's word, over the same chains the rate is measured on: the
/// filter never excludes a present tag, so the rate above is the price of a sound filter and not of a
/// lossy one.
#[test]
fn every_member_tag_is_admitted_by_its_own_chains_word() {
    let measured = measure();
    assert_eq!(
        measured.members_excluded, 0,
        "a chain's word excluded {} of its own member tags",
        measured.members_excluded
    );
}

/// The patterns' rotations reach all 64 bits of the word: the union of the bits of every tag is the full
/// word, and each tag sets four of them. A code confined to part of the word would crowd eleven tags into
/// fewer bits and raise the admission rate past the bound.
#[test]
fn the_rotations_reach_every_bit_of_the_word() {
    let mut reached = 0u64;
    for tag in 0..=u16::MAX {
        let bits = summary_bits(tag);
        assert_eq!(
            bits.count_ones(),
            4,
            "tag {tag:#x} selects {} bits",
            bits.count_ones()
        );
        reached |= bits;
    }
    assert_eq!(SUMMARY_BITS, u64::BITS);
    assert_eq!(
        reached,
        u64::MAX,
        "the tags' bits reach {} of the word's {SUMMARY_BITS} bits",
        reached.count_ones()
    );
}
