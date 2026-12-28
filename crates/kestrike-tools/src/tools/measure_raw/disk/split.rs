//! `Split` describes a workload's request-size distribution and payload fraction.

use crate::measure::fio;
use crate::measure::workload::Workload;

/// `shares` holds each request size with its percent of the requests. `payload` is the fraction of
/// the requested bytes that the workload's objects occupy.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Split {
    pub(super) sha256: String,
    pub(super) shares: Vec<(u64, u64)>,
    pub(super) blocks: Vec<(&'static str, String)>,
    payload: f64,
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
        let (mut payload, mut moved) = (0.0, 0.0);
        for &(size, percent) in &shares {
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
            payload += percent as f64 * bytes / weight;
            moved += percent as f64 * size as f64;
        }
        Ok(Split {
            sha256: workload.sha256().to_owned(),
            shares,
            blocks,
            payload: payload / moved,
        })
    }

    pub(super) fn moved(&self, payload: u64) -> u64 {
        (payload as f64 / self.payload).ceil() as u64
    }

    pub(super) fn payload(&self, bytes_per_s: u64) -> u64 {
        (bytes_per_s as f64 * self.payload).round() as u64
    }
}

#[cfg(test)]
#[path = "split_tests.rs"]
mod tests;
