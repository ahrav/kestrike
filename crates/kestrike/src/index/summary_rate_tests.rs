//! "With one bit in each of four sixteen-bit groups, a chain of `n` distinct tags admits an absent tag with
//! probability about `(1 - (1 - 1/16)^n)^4`, under 0.07 for a chain of eleven tags and under 0.02 for a chain of
//! seven, the mean chain of a base load of one half."
//!
//! The rate tests draw chains of distinct tags from a seeded generator, eleven tags in one sample and seven in
//! the other, build each chain's summary word as an insert does, the union of `summary_bits` over the chain's
//! tags, and ask `excludes` about tags that are not among the chain's. The rate at which `excludes` fails to
//! exclude such a tag is the probability the property bounds. Every absent tag counts, one whose four bits equal
//! a member's included: a reader holding such a tag scans the chain like any other admitted one.
//!
//! The chains' distinctness and the probes' absence are premises, checked where the inputs are drawn. The
//! member tags' admission is the control: it holds whatever bits the selectors read, so it separates a filter
//! that admits too often from one that is unsound.

use std::sync::OnceLock;

use crate::storage::seeded::SplitMix64;

use super::{SUMMARY_BITS, excludes, summary_bits};

/// Chains drawn for each sample.
const CHAINS: usize = 50_000;
/// Absent tags asked of each chain's word.
const PROBES: usize = 64;
/// The generator's seed: every run draws the same chains and probes.
const SEED: u64 = 0x1307;
/// Bits of one of the word's four groups.
const GROUP: f64 = 16.0;

/// The value the property's formula gives for a chain of `chain` tags.
fn disclosed(chain: usize) -> f64 {
    (1.0 - (1.0 - 1.0 / GROUP).powi(chain as i32)).powi(4)
}

/// One chain of `chain` distinct tags and the union of their summary bits.
fn chain(rng: &mut SplitMix64, chain: usize) -> (Vec<u16>, u64) {
    let mut tags = Vec::with_capacity(chain);
    while tags.len() < chain {
        let tag = rng.next_u64() as u16;
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    let word = tags.iter().fold(0, |word, &tag| word | summary_bits(tag));
    (tags, word)
}

/// What a sample measured: the probes asked, the probes the words admitted, and the member tags a chain's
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

/// Runs the whole sample of chains of `length` tags from [`SEED`].
fn sample(length: usize) -> Measured {
    let mut rng = SplitMix64::new(SEED);
    let mut measured = Measured {
        probes: 0,
        admitted: 0,
        members_excluded: 0,
    };
    for _ in 0..CHAINS {
        let (tags, word) = chain(&mut rng, length);
        for (at, tag) in tags.iter().enumerate() {
            assert!(
                !tags[..at].contains(tag),
                "premise: a chain holds {length} distinct tags, {tags:?}"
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

/// The sample of chains of eleven tags, run once a process; the tests that read it share the one result. A
/// premise that fails inside the sample leaves the cell empty, so each test that asks runs the sample and
/// reports the failure itself.
fn eleven() -> &'static Measured {
    static MEASURED: OnceLock<Measured> = OnceLock::new();
    MEASURED.get_or_init(|| sample(11))
}

/// Asserts that `measured`, a sample of chains of `length` tags, admitted an absent tag at a rate under
/// `bound` and within `near` of the value the property's formula gives for `length`, which rounds to `stated`.
fn assert_rate(measured: &Measured, length: usize, stated: f64, bound: f64, near: f64) {
    let rate = measured.rate();
    let disclosed = disclosed(length);
    assert!(
        (disclosed - stated).abs() < 0.0001,
        "premise: the formula's value for {length} tags in four groups of sixteen bits is {stated}, computed \
         {disclosed}"
    );
    assert!(
        rate < bound,
        "a chain of {length} tags admitted an absent tag at rate {rate} ({} of {}), not under {bound}",
        measured.admitted,
        measured.probes
    );
    assert!(
        (rate - disclosed).abs() < near,
        "the admission rate {rate} of a chain of {length} tags is not about the disclosed {disclosed}"
    );
}

/// The summary of a chain of eleven distinct tags admits a tag that is not among them at a rate under 0.07,
/// and within 0.003 of the value the property's formula gives for eleven tags. The sample's standard error
/// is under 0.0003: the binomial part is at most `sqrt(0.07 * 0.93 / 3_200_000)`, about 0.00014, and the
/// spread between chains, about 0.015 a chain, adds 0.00007 over 50,000 chains.
#[test]
fn an_absent_tag_is_admitted_by_a_chain_of_eleven_at_a_rate_under_0_07() {
    assert_rate(eleven(), 11, 0.0668, 0.07, 0.003);
}

/// The summary of a chain of seven distinct tags, the mean chain of a base load of one half, admits a tag that
/// is not among them at a rate under 0.02, and within 0.002 of the value the property's formula gives for
/// seven tags. The sample's standard error is under 0.0001: the binomial part is at most
/// `sqrt(0.02 * 0.98 / 3_200_000)`, about 0.00008.
#[test]
fn an_absent_tag_is_admitted_by_a_chain_of_seven_at_a_rate_under_0_02() {
    assert_rate(&sample(7), 7, 0.0175, 0.02, 0.002);
}

/// Every member tag is admitted by its own chain's word, over the same chains the rate of eleven tags is
/// measured on: the filter never excludes a present tag, so the rate above is the price of a sound filter
/// and not of a lossy one.
#[test]
fn every_member_tag_is_admitted_by_its_own_chains_word() {
    let measured = eleven();
    assert_eq!(
        measured.members_excluded, 0,
        "a chain's word excluded {} of its own member tags",
        measured.members_excluded
    );
}

/// The selectors reach all 64 bits of the word: the union of the bits of every tag is the full word, and
/// each tag sets four of them. A selector confined to part of its group would crowd a chain's tags into
/// fewer bits and raise the admission rate past the bound.
#[test]
fn the_selectors_reach_every_bit_of_the_word() {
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
