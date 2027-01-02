//! Display text for one snapshot: every string the views can show is made
//! display text once, and each operand of a command or a copy that changed is
//! recorded by its place, so a view can tell that its display form is not the
//! value a command needs. Job rows are first scanned read-only on up to
//! [`parallel::THREADS`] threads; the jobs the scan finds holding a control
//! character are rewritten with `text::sanitize`. `job_texts` is the one list
//! of a job's display strings that both the scan and the rewrite visit.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::parallel;
use crate::signals::{JOBS_PER_THREAD, Signal};
use crate::snapshot::{AttemptRow, Finish, Held, Job, Settled, Sim, Snapshot};
use crate::tui::text::{clean, is_clean};

/// Calls `$visit` on every string of `$job` the views can show. `$job` is a
/// `&Job` or a `&mut Job`, and `$visit` takes a `&String` or a
/// `&mut String` to match.
macro_rules! job_texts {
    ($job:expr, $visit:expr) => {{
        let Job {
            id,
            held,
            profile,
            campaign,
            build,
            class,
            variant,
            result,
            attempts,
            attempts_held,
            ..
        } = $job;
        let visit = &mut $visit;
        for text in [id, profile, campaign, build, variant] {
            visit(text);
        }
        for text in [held, class].into_iter().flatten() {
            visit(text);
        }
        if let Some(Settled { class, held, .. }) = result {
            for text in [class, held].into_iter().flatten() {
                visit(text);
            }
        }
        if let Some(Held { held: Some(text) }) = attempts_held {
            visit(text);
        }
        for AttemptRow {
            entry,
            attempt,
            finding,
            held,
            finished,
            sim,
            ..
        } in attempts
        {
            for text in [entry, attempt, finding, held].into_iter().flatten() {
                visit(text);
            }
            if let Some(Finish { class, binding, .. }) = finished {
                visit(class);
                visit(binding);
            }
            if let Some(Sim {
                class,
                command,
                reason,
                terminal,
                cause,
                identity,
                ledger,
                unsuccessful,
                held,
                ..
            }) = sim
            {
                for text in [
                    class,
                    command,
                    reason,
                    terminal,
                    cause,
                    identity,
                    ledger,
                    unsuccessful,
                    held,
                ]
                .into_iter()
                .flatten()
                {
                    visit(text);
                }
            }
        }
    }};
}

/// The indices, ascending, of the jobs holding a display string that
/// sanitizing would change; read on up to [`parallel::THREADS`] threads.
pub(super) fn unclean_jobs(jobs: &[Job]) -> Vec<usize> {
    let runs = parallel::runs(jobs, JOBS_PER_THREAD, |run| {
        let unclean: Vec<usize> = run
            .iter()
            .enumerate()
            .filter(|(_, job)| {
                let mut unclean = false;
                job_texts!(*job, |text: &String| unclean |= !is_clean(text));
                unclean
            })
            .map(|(index, _)| index)
            .collect();
        (run.len(), unclean)
    });
    let mut offset = 0;
    let mut unclean = Vec::new();
    for (len, run) in runs {
        unclean.extend(run.into_iter().map(|index| offset + index));
        offset += len;
    }
    unclean
}

/// The operands of a copy and of a shown command that differ from the value
/// fetched, because sanitizing changed that very text. Each is named by its
/// place, since another text can read like a clean one once it is sanitized.
/// A finding that another one reads like then is noted as well: the row of a
/// finding is found by its display form, so the two share the first one's row.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Altered {
    /// Whether the state path is one.
    pub(crate) state: bool,
    /// The indices in `snapshot.jobs` of the jobs whose id is one.
    pub(crate) jobs: BTreeSet<usize>,
    /// The display form of each profile name that is one. Names that read
    /// alike share their rows on Profiles, so a row has no name of its own.
    pub(crate) profiles: BTreeSet<String>,
    /// The indices of the signals of which a subject is one.
    pub(crate) signals: BTreeSet<usize>,
    /// The findings of the failure groups that are one, each by the index of
    /// its group and its index in the group's `findings`.
    pub(crate) findings: BTreeSet<(usize, usize)>,
}

impl Altered {
    /// Whether a command for the finding at `finding` of the group at `group`
    /// takes an altered operand.
    pub(crate) fn command(&self, group: usize, finding: usize) -> bool {
        self.state || self.findings.contains(&(group, finding))
    }
}

