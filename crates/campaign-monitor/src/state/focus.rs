//! Drill-down: the job set Enter opens from a profile, signal or failure
//! group, the Jobs filter it replaces, and the back stack, at most
//! `BACK_DEPTH` deep, that `^o` returns through.

use std::collections::BTreeSet;

use super::nav::Mark;
use super::search::JobQuery;
use super::{App, Tab};
use crate::snapshot::{FailureGroup, JobState};
use crate::tui::text::prefix;

/// Back-stack entries kept; a deeper drill-down drops the oldest.
pub(super) const BACK_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobFilter {
    /// Jobs whose outcome has a failure domain or that a signal names.
    Problems,
    All,
    /// Every job not yet settled, held rows included.
    Unsettled,
}

impl JobFilter {
    pub fn name(self) -> &'static str {
        match self {
            Self::Problems => "problems",
            Self::All => "all",
            Self::Unsettled => "unsettled",
        }
    }

    pub(super) fn next(self) -> Self {
        match self {
            Self::Problems => Self::All,
            Self::All => Self::Unsettled,
            Self::Unsettled => Self::Problems,
        }
    }
}

/// The item a drill-down opened, resolved to its jobs on every snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Profile {
        campaign: String,
        profile: String,
        build: String,
        variant: String,
    },
    /// A signal, by [`Signal::key`], which can change with its `subjects`,
    /// and its detector. A failure group's signal keeps the key of its `group`.
    Signal {
        key: String,
        detector: &'static str,
        group: Option<String>,
        subjects: Vec<String>,
    },
    /// A failure group, by [`crate::snapshot::FailureGroup::key`].
    Group { key: String },
}

/// The job set Enter opened from a profile, signal or failure group. While
/// set it replaces the Jobs filter, and each snapshot re-resolves `jobs`
/// from the target, so jobs that join or leave the target follow it. `f`
/// clears it, as does Esc on Jobs once the Jobs query is empty; `^o`
/// restores the focus that was active before the drill-down. The Jobs
/// title shows `label` after the row count; a signal's or a group's `label`
/// names it as the snapshot that `jobs` comes from does.
#[derive(Debug, Clone)]
pub struct Focus {
    pub(crate) label: String,
    target: Target,
    pub(crate) jobs: BTreeSet<String>,
}

fn group_label(group: &FailureGroup) -> String {
    format!("{} in {}", group.kind, group.profiles.join(","))
}

/// A drill-down's return point: the tab left, its selected item, and the
/// focus active before the drill-down. A signal's key, which `mark` holds,
/// can change with its subjects, so a return point on Signals also keeps
/// the focus the drill-down opened: `signal` is resolved at each snapshot
/// shown, also once `f` or Esc has cleared the active focus.
#[derive(Debug)]
pub(super) struct Back {
    pub(super) tab: Tab,
    pub(super) mark: Mark,
    pub(super) signal: Option<Focus>,
    pub(super) focus: Option<Focus>,
}

impl App {
    /// Whether `^o` has a drill-down to return from.
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Whether Enter on the selected row opens jobs.
    pub fn can_drill(&self) -> bool {
        let Some(d) = self.derived() else {
            return false;
        };
        match self.tab {
            Tab::Profiles => self.selected() < d.matrix.rows.len(),
            Tab::Signals | Tab::Findings => d.drillable[self.tab.index()]
                .get(self.selected())
                .copied()
                .unwrap_or(false),
            Tab::Overview | Tab::Jobs => false,
        }
    }

    /// Resolves the active focus and every focus on the back stack against
    /// the snapshot shown. Each snapshot that is shown has to pass through
    /// here: where a signal's key is gone, the jobs of the last match, or the
    /// key or the findings of a failure group, choose the row that takes its
    /// place.
    ///
    /// At most `2 * BACK_DEPTH + 1` focuses are resolved. A match copies its
    /// job ids and its subjects. A signal whose key is gone first marks each
    /// focused job once, in a mask over the snapshot's jobs, so no focused job
    /// is looked up again at each signal. The jobs that its detector's signals
    /// name are still read, each signal's list once, up to the first marked
    /// job.
    pub(super) fn refocus_all(&mut self) {
        let mut active = self.focus.take();
        let mut back = std::mem::take(&mut self.back);
        let saved = back
            .iter_mut()
            .flat_map(|back| back.focus.iter_mut().chain(&mut back.signal));
        for focus in saved.chain(&mut active) {
            self.refocus(focus);
        }
        self.back = back;
        self.focus = active;
    }

    /// Resolves `focus` against the snapshot shown: its jobs, the label of a
    /// signal or a group, and a signal's key. Where a signal's key is gone, its
    /// [successor](Derived::successor) by the last match takes its place; where
    /// there is none, the focus keeps its key, its label and its jobs.
    fn refocus(&self, focus: &mut Focus) {
        let Some(d) = self.derived() else {
            return;
        };
        if let Target::Signal {
            key,
            detector,
            group,
            subjects,
        } = &mut focus.target
        {
            let keys = &d.keys[Tab::Signals.index()];
            let row = keys
                .iter()
                .position(|row| row == key)
                .or_else(|| d.successor(detector, group.as_ref(), subjects, &focus.jobs));
            let Some(row) = row else {
                return;
            };
            key.clone_from(&keys[row]);
            *group = d.group_key(&d.signals[row]).cloned();
            subjects.clone_from(&d.signals[row].subjects);
            focus.label.clone_from(&d.signals[row].title);
        }
        if let Target::Group { key } = &focus.target {
            let keys = &d.keys[Tab::Findings.index()];
            if let Some(row) = keys.iter().position(|row| row == key) {
                focus.label = group_label(&d.snapshot.failure_groups[row]);
            }
        }
        if let Some(jobs) = self.resolve(&focus.target) {
            focus.jobs = jobs;
        }
    }

