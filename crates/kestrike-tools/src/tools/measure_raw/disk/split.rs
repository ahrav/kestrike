//! `Split` describes a workload's request-size distribution and payload fraction.

use crate::measure::fio;
use crate::measure::workload::Workload;

/// `shares` holds each request size with its percent of the requests. `payloads` holds, for each of
/// those sizes, the mean object bytes in a request of that size.
#[derive(Debug)]
pub(super) struct Split {
    pub(super) sha256: String,
    pub(super) shares: Vec<(u64, u64)>,
    pub(super) blocks: Vec<(&'static str, String)>,
    payloads: Vec<f64>,
}

impl Split {
    pub(super) fn of(bytes: &[u8]) -> Result<Split, String> {
        let workload = Workload::read(bytes).map_err(|refusal| refusal.to_string())?;
        let job = fio::job_file(&workload).map_err(|refusal| refusal.to_string())?;
        let stated = job.lines().find_map(|line| line.strip_prefix("bssplit="));
        let share = |text: &str| {
            let (size, percent) = text.split_once('/')?;
            Some((size.parse().ok()?, percent.parse().ok()?))
        };
        let shares = stated.and_then(|text| text.split(':').map(share).collect());
        let shares: Vec<(u64, u64)> = shares.ok_or("its job file holds no split that reads")?;
        let mut blocks = vec![("bssplit", stated.unwrap_or_default().to_owned())];
        if job.lines().any(|line| line == "bs_unaligned=1") {
            blocks.push(("bs_unaligned", "1".to_owned()));
        }
        let payload = |&(size, _): &(u64, u64)| {
            // An object takes the smallest size that holds it.
            let below = shares
                .iter()
                .map(|share| share.0)
                .filter(|other| *other < size);
            let below = below.max().unwrap_or(0);
            let classes = workload.object_bytes().iter().zip(workload.weights());
            let held = classes.filter(|(bytes, _)| **bytes > below && **bytes <= size);
            let (bytes, weight) = held.fold((0.0, 0.0), |(bytes, weight), (each, share)| {
                let share = *share as f64;
                (bytes + *each as f64 * share, weight + share)
            });
            bytes / weight
        };
        Ok(Split {
            sha256: workload.sha256().to_owned(),
            payloads: shares.iter().map(payload).collect(),
            shares,
            blocks,
        })
    }

    pub(super) fn largest(&self) -> u64 {
        self.shares.iter().map(|share| share.0).max().unwrap_or(0)
    }

    pub(super) fn smallest(&self) -> u64 {
        self.shares.iter().map(|share| share.0).min().unwrap_or(1)
    }

    pub(super) fn region(&self, drawn: bool) -> u64 {
        let (largest, smallest) = (u128::from(self.largest()), u128::from(self.smallest()));
        let forced = largest.saturating_sub(1) / smallest;
        let parts = match drawn {
            true => (fio::PERCENT * forced).max(fio::SPAN_PARTS),
            false => 1,
        };
        u64::try_from(largest.saturating_mul(parts)).unwrap_or(u64::MAX)
    }

    fn mixed(&self) -> (f64, f64) {
        let shares = self.shares.iter().zip(&self.payloads);
        shares.fold((0.0, 0.0), |(payload, whole), (share, each)| {
            let (size, percent) = (share.0 as f64, share.1 as f64);
            (payload + percent * each, whole + percent * size)
        })
    }

    pub(super) fn moved(&self, payload: u64) -> u64 {
        let (held, whole) = self.mixed();
        (payload as f64 * whole / held).ceil() as u64
    }

    /// `moved` holds one rate in bytes a second for each entry of `shares`, in that order, or the one
    /// rate of a job that drew its sizes by `shares`.
    pub(super) fn payload(&self, moved: &[u64]) -> u64 {
        let shares = self.shares.iter().zip(&self.payloads);
        let payload: f64 = match moved {
            &[drawn] if self.shares.len() > 1 => {
                let (payload, whole) = self.mixed();
                drawn as f64 * payload / whole
            }
            each => each
                .iter()
                .zip(shares)
                .map(|(moved, (share, payload))| *moved as f64 * payload / share.0 as f64)
                .sum(),
        };
        payload.round() as u64
    }
}

#[cfg(test)]
#[path = "split_tests.rs"]
mod tests;