/// Sanitizes every string the views can show in `snapshot` and `signals`
/// and returns the operands that it changed.
/// `unclean` holds the [`unclean_jobs`] of `snapshot.jobs`; every other
/// job's strings already are display text.
pub(super) fn sanitize(
    snapshot: &mut Snapshot,
    signals: &mut [Signal],
    unclean: &[usize],
) -> Altered {
    let mut altered = Altered::default();
    for &index in unclean {
        let job = &mut snapshot.jobs[index];
        if clean(&mut job.id) {
            altered.jobs.insert(index);
        }
        if clean(&mut job.profile) {
            altered.profiles.insert(job.profile.clone());
        }
        job_texts!(job, |text: &mut String| clean(text));
    }
    sanitize_snapshot(snapshot, &mut altered);
    for (index, signal) in signals.iter_mut().enumerate() {
        clean(&mut signal.title);
        clean(&mut signal.detail);
        for subject in &mut signal.subjects {
            if clean(subject) {
                altered.signals.insert(index);
            }
        }
    }
    altered
}

fn clean_all<'a>(texts: impl IntoIterator<Item = &'a mut String>) {
    for text in texts {
        clean(text);
    }
}

/// Every string the views can show from `snapshot` outside its job rows,
/// made display text, with the operands among them noted in `altered`.
fn sanitize_snapshot(snapshot: &mut Snapshot, altered: &mut Altered) {
    altered.state = clean(&mut snapshot.state);
    if let Some(held) = snapshot.config.as_mut().and_then(|row| row.held.as_mut()) {
        clean(held);
    }
    let variants = std::mem::take(&mut snapshot.variants);
    snapshot.variants = variants
        .into_iter()
        .map(|(mut name, counts)| {
            clean(&mut name);
            let counts = counts
                .into_iter()
                .map(|(mut key, value)| {
                    clean(&mut key);
                    (key, value)
                })
                .collect();
            (name, counts)
        })
        .collect();
    let mut changed = BTreeSet::new();
    for row in &mut snapshot.findings {
        if clean(&mut row.id) {
            changed.insert(row.id.clone());
        }
        clean_all(row.held.as_mut());
        for value in row
            .verified
            .iter_mut()
            .chain(row.triage.iter_mut())
            .chain(row.dispositions.iter_mut())
        {
            sanitize_value(value);
        }
    }
    clean_all(&mut snapshot.release_blockers);
    if let Some(lock) = &mut snapshot.lock {
        clean_all(lock.unknown.as_mut());
        for holder in lock.holders.iter_mut().flatten() {
            clean(&mut holder.mode);
            clean_all(holder.command.as_mut());
        }
    }
    for (row, group) in snapshot.failure_groups.iter_mut().enumerate() {
        clean(&mut group.kind);
        clean_all(group.identity.as_mut());
        clean_all(group.cause.as_mut());
        clean_all(group.place.as_mut());
        clean_all(group.build.as_mut());
        clean_all(group.reason.as_mut());
        for (index, id) in group.findings.iter_mut().enumerate() {
            if clean(id) || changed.contains(id) {
                altered.findings.insert((row, index));
            }
        }
        clean_all(&mut group.profiles);
    }
}