    pub(super) fn relist(&mut self) {
        let Some(d) = self.derived.clone() else {
            self.listed.clear();
            self.listed_query = self.searches[Tab::Jobs.index()].to_lowercase();
            return;
        };
        let snapshot = &d.snapshot;
        let mut query = JobQuery::new(&self.searches[Tab::Jobs.index()], &d);
        let focused = self.focus.as_ref().map(|focus| d.job_mask(&focus.jobs));
        let mut listed: Vec<usize> = d
            .order
            .iter()
            .map(|&index| index as usize)
            .filter(|&index| match (&focused, self.filter) {
                (Some(focused), _) => focused[index],
                (None, JobFilter::All) => true,
                (None, JobFilter::Problems) => {
                    d.outcomes[index].domain.is_some() || d.flags[index].is_some()
                }
                (None, JobFilter::Unsettled) => snapshot.jobs[index].state != JobState::Settled,
            })
            .collect();
        query.retain(&mut listed);
        self.listed = listed;
        self.listed_query = query.query;
        self.selections[Tab::Jobs.index()] =
            self.selections[Tab::Jobs.index()].min(self.listed.len().saturating_sub(1));
    }

    /// The jobs `target` names in the snapshot shown, or `None` when the
    /// target's signal or group matches no row.
    pub(super) fn resolve(&self, target: &Target) -> Option<BTreeSet<String>> {
        let d = self.derived()?;
        let snapshot = &d.snapshot;
        match target {
            Target::Profile {
                campaign,
                profile,
                build,
                variant,
            } => Some(
                d.populations
                    .jobs(&snapshot.jobs, |job| {
                        job.campaign == *campaign
                            && job.profile == *profile
                            && job.build == *build
                            && job.variant == *variant
                    })
                    .map(|index| snapshot.jobs[index].id.clone())
                    .collect(),
            ),
            Target::Signal { key, .. } => {
                let index = d.keys[Tab::Signals.index()]
                    .iter()
                    .position(|candidate| candidate == key)?;
                Some(
                    d.named[index]
                        .iter()
                        .map(|&job| snapshot.jobs[job].id.clone())
                        .collect(),
                )
            }
            Target::Group { key } => {
                let index = d.keys[Tab::Findings.index()]
                    .iter()
                    .position(|candidate| candidate == key)?;
                Some(d.group_jobs(&snapshot.failure_groups[index]))
            }
        }
    }

    pub(super) fn drill(&mut self) -> Result<(), &'static str> {
        let Some(d) = self.derived.clone() else {
            return Err("no snapshot yet");
        };
        let selected = self.selected();
        let found = match self.tab {
            Tab::Profiles => d.matrix.rows.get(selected).map(|row| {
                let build = if row.build.is_empty() {
                    String::new()
                } else {
                    format!(" {}", row.build)
                };
                (
                    format!(
                        "{} {}{build} {}",
                        row.campaign,
                        row.profile,
                        prefix(&row.variant, usize::from(crate::view::VARIANT_WIDTH))
                    ),
                    Target::Profile {
                        campaign: row.campaign.clone(),
                        profile: row.profile.clone(),
                        build: row.build.clone(),
                        variant: row.variant.clone(),
                    },
                )
            }),
            Tab::Signals => d.signals.get(selected).map(|signal| {
                (
                    signal.title.clone(),
                    Target::Signal {
                        key: d.keys[Tab::Signals.index()][selected].clone(),
                        detector: signal.detector,
                        group: d.group_key(signal).cloned(),
                        subjects: signal.subjects.clone(),
                    },
                )
            }),
            Tab::Findings => self.groups().get(selected).map(|group| {
                (
                    group_label(group),
                    Target::Group {
                        key: d.keys[Tab::Findings.index()][selected].clone(),
                    },
                )
            }),
            Tab::Overview | Tab::Jobs => None,
        };
        let Some((label, target)) = found else {
            return Err("no row is selected");
        };
        let jobs = self.resolve(&target).unwrap_or_default();
        if jobs.is_empty() {
            return Err("the selected row names no job in this snapshot");
        }
        if self.back.len() == BACK_DEPTH {
            self.back.remove(0);
        }
        let opened = Focus {
            label,
            target,
            jobs,
        };
        let back = Back {
            tab: self.tab,
            mark: self.mark(self.tab),
            signal: (self.tab == Tab::Signals).then(|| opened.clone()),
            focus: self.focus.take(),
        };
        self.back.push(back);
        self.focus = Some(opened);
        self.tab = Tab::Jobs;
        self.relist_from_top();
        Ok(())
    }

    pub(super) fn relist_from_top(&mut self) {
        self.selections[Tab::Jobs.index()] = 0;
        self.relist();
    }

    /// Relists Jobs after a focus change, keeping the selected job selected
    /// while it is still listed.
    pub(super) fn relist_keeping(&mut self) {
        let kept = self.mark(Tab::Jobs);
        self.relist();
        let row = self.locate(Tab::Jobs, &kept);
        self.selections[Tab::Jobs.index()] = row.min(self.listed.len().saturating_sub(1));
    }

    pub(super) fn go_back(&mut self) {
        let Some(mut back) = self.back.pop() else {
            return;
        };
        if let Some(Focus {
            target: Target::Signal { key, .. },
            ..
        }) = back.signal
        {
            back.mark.identity = Some(key);
        }
        self.focus = back.focus;
        self.relist_keeping();
        self.tab = back.tab;
        let row = self.locate(back.tab, &back.mark);
        self.select(row);
    }
}
