//! [`Given`] holds the four values an order passes `lines` for the kind's value rules, [`Mix`] derives from
//! them and the workload's byte costs the limit the client class's network allowance sets a throughput row,
//! [`named`] names the regime of a throughput part of the wire from the part's own readings, and [`control`]
//! gives a control's reasons for none.
//!
//! The values. An order passes the client class's sustained rate and its peak rate in bits a second, the
//! share by which a part's tenths may differ, as a ratio of two whole numbers, and the rule's name. The order
//! takes them from the revision of the kind's value rules that it names by its SHA-256; that file is no input
//! of the tool, and the tool holds no literal of a value or of a term derived from one. The record states each
//! value as given, and the name is stated and never read.
//!
//! The limit. The allowance meters bytes on the wire, and a throughput row counts body bytes. One exchange of
//! each class, each class at its weight, carries the mix's body bytes. Toward the client a hit of an object
//! of `body + metadata` bytes costs those bytes and, for each of its `ceil((body + metadata) / 8192)` DATA
//! datagrams, [`HEADER_BYTES`] of the datagram's header and [`FRAME_BYTES`] of the Ethernet, IPv4 and UDP
//! headers, with no frame check, preamble or gap. Toward the owner a fill costs the same and one request
//! more, a header alone. A rate of `bits` a second is `bits / 8` bytes a second on the wire, so it carries
//! `bits * body / (8 * wire)` body bytes a second, with `body` and `wire` the mix's two sums in the part's
//! direction. That quotient at the sustained rate is the row's cap, at the peak rate the peak's term, and
//! half the peak's term is the threshold. The record states each rounded down to a whole byte a second, as
//! a figure to read: a test takes the unrounded terms.
//!
//! The cap. A throughput line prints, for its value, its low and its high, the smaller of the figure the
//! derivation gives and the cap of the row's direction, whichever file's part is the slower. Nothing above
//! the cap is credited to the raw path. The record keeps the wire's rate and its ten tenths uncapped.
//!
//! The regime. A throughput part is the wire's `hit` or `fill`, the rate part at the workload's concurrency.
//! Its word is named from its own readings and never from where its rate stands against the cap. D is the
//! rise of the client port's bandwidth counter of the part's direction between the snapshots at the part's
//! two bounds, inbound for a hit and outbound for a fill. R is the part's uncapped rate and its tenths are
//! its own ten, also where the volume's part is the slower and gives the line. The record names no regime,
//! and gives in words each reason that holds, where the peak rate is at or under twice the sustained rate, so
//! that the threshold does not stand above the cap and the rule tells no regime apart, where the part has no
//! rate, where either reading of that
//! counter is missing or the later stands lower than the earlier, where D is 0, where the tenths differ by
//! more than the share of R, or where the least tenth stands under the threshold and the greatest at or above
//! it. Otherwise it names `baseline` where the greatest tenth stands under the threshold and `peak` where the
//! least stands at or above it. The tenths `t` and the rate R are the derivation's whole bytes a second, each
//! rounded down. Of the threshold and of the share no term is rounded ahead of a test: a tenth `t` stands at
//! or above the threshold where `16 * wire * t >= peak * body`, and with the share `num/den` the tenths
//! differ by more than the share where `den * (greatest - least) > num * R`, so tenths that differ by the
//! share itself take a word. The controls `hit-1` and `fill-1` are no throughput parts and take no word: with
//! one exchange in flight a control's depth, and not the allowance, can hold its rate. A control's record
//! holds every reading a throughput part's holds, and says in words where its rate stands above the cap,
//! which refutes nothing.
//!
//! A count that is missing, or that stands lower behind a part than ahead of it, has no difference: [`risen`]
//! gives none for it, and no text of the record writes that difference as zero. The snapshots stand as the
//! file holds them, each count as the port's read gave it.

use super::raw::{COUNTER_NAMES, COUNTERS, Counts, DATA_BYTES, Snapshot};
use crate::measure::workload::Workload;

/// The bytes of the header every datagram of the raw wire carries: the transport's header length.
const HEADER_BYTES: u128 = 192;
/// The bytes a datagram costs on the wire beside its own: 14 of the Ethernet header, 20 of IPv4's and 8 of
/// UDP's.
const FRAME_BYTES: u128 = 42;

