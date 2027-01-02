//! How a poller result reaches the screen: a snapshot swaps in whole, and
//! the shown age counts from the moment its fetch returned, or for a saved
//! snapshot from its observation where that is longer ago.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{App, Mark, Tab};
use crate::poll::{Fetch, poll_wait};
use crate::state::derived::Derived;

impl App {
    /// Takes the end of a fetch that returned at `completed`, which answers a
    /// refresh asked for before it. The run loop calls this once for each fetch,
    /// in the order of its messages: [`App::apply`] installs the snapshot with
    /// the frame that shows it, and a refresh asked between the two waits for
    /// the next fetch.
    pub fn returned(&mut self, completed: Instant) {
        if self.refresh_asked.is_some_and(|asked| completed >= asked) {
            self.refresh_asked = None;
        }
    }

    /// Applies one poller result. A snapshot replaces the shown one,
    /// re-resolves the active focus and those on the back stack, and keeps
    /// each tab's selection on the first item with the same identity, else
    /// on the saved row, clamped. A selected signal, and the one that an open
    /// search started from, is followed to its new key first. The snapshot's
    /// history write error, if any, replaces the shown error. A snapshot with
    /// the shown one's `observed_ms` keeps the shown one's fetch time, so a
    /// source that serves the same observation again ages and turns stale. An
    /// error keeps the previous snapshot and shows the message.
    /// Returns the snapshot replaced, so the caller chooses the thread that
    /// frees it.
    /// While paused, a snapshot is held instead, its history write error
    /// replaces the shown error, and an older held one is returned. A held
    /// snapshot whose observation comes again, with no other one between,
    /// keeps its fetch time too, so the age that a resume shows starts at the
    /// first read of that run; where the resume shows the observation that was
    /// shown before, that one's fetch time stays.
    pub fn apply(&mut self, mut fetch: Fetch) -> Option<Arc<Derived>> {
        self.fetch_ms = Some(millis(fetch.awake));
        self.latest_failed = fetch.result.is_err();
        if let Err(error) = &fetch.result {
            self.error = Some(error.clone());
            return None;
        }
        if self.paused {
            if let Ok(derived) = &fetch.result {
                self.error = derived.history_error.clone();
                self.holding = (self.derived.as_ref()).is_none_or(|shown| !alike(shown, derived));
                if let Some(held) = &self.held
                    && let Ok(first) = &held.result
                    && same_observation(first, derived)
                {
                    fetch.elapsed = held.elapsed;
                    fetch.completed = held.completed;
                    fetch.completed_wall = held.completed_wall;
                }
            }
            return self.held.replace(fetch).and_then(|held| held.result.ok());
        }
        self.swap(fetch)
    }

    pub(super) fn swap(&mut self, fetch: Fetch) -> Option<Arc<Derived>> {
        let Ok(derived) = fetch.result else {
            return None;
        };
        let kept: Vec<Mark> = Tab::ALL.iter().map(|tab| self.mark(*tab)).collect();
        self.error = derived.history_error.clone();
        let again = (self.derived.as_ref()).is_some_and(|shown| same_observation(shown, &derived));
        if !again {
            self.fetched_at = Some(fetch.completed);
            self.fetched_wall = Some(fetch.completed_wall);
            self.snapshot_fetch_ms = Some(millis(fetch.elapsed));
        }
        let replaced = self.derived.replace(derived);
        self.refocus_all();
        self.relist();
        if let Some(mut edit) = self.edit.take() {
            self.follow(self.tab, &mut edit.origin, replaced.as_deref());
            self.edit = Some(edit);
        }
        for (tab, mut kept) in Tab::ALL.into_iter().zip(kept) {
            self.follow(tab, &mut kept, replaced.as_deref());
            let rows = self.rows(tab);
            let row = self.locate(tab, &kept);
            self.selections[tab.index()] = row.min(rows.saturating_sub(1));
        }
        replaced
    }

