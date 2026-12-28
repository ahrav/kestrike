//! Cases of the two-choice placement over real buckets and summary words.
//!
//! A table here is one shard's base buckets with a summary word each, driven
//! as a publisher under the gate would: an insert asks [`place`] for the
//! bucket, publishes the pair in its first free lane and stores the exact
//! union of the bucket's tags as its summary; a removal clears the pair and
//! leaves the summary a superset; a lookup is [`scan_choices`]. Keys are
//! fingerprint words from a seeded generator, so every run draws the same
//! table. A churn step removes a resident drawn uniformly and inserts a new
//! key, and a turnover is as many steps as the table holds keys.
//!
//! The fluid limit of the placement (Mitzenmacher and Vöcking, *The
//! Asymptotics of Selecting the Shortest of Two, Improved*, 1999, for the
//! insertions; the departures are a resident drawn uniformly) gives the
//! rates no seeded run is long enough to count. With `y[i]` and `z[i]` the
//! shares of left and right buckets that hold `i` pairs or more, `t` in
//! arrivals a bucket and `c` the mean pairs a bucket:
//!
//! ```text
//! dy[i]/dt = 2 (y[i-1] - y[i]) z[i-1] - (y[i] - y[i+1]) i / c
//! dz[i]/dt = 2 (z[i-1] - z[i]) y[i]   - (z[i] - z[i+1]) i / c
//! ```
//!
//! An arrival is refused with probability `y[14] z[14]`. A case holds the
//! equations to a seeded count at eleven pairs a bucket, where a run of
//! 3.6 million arrivals counts about two hundred refusals.

use super::bucket::{Bucket, Identity, PAIRS, control_pending, control_with, first_free, occupied};
use super::scan::{BucketView, ScanWork};
use super::summary::summary_bits;
use super::two_choice::{CHOICE_SCRATCH, Choices, HALF_BITS_MAX, Side, place, scan_choices};
use crate::storage::seeded::SplitMix64;
use crate::storage::{AllocationId, SlotIndex};

/// The generator's seed: every run draws the same keys and victims.
const SEED: u64 = 0x1307;

/// How a table chooses between a key's two buckets.
#[derive(Clone, Copy)]
enum Rule {
    /// [`place`]: the bucket that holds fewer pairs.
    Fewer,
    /// The control: the fingerprint's top bit, whatever the buckets hold.
    /// Each key still has one of `2^(h + 1)` buckets, chosen uniformly.
    TopBit,
}

struct Table {
    half_bits: u32,
    rule: Rule,
    buckets: Vec<Bucket>,
    summaries: Vec<u64>,
    /// Each slot's resident fingerprint, `None` once removed or refused.
    residents: Vec<Option<u64>>,
    refused: u64,
}

impl Table {
    fn new(half_bits: u32, rule: Rule) -> Self {
        let buckets = 2usize << half_bits;
        Self {
            half_bits,
            rule,
            buckets: (0..buckets).map(|_| Bucket::empty()).collect(),
            summaries: vec![0; buckets],
            residents: Vec::new(),
            refused: 0,
        }
    }

    fn identity(&self, fingerprint: u64, slot: usize) -> Identity {
        let tag = Choices::of(fingerprint, self.half_bits).tag;
        Identity::new(tag, AllocationId::new(SlotIndex(slot), 1))
    }