/// What an order passes `lines` for the kind's value rules, each as given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Given {
    /// The client class's sustained rate, in bits a second.
    pub sustained_bits: u64,
    /// The client class's peak rate, in bits a second.
    pub peak_bits: u64,
    /// The share by which a part's tenths may differ, as a numerator and a denominator of 1 or more.
    pub share: (u64, u64),
    /// The rule's name, which the record states and the tool does not read.
    pub rule: String,
}

/// The body bytes and the bytes on the wire of one exchange of each class of a workload, each class at its
/// weight, in the direction of one operation: the two sums whose ratio [`Mix::carried`] applies to a rate on
/// the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mix {
    body: u128,
    wire: u128,
}

impl Mix {
    /// The mix of `workload`'s hits, toward the client, or with `above` of its fills, toward the owner. The
    /// sums stand in 128 bits for every workload the reader takes: at most 64 classes, weights that sum to at
    /// most 2^32 and sizes of 64 bits.
    pub fn of(workload: &Workload, above: bool) -> Self {
        let sizes = workload
            .object_bytes()
            .iter()
            .zip(workload.metadata_bytes());
        let (mut body, mut wire) = (0, 0);
        for ((body_bytes, metadata), weight) in sizes.zip(workload.weights()) {
            let (carried, weight) = (u128::from(*body_bytes), u128::from(*weight));
            let object = carried + u128::from(*metadata);
            // A fill's request rides toward the owner with its DATA datagrams, a hit's away from the client.
            let datagrams = object.div_ceil(u128::from(DATA_BYTES)) + u128::from(above);
            body += weight * carried;
            wire += weight * (object + datagrams * (HEADER_BYTES + FRAME_BYTES));
        }
        Self { body, wire }
    }

    /// The body bytes a second that `bits` a second on the wire carry, rounded down: the cap at the sustained
    /// rate and the peak's term at the peak rate. Half the peak's term, rounded down again, is the threshold
    /// as a text states it; [`Mix::reaches`] is the threshold's test.
    ///
    /// # Panics
    ///
    /// Where overflow checks are on, if the product passes 128 bits. A workload that a wire's file was
    /// accepted against holds objects of at most 64 DATA datagrams, whose sums stay below 2^53.
    pub fn carried(&self, bits: u64) -> u128 {
        u128::from(bits) * self.body / (8 * self.wire)
    }

    /// Whether `tenth` body bytes a second stand at or above the threshold, half of what `peak_bits` a second
    /// carry, with no term rounded.
    ///
    /// # Panics
    ///
    /// As [`Mix::carried`] states, for a tenth of a part of an accepted file: a part's rows carry less than
    /// 2^48 body bytes a second.
    pub fn reaches(&self, tenth: u128, peak_bits: u64) -> bool {
        16 * self.wire * tenth >= u128::from(peak_bits) * self.body
    }
}

/// The regime's word of a throughput part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Regime {
    Baseline,
    Peak,
}

impl Regime {
    pub fn word(self) -> &'static str {
        match self {
            Regime::Baseline => "baseline",
            Regime::Peak => "peak",
        }
    }
}

/// What a rate part's record states at the place of the regime's word: the word, or no word and each reason
/// in words.
pub type Named = Result<Regime, Vec<String>>;

/// The rise of each of one port's counts from the snapshot `ahead` of a part to the one `behind` it. A count
/// has no rise, `None`, where either snapshot holds none of the port or the count stands lower behind the
/// part than ahead of it, which a counter that only rises does not give: the count was reset.
pub fn risen(ahead: Counts, behind: Counts) -> [Option<u64>; COUNTERS] {
    std::array::from_fn(|at| behind?[at].checked_sub(ahead?[at]))
}