fn sanitize_value(value: &mut Value) {
    match value {
        Value::String(text) => {
            clean(text);
        }
        Value::Array(items) => {
            for item in items {
                sanitize_value(item);
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                sanitize_value(item);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A job with a value in every display string, each one clean.
    fn full_job() -> serde_json::Value {
        json!({
            "id": "j", "held": "h", "profile": "p", "campaign": "c", "build": "b", "class": "k",
            "variant": "v", "state": "settled",
            "result": {"attempt": 1, "class": "pass", "held": "rh"},
            "attempts_held": {"held": "hh"},
            "attempts": [{
                "number": 1, "entry": "e", "attempt": "a", "finding": "f", "held": "ah",
                "finished": {"class": "fc", "binding": "fb"},
                "sim": {"class": "sc", "command": "sm", "reason": "sr", "terminal": "st",
                        "cause": "sx", "identity": "si", "ledger": "sl", "unsuccessful": "su",
                        "held": "sh"},
            }],
        })
    }

    /// Every display string of a job, one at a time, makes the scan flag
    /// that job and only it, and sanitizing the flagged job leaves each of
    /// its strings clean, in the rewritten form. The id and the profile name
    /// are operands of `y`, and no other string of a job is noted as one.
    #[test]
    fn the_scan_flags_a_control_character_in_every_display_string_of_a_job() {
        let paths: [&[&str]; 25] = [
            &["id"],
            &["held"],
            &["profile"],
            &["campaign"],
            &["build"],
            &["class"],
            &["variant"],
            &["result", "class"],
            &["result", "held"],
            &["attempts_held", "held"],
            &["attempts", "0", "entry"],
            &["attempts", "0", "attempt"],
            &["attempts", "0", "finding"],
            &["attempts", "0", "held"],
            &["attempts", "0", "finished", "class"],
            &["attempts", "0", "finished", "binding"],
            &["attempts", "0", "sim", "class"],
            &["attempts", "0", "sim", "command"],
            &["attempts", "0", "sim", "reason"],
            &["attempts", "0", "sim", "terminal"],
            &["attempts", "0", "sim", "cause"],
            &["attempts", "0", "sim", "identity"],
            &["attempts", "0", "sim", "ledger"],
            &["attempts", "0", "sim", "unsuccessful"],
            &["attempts", "0", "sim", "held"],
        ];
        for path in paths {
            let mut dirty = full_job();
            let mut field = &mut dirty;
            for step in path {
                field = match step.parse::<usize>() {
                    Ok(index) => &mut field[index],
                    Err(_) => &mut field[*step],
                };
            }
            *field = json!("x\ty\u{1b}");
            let jobs: Vec<Job> = [full_job(), dirty, full_job()]
                .into_iter()
                .map(|job| serde_json::from_value(job).unwrap())
                .collect();
            assert_eq!(unclean_jobs(&jobs), [1], "{path:?}");
            let mut snapshot = crate::state::tests::parsed(json!({ "jobs": [] }));
            snapshot.jobs = jobs;
            let altered = sanitize(&mut snapshot, &mut [], &[1]);
            let mut wanted = Altered::default();
            if path == ["id"] {
                wanted.jobs.insert(1);
            }
            if path == ["profile"] {
                wanted.profiles.insert("x       y\\u{1b}".to_owned());
            }
            assert_eq!(altered, wanted, "{path:?}");
            let shown = format!("{:?}", snapshot.jobs[1]);
            assert!(shown.contains(r"x       y\\u{1b}"), "{path:?}: {shown}");
            assert!(unclean_jobs(&snapshot.jobs).is_empty(), "{path:?}");
        }
    }

    #[test]
    fn a_control_character_in_a_failure_group_place_build_or_reason_is_made_display_text() {
        for field in ["place", "build", "reason"] {
            let mut group = json!({
                "kind": "panic", "identity": null, "cause": "c", "place": "p", "build": "b",
                "reason": "r",
                "findings": ["a-0001"], "profiles": ["get"], "runs": [0], "unresolved": 1,
            });
            group[field] = json!("x\ty\u{1b}");
            let mut snapshot = crate::state::tests::parsed(json!({ "failure_groups": [group] }));
            let altered = sanitize(&mut snapshot, &mut [], &[]);
            assert_eq!(altered, Altered::default(), "{field}");
            let shown = &snapshot.failure_groups[0];
            let texts = [
                shown.place.as_deref(),
                shown.build.as_deref(),
                shown.reason.as_deref(),
            ];
            assert!(
                texts.contains(&Some("x       y\\u{1b}")) && !texts.contains(&Some("x\ty\u{1b}")),
                "{field}: {texts:?}"
            );
        }
    }

    /// Indices count from the start of the whole job array across the runs
    /// the scan reads on separate threads.
    #[test]
    fn the_scan_returns_indices_into_the_whole_array_across_its_runs() {
        let count = 5 * JOBS_PER_THREAD + 3;
        let dirty = [0, JOBS_PER_THREAD + 1, 3 * JOBS_PER_THREAD - 1, count - 1];
        let jobs: Vec<Job> = (0..count)
            .map(|index| Job {
                id: format!("{index}"),
                profile: if dirty.contains(&index) {
                    "a\u{7}".into()
                } else {
                    "a".into()
                },
                ..Job::default()
            })
            .collect();
        assert_eq!(unclean_jobs(&jobs), dirty);
    }
}