    /// Places `fingerprint` as the resident of `slot`, or counts a refusal.
    fn insert(&mut self, fingerprint: u64, slot: usize) {
        let choices = Choices::of(fingerprint, self.half_bits);
        let (left, right) = (
            self.buckets[choices.left].control(),
            self.buckets[choices.right].control(),
        );
        let side = match self.rule {
            Rule::Fewer => place(left, right),
            Rule::TopBit => {
                let side = if fingerprint >> 63 == 0 {
                    Side::Left
                } else {
                    Side::Right
                };
                let control = if side == Side::Left { left } else { right };
                first_free(control).map(|_| side)
            }
        };
        let Some(side) = side else {
            self.refused += 1;
            self.residents[slot] = None;
            return;
        };
        let at = choices.bucket(side);
        let bucket = &self.buckets[at];
        let control = bucket.control();
        let pair = first_free(control).expect("the placed bucket has a free lane");
        bucket.publish_pair(
            pair,
            control,
            choices.tag,
            AllocationId::new(SlotIndex(slot), 1),
        );
        self.summaries[at] = bucket
            .identities()
            .fold(0, |word, identity| word | summary_bits(identity.tag));
        self.residents[slot] = Some(fingerprint);
    }

    /// Clears the pair of `slot`'s resident; the summary stays as it was.
    fn remove(&mut self, slot: usize) {
        let Some(fingerprint) = self.residents[slot].take() else {
            return;
        };
        let choices = Choices::of(fingerprint, self.half_bits);
        let identity = self.identity(fingerprint, slot);
        for at in [choices.left, choices.right] {
            let bucket = &self.buckets[at];
            let control = bucket.control();
            if let Some(pair) = occupied(control).find(|&pair| bucket.identity(pair) == identity) {
                bucket.clear_pair(pair, control);
                return;
            }
        }
        panic!("a resident's pair stands in one of its two buckets");
    }

    /// How many copies of `slot`'s identity a scan for `fingerprint` makes,
    /// with the scan's work added to `work`.
    fn copies(&self, fingerprint: u64, slot: usize, work: &mut ScanWork) -> usize {
        let choices = Choices::of(fingerprint, self.half_bits);
        let summaries = [self.summaries[choices.left], self.summaries[choices.right]];
        let mut scratch = [Identity::unpack(0); CHOICE_SCRATCH];
        let copied = scan_choices(&self.buckets, &choices, summaries, &mut scratch, work)
            .expect("a table of unlinked buckets scans");
        let identity = self.identity(fingerprint, slot);
        scratch[..copied]
            .iter()
            .filter(|&&found| found == identity)
            .count()
    }

    /// Fills the table with `keys` keys.
    fn fill(&mut self, keys: usize, rng: &mut SplitMix64) {
        self.residents = vec![None; keys];
        for slot in 0..keys {
            self.insert(rng.next_u64(), slot);
        }
    }

    /// Runs `turnovers` turnovers and returns their arrivals.
    fn churn(&mut self, turnovers: usize, rng: &mut SplitMix64) -> u64 {
        let keys = self.residents.len();
        let arrivals = (keys * turnovers) as u64;
        for _ in 0..arrivals {
            let slot = rng.below(keys as u64) as usize;
            self.remove(slot);
            self.insert(rng.next_u64(), slot);
        }
        arrivals
    }

    fn most_held(&self) -> usize {
        let held = |bucket: &Bucket| occupied(bucket.control()).count();
        self.buckets.iter().map(held).max().unwrap_or(0)
    }
}