    /// How old the snapshot shown is at `now`, in milliseconds, and whether
    /// it is stale. The monotonic clock stops while the machine sleeps and
    /// the wall clock can step, so the time since the snapshot's fetch
    /// returned takes the larger reading. Adding that fetch's own duration
    /// bounds how long before receipt the source took the snapshot. Nothing
    /// bounds that for a saved snapshot, so its age is at least this host's
    /// clock less its observation time, and an old file is stale at once. A
    /// live source can run on a host whose clock differs, so there the
    /// observation time does not count.
    ///
    /// The next snapshot is due one poll wait and one more fetch, both sized
    /// by the latest fetch, after this one returned, plus 5 s of slack; `due`
    /// carries the same own-fetch term as the age there, so both count from the
    /// moment the shown fetch returned. An age under two intervals is never
    /// due. That floor is one of the age: a fetch that the machine slept
    /// through counts whole in it, so its snapshot can be due sooner than two
    /// intervals after the fetch returned.
    pub fn age(&self, now: Instant) -> Option<(u64, bool)> {
        self.age_and_due(now).map(|(age, due)| (age, age > due))
    }

    /// When the screen next changes without input: the shown age changes
    /// or the flash expires, whichever comes first.
    pub fn next_change(&self, now: Instant) -> Option<Instant> {
        let flash = self.flash_at(now).map(|flash| flash.until);
        match (self.next_age_change(now), flash) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// When the shown age next changes: its displayed [`age_text`], or its
    /// turn to stale, whichever comes first. `None` without a snapshot.
    pub fn next_age_change(&self, now: Instant) -> Option<Instant> {
        let (age, due) = self.age_and_due(now)?;
        let mut wait = age_text_lasts(age);
        if age <= due {
            wait = wait.min(due - age + 1);
        }
        Some(now + Duration::from_millis(wait))
    }

    pub(super) fn age_and_due(&self, now: Instant) -> Option<(u64, u64)> {
        let (derived, fetched) = (self.derived.as_ref()?, self.fetched_at?);
        let latest = self.fetch_ms.unwrap_or(0);
        let own = self.snapshot_fetch_ms.unwrap_or(0);
        let since = |then| SystemTime::now().duration_since(then).map_or(0, millis);
        let observed = if self.saved {
            since(UNIX_EPOCH).saturating_sub(derived.snapshot.observed_ms)
        } else {
            0
        };
        let age = millis(now.saturating_duration_since(fetched))
            .max(self.fetched_wall.map_or(0, since))
            .saturating_add(own)
            .max(observed);
        let wait = millis(poll_wait(self.interval, Duration::from_millis(latest)));
        let due = wait
            .saturating_add(latest)
            .saturating_add(own)
            .saturating_add(5_000)
            .max(millis(self.interval).saturating_mul(2));
        Some((age, due))
    }
}

/// Whether `a` and `b` are one observation, read twice. For two reads with no
/// other observation between, the age counts from the first.
pub(super) fn same_observation(a: &Derived, b: &Derived) -> bool {
    a.snapshot.observed_ms == b.snapshot.observed_ms
}

/// Whether `a` and `b` are one observation that says the same throughout: the
/// signals, and each fact that a person can act on, as a job, a target, a
/// decision, the state's path, or whether an operand can be copied; the trend,
/// which a sample of another reader of the history changes; and the failure
/// groups as they were fetched, since two can read alike.
fn alike(a: &Derived, b: &Derived) -> bool {
    let groups = Tab::Findings.index();
    a.snapshot == b.snapshot
        && a.signals == b.signals
        && a.altered == b.altered
        && a.attempts == b.attempts
        && a.keys[groups] == b.keys[groups]
}

pub(super) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A snapshot age in whole units: seconds under a minute, minutes under an
/// hour, then hours and minutes, then days and hours.
pub fn age_text(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60),
        _ => format!("{}d{:02}h", seconds / 86_400, (seconds % 86_400) / 3600),
    }
}

/// Milliseconds until [`age_text`] of an age of `ms` changes.
pub(super) fn age_text_lasts(ms: u64) -> u64 {
    let unit = match ms / 1000 {
        0..60 => 1_000,
        60..86_400 => 60_000,
        _ => 3_600_000,
    };
    unit - ms % unit
}
