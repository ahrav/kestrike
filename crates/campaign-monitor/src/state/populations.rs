//! The (campaign, profile, build, variant) population of every job in one
//! snapshot. Populations are numbered in (profile, campaign, build,
//! variant) order, so comparing two jobs' numbers compares those names, and
//! `rank` numbers them by (profile, campaign) alone, equal for populations
//! that differ only in build or variant.

use std::collections::HashMap;

use crate::parallel;
use crate::signals::JOBS_PER_THREAD;
use crate::snapshot::Job;

/// A population's names in numbering order: profile, campaign, build,
/// variant.
type Names<'a> = (&'a str, &'a str, &'a str, &'a str);

fn names(job: &Job) -> Names<'_> {
    (&job.profile, &job.campaign, &job.build, &job.variant)
}

/// `of` maps each job to its population. In the other direction, `starts`
/// gives the offset in `members` of each population's ascending job indices.
/// Every population has a first member that carries its names. `rank` holds
/// each population's (profile, campaign) rank.
#[derive(Debug, Default)]
pub(crate) struct Populations {
    of: Vec<u32>,
    starts: Vec<usize>,
    members: Vec<u32>,
    rank: Vec<u32>,
}

impl Populations {
    /// Numbers the populations of `jobs`, on up to
    /// [`parallel::THREADS`] threads.
    pub(crate) fn new(jobs: &[Job]) -> Self {
        let parts = parallel::runs(jobs, JOBS_PER_THREAD, |run| {
            let mut seen: HashMap<Names, u32> = HashMap::new();
            let mut distinct = Vec::new();
            let of: Vec<u32> = run
                .iter()
                .map(|job| {
                    *seen.entry(names(job)).or_insert_with_key(|key| {
                        distinct.push(*key);
                        number(distinct.len() - 1)
                    })
                })
                .collect();
            (distinct, of)
        });
        let mut all: Vec<Names> = parts
            .iter()
            .flat_map(|(distinct, _)| distinct.iter().copied())
            .collect();
        all.sort_unstable();
        all.dedup();
        let mut of = Vec::with_capacity(jobs.len());
        for (distinct, local) in &parts {
            let global: Vec<u32> = distinct
                .iter()
                .map(|key| number(all.binary_search(key).expect("every key was collected")))
                .collect();
            of.extend(local.iter().map(|&local| global[local as usize]));
        }
        let (starts, members) = group_members(&of, all.len());
        let mut rank = Vec::with_capacity(all.len());
        let mut current = 0;
        for (index, key) in all.iter().enumerate() {
            if index > 0 && (all[index - 1].0, all[index - 1].1) != (key.0, key.1) {
                current += 1;
            }
            rank.push(current);
        }
        Self {
            of,
            starts,
            members,
            rank,
        }
    }

    /// The (profile, campaign) rank of the job at `job`: jobs compare by
    /// rank as they compare by profile, then campaign.
    pub(crate) fn rank(&self, job: usize) -> u32 {
        self.rank[self.of[job] as usize]
    }

    /// The population number of the job at `job`.
    pub(crate) fn of(&self, job: usize) -> usize {
        self.of[job] as usize
    }

    /// `test` asked of each population's names, by population number, as
    /// carried by the population's first job in `jobs`, the slice these
    /// populations were numbered from.
    pub(crate) fn tested(&self, jobs: &[Job], test: impl Fn(&Job) -> bool) -> Vec<bool> {
        self.starts
            .iter()
            .map(|&start| test(&jobs[self.members[start] as usize]))
            .collect()
    }

    /// Members of the exact (profile, campaign, build, variant) population,
    /// in job order. `jobs` is the slice these populations were numbered from.
    pub(crate) fn members(&self, jobs: &[Job], wanted: Names<'_>) -> &[u32] {
        let Ok(row) = self
            .starts
            .binary_search_by(|&start| names(&jobs[self.members[start] as usize]).cmp(&wanted))
        else {
            return &[];
        };
        let end = self
            .starts
            .get(row + 1)
            .copied()
            .unwrap_or(self.members.len());
        &self.members[self.starts[row]..end]
    }
}

/// Prefix sums give the end of each population's row. Filling from the
/// last job back turns those ends into starts and leaves each row in job order.
fn group_members(of: &[u32], populations: usize) -> (Vec<usize>, Vec<u32>) {
    let mut offsets = vec![0; populations];
    for &population in of {
        offsets[population as usize] += 1;
    }
    let mut end = 0;
    for offset in &mut offsets {
        end += *offset;
        *offset = end;
    }
    let mut members = vec![0; of.len()];
    for (index, &population) in of.iter().enumerate().rev() {
        let offset = &mut offsets[population as usize];
        *offset -= 1;
        members[*offset] = number(index);
    }
    (offsets, members)
}

fn number(index: usize) -> u32 {
    u32::try_from(index).expect("job and population indices fit in u32")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(profile: &str, campaign: &str, build: &str, variant: &str) -> Job {
        Job {
            profile: profile.into(),
            campaign: campaign.into(),
            build: build.into(),
            variant: variant.into(),
            ..Job::default()
        }
    }

    /// Ranks tie on build and variant; membership distinguishes all four names
    /// and keeps the original job order across thread partitions.
    #[test]
    fn ranks_and_population_members_match_the_job_rows_across_partitions() {
        let names = [
            ("b", "c1", "", "v"),
            ("a", "c2", "", "v"),
            ("a", "c1", "x", "v"),
            ("a", "c1", "", "w"),
            ("b", "c0", "", "v"),
            ("a", "c1", "", "v"),
        ];
        let jobs: Vec<Job> = (0..4 * JOBS_PER_THREAD)
            .map(|n| {
                let (p, c, b, v) = names[n % names.len()];
                job(p, c, b, v)
            })
            .collect();
        let populations = Populations::new(&jobs);
        let probes: Vec<usize> = [0, JOBS_PER_THREAD + 3, 3 * JOBS_PER_THREAD + 1]
            .into_iter()
            .flat_map(|start| start..start + names.len())
            .collect();
        for &left in &probes {
            for &right in &probes {
                let key = |n: usize| (jobs[n].profile.as_str(), jobs[n].campaign.as_str());
                assert_eq!(
                    populations.rank(left).cmp(&populations.rank(right)),
                    key(left).cmp(&key(right)),
                    "{left} {right}"
                );
            }
        }
        let chosen = populations.tested(&jobs, |job| job.profile == "a" && job.campaign == "c1");
        for (n, job) in jobs.iter().enumerate() {
            assert_eq!(
                chosen[populations.of(n)],
                job.profile == "a" && job.campaign == "c1"
            );
        }
        for (p, c, b, v) in names.into_iter().chain([("a", "c1", "absent", "v")]) {
            let expected: Vec<u32> = jobs
                .iter()
                .enumerate()
                .filter(|(_, job)| {
                    job.campaign == c && job.profile == p && job.build == b && job.variant == v
                })
                .map(|(index, _)| index as u32)
                .collect();
            assert_eq!(populations.members(&jobs, (p, c, b, v)), expected);
        }
    }
}