/// The left bucket is the fingerprint's low `h` bits, the tag the 16 bits
/// above them and the right bucket the `h` bits above the tag, behind the
/// left half. The expected fields are cut by hand from the word
/// `0xFEDC_BA98_7654_3210`: its low 17 bits are `0x3210`, the next 16
/// `0x3B2A`, the next 17 `0x5D4C`; its low 24 are `0x54_3210`, the next 16
/// `0x9876` and the top 24 `0xFE_DCBA`.
#[test]
fn a_key_s_two_buckets_and_its_tag_are_disjoint_fields_of_its_fingerprint() {
    let word = 0xFEDC_BA98_7654_3210u64;
    let choices = Choices::of(word, 17);
    assert_eq!(
        (choices.left, choices.tag, choices.right),
        (0x3210, 0x3B2A, (1 << 17) + 0x5D4C)
    );
    let widest = Choices::of(word, HALF_BITS_MAX);
    assert_eq!(
        (widest.left, widest.tag, widest.right),
        (0x54_3210, 0x9876, (1 << 24) + 0xFE_DCBA)
    );
    // Halves of one bucket: the two buckets are the two halves, and the tag
    // is the word's low 16 bits.
    let one = Choices::of(word, 0);
    assert_eq!((one.left, one.tag, one.right), (0, 0x3210, 1));
    // A bit of one field changes that field alone, and a bit above the
    // three fields changes none.
    for bit in 0..u64::BITS {
        let other = Choices::of(word ^ (1 << bit), 17);
        let changed = (
            other.left != choices.left,
            other.tag != choices.tag,
            other.right != choices.right,
        );
        let expected = match bit {
            0..17 => (true, false, false),
            17..33 => (false, true, false),
            33..50 => (false, false, true),
            _ => (false, false, false),
        };
        assert_eq!(changed, expected, "bit {bit}");
    }
    assert_eq!(choices.bucket(Side::Left), choices.left);
    assert_eq!(choices.bucket(Side::Right), choices.right);
}

/// A control word of `occupied` occupied pairs and `pending` pending ones.
fn control_of(occupied: usize, pending: usize) -> u64 {
    let control = (0..occupied).fold(0, |control, pair| control_with(control, pair, 0));
    (occupied..occupied + pending).fold(control, control_pending)
}

/// The placement takes the bucket that holds fewer pairs and the left one on
/// a tie, counts a pending pair as held, and refuses a key only when both
/// buckets hold fourteen.
#[test]
fn a_pair_goes_to_the_bucket_that_holds_fewer_pairs_and_left_on_a_tie() {
    for left in 0..=PAIRS {
        for right in 0..=PAIRS {
            let placed = place(control_of(left, 0), control_of(right, 0));
            let expected = if left == PAIRS && right == PAIRS {
                None
            } else if left <= right {
                Some(Side::Left)
            } else {
                Some(Side::Right)
            };
            assert_eq!(placed, expected, "left {left} right {right}");
        }
    }
    // Three occupied and two pending hold five lanes: more than four
    // occupied, as many as five.
    assert_eq!(place(control_of(3, 2), control_of(4, 0)), Some(Side::Right));
    assert_eq!(place(control_of(3, 2), control_of(5, 0)), Some(Side::Left));
    assert_eq!(place(control_of(5, 0), control_of(3, 2)), Some(Side::Left));
    // Fourteen held lanes leave no free one, pending or occupied.
    assert_eq!(place(control_of(12, 2), control_of(14, 0)), None);
    assert_eq!(
        place(control_of(14, 0), control_of(13, 0)),
        Some(Side::Right)
    );
}