/// The reasons for which a control names no regime: the part `name`, the first rate part of its operation,
/// which the raw cases run with one exchange in flight, whose `rate` is its uncapped rate, or `None` where no
/// counting row ends inside its span, and `cap` its direction's cap. The first is the control's own, and the
/// second says where its rate stands above the cap.
pub fn control(name: &str, rate: Option<u128>, cap: u128) -> Vec<String> {
    let mut reasons = vec![format!(
        "the part {name} is a control: with one exchange in flight its depth, and not the allowance, can \
         hold its rate"
    )];
    if let Some(per_s) = rate.filter(|per_s| *per_s > cap) {
        reasons.push(format!(
            "its rate stands {} bytes a second above the cap of {cap}, which refutes nothing",
            per_s - cap
        ));
    }
    reasons
}

/// Names the regime of a throughput part of the wire's file: of its fills where `above` is set and of its
/// hits where it is not. `ahead` and `behind` are the snapshots at the part's two bounds. `rate` is the part's
/// uncapped rate with its ten tenths, each in whole body bytes a second, or `None` for a part with no
/// counting row inside its span; `mix` is the workload's mix in the part's direction. The module's text
/// states the rule.
///
/// # Panics
///
/// As [`Mix::reaches`] states.
pub fn named(
    above: bool,
    [ahead, behind]: &[Snapshot; 2],
    rate: Option<(u128, [u128; 10])>,
    given: &Given,
    mix: &Mix,
) -> Named {
    let mut reasons = Vec::new();
    // Half the peak's term stands above the cap only where the peak rate is more than twice the sustained
    // rate: at or under it the two regimes are not told apart. Twice a rate of 64 bits stands in 128.
    if u128::from(given.peak_bits) <= 2 * u128::from(given.sustained_bits) {
        reasons.push(format!(
            "the peak rate of {} bits a second is not more than twice the sustained rate of {}, so the \
             threshold does not stand above the cap and the rule tells no regime apart",
            given.peak_bits, given.sustained_bits
        ));
    }
    // The client port's bandwidth counter of the part's direction: inbound for a hit, outbound for a fill.
    let at = usize::from(above);
    let counter = COUNTER_NAMES[at];
    match risen(ahead.client, behind.client)[at] {
        Some(0) => reasons.push(format!(
            "the client port's {counter} did not rise between the part's bounds"
        )),
        Some(_) => {}
        // No rise: a snapshot holds none of the port, or the count was reset.
        None => reasons.push(match (ahead.client, behind.client) {
            (Some(ahead), Some(behind)) => format!(
                "the client port's {counter} stands lower behind the part than ahead of it, {} under \
                 {}, so its difference is missing",
                behind[at], ahead[at]
            ),
            (None, None) => format!(
                "the client port's {counter} is missing ahead of the part and behind it, so its \
                 difference is missing"
            ),
            (None, Some(_)) => format!(
                "the client port's {counter} is missing ahead of the part, so its difference is missing"
            ),
            (Some(_), None) => format!(
                "the client port's {counter} is missing behind the part, so its difference is missing"
            ),
        }),
    }
    let Some((per_s, tenths)) = rate else {
        reasons.push(
            "the part holds no counting row that ends inside its saturation_s, so it has no rate and no \
             tenths"
                .to_owned(),
        );
        return Err(reasons);
    };
    let (least, greatest) = tenths
        .iter()
        .fold((u128::MAX, 0), |(least, greatest), tenth| {
            (least.min(*tenth), greatest.max(*tenth))
        });
    let (share, of) = (u128::from(given.share.0), u128::from(given.share.1));
    if of * (greatest - least) > share * per_s {
        reasons.push(format!(
            "the tenths differ by {} bytes a second, more than {share}/{of} of the part's rate of {per_s}",
            greatest - least
        ));
    }
    let reaches = |tenth: u128| mix.reaches(tenth, given.peak_bits);
    if !reaches(least) && reaches(greatest) {
        reasons.push(format!(
            "the tenths straddle the threshold of {} bytes a second, rounded down: the least, {least}, \
             stands under it and the greatest, {greatest}, at or above it",
            mix.carried(given.peak_bits) / 2
        ));
    }
    if !reasons.is_empty() {
        return Err(reasons);
    }
    Ok(match reaches(least) {
        true => Regime::Peak,
        false => Regime::Baseline,
    })
}

#[cfg(test)]
#[path = "allowance_tests.rs"]
pub(crate) mod tests;
