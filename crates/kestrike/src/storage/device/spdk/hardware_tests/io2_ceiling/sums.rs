//! The two sums that bring a raw rate to body bytes a second.

use super::super::cell::inputs::Workload;

/// The block of the tools' raw jobs, which round each class's body up to whole blocks of this length.
const RAW_BLOCK: u64 = 4096;

/// Over a kind's classes at their weights, the bytes of the bodies and of their whole blocks. A row of the cache counts the first and fio counts the second.
#[derive(Clone, Copy)]
pub(super) struct Sums {
    bodies: u64,
    /// Above 0, so that a rate divides by it.
    blocks: u64,
}

impl Sums {
    /// The sums over `classes`, each a body's bytes with its weight. `None` where a sum passes `u64`, where no body above 0 bytes has a weight, or where the classes of one whole-block length hold no whole percent of the weights: the tools take each length's share in whole percents, so at other weights the raw jobs draw another mix.
    pub(super) fn of(classes: &[(u64, u64)]) -> Option<Self> {
        let (mut bodies, mut blocks, mut weights) = (0u64, 0u64, 0u64);
        let mut lengths: Vec<(u64, u64)> = Vec::new();
        for &(body, weight) in classes {
            let whole = body.div_ceil(RAW_BLOCK).checked_mul(RAW_BLOCK)?;
            bodies = bodies.checked_add(body.checked_mul(weight)?)?;
            blocks = blocks.checked_add(whole.checked_mul(weight)?)?;
            weights = weights.checked_add(weight)?;
            match lengths.iter_mut().find(|(length, _)| *length == whole) {
                Some((_, shared)) => *shared += weight,
                None => lengths.push((whole, weight)),
            }
        }
        if blocks == 0 {
            return None;
        }
        let whole_percents = (lengths.iter())
            .all(|&(_, shared)| u128::from(shared) * 100 % u128::from(weights) == 0);
        whole_percents.then_some(Self { bodies, blocks })
    }

    /// The sums over the class table of `workload`.
    pub(super) fn of_workload(workload: &Workload) -> Option<Self> {
        let classes: Vec<(u64, u64)> = (workload.classes().iter().zip(workload.weights()))
            .map(|(class, &weight)| (class.body as u64, weight))
            .collect();
        Self::of(&classes)
    }

    /// The bytes of the bodies and then those of their whole blocks.
    pub(super) fn both(&self) -> (u64, u64) {
        (self.bodies, self.blocks)
    }

    /// `rate`, whole-block bytes a second, in body bytes a second, rounded down.
    pub(super) fn in_body_bytes(&self, rate: u64) -> u64 {
        let bodies = u128::from(rate) * u128::from(self.bodies) / u128::from(self.blocks);
        u64::try_from(bodies).unwrap_or(u64::MAX)
    }
}