/// Through a fill and four turnovers at nine pairs a bucket, a scan of a
/// resident key's two buckets copies its identity once, and a scan for a
/// removed resident copies none: the summaries never exclude a present tag,
/// though a removal leaves them supersets, and no pair stands outside its
/// key's two buckets. The scans load about one bucket for a resident and
/// about a seventh of a bucket for an absent key: a summary of nine tags
/// admits an absent tag at `(1 - (1 - 2 / 64)^9)^2`, 0.062, and the bits a
/// removal leaves raise that.
#[test]
fn a_scan_of_a_key_s_two_buckets_copies_each_resident_once_and_no_removed_key() {
    const HALF_BITS: u32 = 9;
    const KEYS: usize = 9 << (HALF_BITS + 1);
    let mut rng = SplitMix64::new(SEED);
    let mut table = Table::new(HALF_BITS, Rule::Fewer);
    table.fill(KEYS, &mut rng);
    table.churn(4, &mut rng);
    assert_eq!(table.refused, 0);
    let mut work = ScanWork::default();
    for (slot, resident) in table.residents.iter().enumerate() {
        let fingerprint = resident.expect("no key was refused");
        assert_eq!(table.copies(fingerprint, slot, &mut work), 1, "slot {slot}");
    }
    let resident_visits = work.visits as f64 / KEYS as f64;
    assert!(
        (1.0..1.15).contains(&resident_visits),
        "a resident's scan loads {resident_visits} buckets"
    );
    // Remove every third resident, then ask for each removed key and for as
    // many keys that never arrived.
    let removed: Vec<(usize, u64)> = (0..KEYS)
        .step_by(3)
        .map(|slot| (slot, table.residents[slot].expect("no key was refused")))
        .collect();
    for &(slot, _) in &removed {
        table.remove(slot);
    }
    let (mut removed_work, mut absent_work) = (ScanWork::default(), ScanWork::default());
    for &(slot, fingerprint) in &removed {
        assert_eq!(
            table.copies(fingerprint, slot, &mut removed_work),
            0,
            "slot {slot}"
        );
        assert_eq!(table.copies(rng.next_u64(), slot, &mut absent_work), 0);
    }
    for (slot, resident) in table.residents.iter().enumerate() {
        if let Some(fingerprint) = *resident {
            assert_eq!(table.copies(fingerprint, slot, &mut ScanWork::default()), 1);
        }
    }
    // A removed key's bucket still admits its tag until an insert stores
    // the bucket's union again, so its scan loads that bucket.
    let removed_visits = removed_work.visits as f64 / removed.len() as f64;
    assert!(
        (1.0..1.2).contains(&removed_visits),
        "a removed key's scan loads {removed_visits} buckets"
    );
    let absent_visits = absent_work.visits as f64 / removed.len() as f64;
    assert!(
        (0.08..0.25).contains(&absent_visits),
        "an absent key's scan loads {absent_visits} buckets"
    );
}

/// At nine pairs a bucket, a table of 65,536 buckets refuses no key through
/// its fill and ten turnovers, and behind them no bucket holds fourteen pairs. The
/// same keys placed by a bit of their fingerprint, one bucket each, fill
/// buckets to fourteen and refuse more than one arrival in a thousand:
/// `Poisson(9)` puts 4 percent of buckets past fourteen. A placement that
/// ignores what the two buckets hold is that control.
#[test]
fn a_table_of_nine_pairs_a_bucket_refuses_no_key_where_one_choice_refuses_many() {
    const HALF_BITS: u32 = 15;
    const KEYS: usize = 9 << (HALF_BITS + 1);
    let mut rng = SplitMix64::new(SEED);
    let mut table = Table::new(HALF_BITS, Rule::Fewer);
    table.fill(KEYS, &mut rng);
    let arrivals = table.churn(10, &mut rng);
    assert_eq!(table.refused, 0, "of {arrivals} arrivals behind the fill");
    let most = table.most_held();
    assert!(most < PAIRS, "a bucket holds {most} pairs");

    let mut rng = SplitMix64::new(SEED);
    let mut control = Table::new(HALF_BITS, Rule::TopBit);
    control.fill(KEYS, &mut rng);
    let arrivals = control.churn(10, &mut rng);
    assert_eq!(control.most_held(), PAIRS);
    assert!(
        control.refused * 1_000 > arrivals,
        "one choice refused {} of {arrivals} arrivals",
        control.refused
    );
}

/// The shares `y`, `z` of left and right buckets holding `i` pairs or more,
/// and their rates of change under arrivals and, with `departures`, under
/// uniformly drawn departures at `mean` pairs a bucket.
fn rates(
    y: &[f64; PAIRS + 2],
    z: &[f64; PAIRS + 2],
    departures: Option<f64>,
) -> [[f64; PAIRS + 2]; 2] {
    let (mut dy, mut dz) = ([0.0; PAIRS + 2], [0.0; PAIRS + 2]);
    for i in 1..=PAIRS {
        dy[i] = 2.0 * (y[i - 1] - y[i]) * z[i - 1];
        dz[i] = 2.0 * (z[i - 1] - z[i]) * y[i];
        if let Some(mean) = departures {
            dy[i] -= (y[i] - y[i + 1]) * i as f64 / mean;
            dz[i] -= (z[i] - z[i + 1]) * i as f64 / mean;
        }
    }
    [dy, dz]
}

/// The fluid limit's share of arrivals refused at `mean` pairs a bucket
/// once the churn has settled: the fill from empty, then sixty turnovers,
/// by fourth-order Runge-Kutta steps of a thousandth of an arrival a bucket.
fn fluid_refusals(mean: f64) -> f64 {
    const STEP: f64 = 1e-3;
    let moved = |state: &[[f64; PAIRS + 2]; 2], rate: &[[f64; PAIRS + 2]; 2], by: f64| {
        let mut next = *state;
        for (row, rate) in next.iter_mut().zip(rate) {
            for (share, rate) in row.iter_mut().zip(rate) {
                *share += rate * by;
            }
        }
        next
    };
    let mut state = [[0.0; PAIRS + 2]; 2];
    state[0][0] = 1.0;
    state[1][0] = 1.0;
    let fill = (mean / STEP).round() as usize;
    for step in 0..61 * fill {
        let departures = (step >= fill).then_some(mean);
        let at = |state: &[[f64; PAIRS + 2]; 2]| rates(&state[0], &state[1], departures);
        let k1 = at(&state);
        let k2 = at(&moved(&state, &k1, STEP / 2.0));
        let k3 = at(&moved(&state, &k2, STEP / 2.0));
        let k4 = at(&moved(&state, &k3, STEP));
        for (side, row) in state.iter_mut().enumerate() {
            for (i, share) in row.iter_mut().enumerate() {
                *share += STEP / 6.0
                    * (k1[side][i] + 2.0 * k2[side][i] + 2.0 * k3[side][i] + k4[side][i]);
            }
        }
    }
    state[0][PAIRS] * state[1][PAIRS]
}

/// At eleven pairs a bucket a table of 8,192 buckets refuses arrivals at
/// the rate the fluid limit gives, `5.8e-5`: forty turnovers are 3,604,480
/// arrivals and about 210 refusals, whose sampling error is 7 percent. At
/// nine pairs a bucket the same equations give the `1e-29` the module
/// states, and at ten `1.5e-11`: the rate a sizing reads lies where no run
/// counts it, and this case is what holds the equations to the placement.
#[test]
fn the_fluid_limit_gives_the_refusals_a_seeded_churn_counts() {
    const HALF_BITS: u32 = 12;
    const KEYS: usize = 11 << (HALF_BITS + 1);
    let mut table = Table::new(HALF_BITS, Rule::Fewer);
    let mut rng = SplitMix64::new(SEED);
    table.fill(KEYS, &mut rng);
    assert_eq!(table.refused, 0, "the fill refuses no key");
    let arrivals = table.churn(40, &mut rng);
    let counted = table.refused as f64 / arrivals as f64;
    let fluid = fluid_refusals(11.0);
    assert!(
        (5.7e-5..5.9e-5).contains(&fluid),
        "premise: the fluid limit at eleven pairs a bucket is 5.8e-5, computed {fluid}"
    );
    assert!(
        (counted / fluid - 1.0).abs() < 0.2,
        "the churn refused {} of {arrivals} arrivals, {counted}, against the fluid limit's {fluid}",
        table.refused
    );
    let nine = fluid_refusals(9.0);
    assert!(
        (1e-30..1e-28).contains(&nine),
        "premise: the fluid limit at nine pairs a bucket is about 1e-29, computed {nine}"
    );
    let ten = fluid_refusals(10.0);
    assert!(
        (1.4e-11..1.6e-11).contains(&ten),
        "premise: the fluid limit at ten pairs a bucket is 1.5e-11, computed {ten}"
    );
}
