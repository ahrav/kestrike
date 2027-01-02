//! App tests: vim navigation, per-tab search and its restoration, drill-down
//! focus and the back stack, selection identity across snapshots, and
//! agreement between signal naming, job flags and the job list.

use std::ops::{Deref, DerefMut};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::json;

use super::fetched::age_text_lasts;
use super::focus::BACK_DEPTH;
use super::naming::{naming, signal_jobs};
use super::*;
use crate::history::History;
use crate::signals::Severity;
use crate::snapshot::Snapshot;
use crate::tui::keymap::{Action, Keymap};

/// An [`App`] with the history its poller would own, so a test feeds
/// snapshots the way the poller derives them.
pub(crate) struct Monitor {
    app: App,
    history: History,
}

impl Monitor {
    pub(crate) fn new() -> Self {
        let source = crate::source::Source::Command {
            program: "test".into(),
            args: Vec::new(),
        };
        Self {
            app: App::new(&source, Duration::from_secs(15)),
            history: History::in_memory(),
        }
    }

    /// `snapshot` derived against this monitor's history.
    pub(crate) fn derive(&mut self, snapshot: Snapshot) -> Arc<Derived> {
        Arc::new(Derived::observe(snapshot, &mut self.history))
    }

    /// Takes `snapshot` as a fetch that took `elapsed` and returned now.
    pub(crate) fn feed(&mut self, snapshot: Snapshot, elapsed: Duration) {
        let derived = self.derive(snapshot);
        self.take(Fetch::now(Ok(derived), elapsed));
    }

    /// Takes a failed fetch that took `elapsed`.
    pub(crate) fn fail(&mut self, error: &str, elapsed: Duration) {
        self.take(Fetch::now(Err(error.into()), elapsed));
    }

    /// Takes the end of `fetch` and applies it, as the run loop does where no
    /// message comes between the two.
    pub(crate) fn take(&mut self, fetch: Fetch) {
        self.app.returned(fetch.completed);
        self.app.apply(fetch);
    }

    /// The snapshot shown.
    pub(crate) fn shown(&self) -> Snapshot {
        self.app.derived().unwrap().snapshot.clone()
    }

    /// The derived snapshot shown, for a test that edits it in place.
    pub(crate) fn data_mut(&mut self) -> &mut Derived {
        Arc::get_mut(self.app.derived.as_mut().unwrap()).unwrap()
    }
}

impl Deref for Monitor {
    type Target = App;

    fn deref(&self) -> &App {
        &self.app
    }
}

impl DerefMut for Monitor {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

/// `fields` over a format-1 snapshot whose required fields are empty, as
/// [`Snapshot`] JSON.
pub(crate) fn complete(fields: serde_json::Value) -> serde_json::Value {
    let mut snapshot = json!({
        "format": 1, "observed_ms": 10_000_000, "state": "/state", "config": null,
        "space": {"free_bytes": 1u64 << 40, "free_inodes": 1_000_000}, "probes": 0,
        "held_probes": [], "jobs": [], "findings": [], "failure_groups": [],
    });
    for (key, value) in fields.as_object().expect("snapshot fields are an object") {
        snapshot[key] = value.clone();
    }
    snapshot
}

/// The [`Snapshot`] of [`complete`] `fields`.
pub(crate) fn parsed(fields: serde_json::Value) -> Snapshot {
    serde_json::from_value(complete(fields)).unwrap()
}

/// Presses `key` the way the run loop does, through the binding table.
pub(crate) fn key(app: &mut App, key: KeyEvent) -> Effect {
    crate::tui::event_loop::press(app, &Keymap::default_map(), key)
}

fn press(app: &mut App, code: KeyCode) -> Effect {
    key(app, KeyEvent::from(code))
}

fn control(app: &mut App, c: char) -> Effect {
    key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn keys(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn id(n: usize) -> String {
    format!("{n:064x}")
}

fn loaded(extra: Vec<serde_json::Value>) -> Monitor {
    let mut app = Monitor::new();
    let mut jobs: Vec<_> = ["pass", "violation", "pass"]
        .iter()
        .enumerate()
        .map(|(n, class)| {
            json!({"id": id(n), "profile": format!("p{n}"), "campaign": "c",
                   "run": 0, "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": class},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
        })
        .collect();
    jobs.extend(extra);
    let snapshot = json!({"format": 1, "observed_ms": 10_000_000, "jobs": jobs,
                          "config": {"verified": {"config": {"wall": 60}}}});
    app.feed(parsed(snapshot), Duration::from_millis(5));
    app
}

fn profiles(count: usize) -> Monitor {
    let jobs = (3..count + 3)
        .map(|n| {
            json!({"id": id(n), "profile": format!("profile-{n:03}"), "campaign": "c",
                   "run": 0, "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": "pass"},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
        })
        .collect();
    let mut app = loaded(jobs);
    app.tab = Tab::Profiles;
    let rows = app.rows(Tab::Profiles);
    app.view(Tab::Profiles).place(0, rows, 20);
    app
}

fn listed_ids(app: &App) -> Vec<String> {
    (0..app.listed.len())
        .map(|row| app.job(row).unwrap().0.id.clone())
        .collect()
}

#[test]
fn control_d_and_u_move_half_a_screen_and_control_f_and_b_a_whole_screen() {
    let mut app = profiles(300);
    control(&mut app, 'd');
    assert_eq!(app.selected(), 10);
    control(&mut app, 'f');
    assert_eq!(app.selected(), 30);
    control(&mut app, 'u');
    assert_eq!(app.selected(), 20);
    control(&mut app, 'b');
    assert_eq!(app.selected(), 0);
    press(&mut app, KeyCode::PageDown);
    assert_eq!(app.selected(), 20);
}

#[test]
fn gg_and_g_jump_to_the_ends_and_a_lone_g_waits_for_its_second_key() {
    let mut app = profiles(300);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(app.selected(), app.rows(Tab::Profiles) - 1);
    press(&mut app, KeyCode::Char('g'));
    assert_eq!(app.pending(), Some('g'));
    assert_ne!(app.selected(), 0);
    press(&mut app, KeyCode::Char('g'));
    assert_eq!(app.selected(), 0);
    keys(&mut app, "gt");
    assert_eq!(app.tab, Tab::Jobs);
    keys(&mut app, "gT");
    assert_eq!(app.tab, Tab::Profiles);
}

#[test]
fn h_m_and_l_select_the_top_middle_and_bottom_of_the_screen() {
    let mut app = profiles(300);
    app.select(50);
    let rows = app.rows(Tab::Profiles);
    app.view(Tab::Profiles).place(50, rows, 20);
    press(&mut app, KeyCode::Char('H'));
    assert_eq!(app.selected(), 31);
    press(&mut app, KeyCode::Char('L'));
    assert_eq!(app.selected(), 50);
    press(&mut app, KeyCode::Char('M'));
    assert_eq!(app.selected(), 40);
}

#[test]
fn zt_and_zb_scroll_the_screen_around_the_selection() {
    let mut app = profiles(300);
    app.select(100);
    keys(&mut app, "zt");
    assert_eq!(app.view(Tab::Profiles).offset.get(), 100);
    keys(&mut app, "zb");
    assert_eq!(app.view(Tab::Profiles).offset.get(), 81);
    keys(&mut app, "zz");
    assert_eq!(app.view(Tab::Profiles).offset.get(), 90);
}

#[test]
fn control_e_scrolls_one_line_and_drags_the_selection_into_view() {
    let mut app = profiles(300);
    control(&mut app, 'e');
    assert_eq!(app.view(Tab::Profiles).offset.get(), 1);
    assert_eq!(app.selected(), 1);
    control(&mut app, 'y');
    assert_eq!(app.view(Tab::Profiles).offset.get(), 0);
}

#[test]
fn viewport_scrolls_only_when_the_selection_leaves_it() {
    let view = Viewport::default();
    assert_eq!(view.place(5, 100, 10), (0, 10));
    assert_eq!(view.place(12, 100, 10), (3, 13));
    assert_eq!(view.place(8, 100, 10), (3, 13));
    assert_eq!(view.place(1, 100, 10), (1, 11));
    assert_eq!(view.place(99, 100, 10), (90, 100));
}

#[test]
fn slash_moves_to_the_first_match_and_n_and_shift_n_cycle_matches() {
    let mut app = profiles(300);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "profile-1");
    press(&mut app, KeyCode::Enter);
    let first = app.selected();
    assert!(app.row_text(Tab::Profiles, first).contains("profile-1"));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.selected() > first);
    assert!(
        app.row_text(Tab::Profiles, app.selected())
            .contains("profile-1")
    );
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(app.selected(), first);
}

#[test]
fn escape_during_a_search_returns_to_the_row_it_started_from() {
    let mut app = profiles(300);
    app.select(7);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "profile-2");
    assert_ne!(app.selected(), 7);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.selected(), 7);
    assert!(app.search(app.tab).is_empty());
}

#[test]
fn h_and_l_shift_the_profile_run_window_and_zero_and_dollar_reach_its_ends() {
    let mut app = profiles(3);
    press(&mut app, KeyCode::Char('h'));
    assert_eq!(app.run_shift.get(), 1);
    press(&mut app, KeyCode::Char('l'));
    assert_eq!(app.run_shift.get(), 0);
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(
        app.run_shift.get(),
        app.derived().unwrap().matrix.runs.len()
    );
    press(&mut app, KeyCode::Char('$'));
    assert_eq!(app.run_shift.get(), 0);
}

#[test]
fn enter_on_a_profile_focuses_its_jobs_and_control_o_returns() {
    let mut app = profiles(10);
    app.select(4);
    let profile = app.derived().unwrap().matrix.rows[4].profile.clone();
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.tab, Tab::Jobs);
    assert_eq!(app.listed.len(), 1);
    assert_eq!(app.job(0).unwrap().0.profile, profile);
    control(&mut app, 'o');
    assert_eq!(app.tab, Tab::Profiles);
    assert_eq!(app.selected(), 4);
    assert!(app.focus.is_none());
}

#[test]
fn enter_on_a_signal_focuses_the_jobs_it_names() {
    let stuck = json!({"id": id(9), "profile": "long", "campaign": "c", "run": 0,
                       "variant": "v", "state": "running",
                       "attempts": [{"number": 1, "attempt": format!("{}-0001", id(9)),
                                     "intent_ms": 1}]});
    let mut app = loaded(vec![stuck]);
    app.tab = Tab::Signals;
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "stuck-attempt")
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec![id(9)]);
    press(&mut app, KeyCode::Esc);
    assert!(app.focus.is_none());
    assert_eq!(app.tab, Tab::Jobs);
}

#[test]
fn the_job_filter_starts_on_problems_and_cycles_through_all_and_unsettled() {
    let queued = json!({"id": id(5), "profile": "p5", "campaign": "c", "run": 0,
                        "variant": "v", "state": "queued"});
    let waiting = json!({"id": id(6), "profile": "p6", "campaign": "c", "run": 0,
                         "variant": "v", "state": "waiting",
                         "attempts": [{"number": 1, "attempt": format!("{}-0001", id(6)), "intent_ms": 1,
                                       "finished_ms": 2, "finished": {"class": "pass"}}]});
    let mut app = loaded(vec![queued, waiting]);
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(listed_ids(&app), vec![id(1)]);
    press(&mut app, KeyCode::Char('f'));
    assert_eq!(app.listed.len(), 5);
    press(&mut app, KeyCode::Char('f'));
    assert_eq!(app.filter, JobFilter::Unsettled);
    let mut listed = listed_ids(&app);
    listed.sort();
    assert_eq!(listed, vec![id(5), id(6)]);
}

#[test]
fn a_job_search_matches_an_outcome_label_or_an_id_prefix() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "violation");
    assert_eq!(listed_ids(&app), vec![id(1)]);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, &id(2));
    assert_eq!(listed_ids(&app), vec![id(2)]);
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "02");
    assert!(
        listed_ids(&app).is_empty(),
        "02 lies inside id(2) but does not start it"
    );
}

/// A list longer than half of the jobs is tested through a mask built in
/// job order, a shorter one job by job; both keep exactly the jobs that
/// match, in list order.
#[test]
fn a_job_query_keeps_the_same_jobs_through_the_mask_and_job_by_job() {
    let extra = (0..40)
        .map(|n| {
            json!({"id": id(10 + n), "profile": format!("P{}", n % 7), "campaign": "c",
                   "run": n, "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": if n % 3 == 0 { "violation" } else { "pass" }},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(10 + n))}]})
        })
        .collect();
    let app = loaded(extra);
    let d = app.derived.clone().unwrap();
    let mut all: Vec<usize> = (0..d.snapshot.jobs.len()).collect();
    all.reverse();
    for query in ["p3", "VIOL", &id(12)[..62], "0", "zz"] {
        let mut masked = all.clone();
        super::search::JobQuery::new(query, &d).retain(&mut masked);
        let mut single = super::search::JobQuery::new(query, &d);
        let one_by_one: Vec<usize> = all.iter().copied().filter(|&i| single.matches(i)).collect();
        assert_eq!(masked, one_by_one, "{query}");
        let short = &all[..all.len() / 2];
        let mut kept = short.to_vec();
        super::search::JobQuery::new(query, &d).retain(&mut kept);
        let expected: Vec<usize> = one_by_one
            .iter()
            .copied()
            .filter(|i| short.contains(i))
            .collect();
        assert_eq!(kept, expected, "{query}");
    }
}

/// Lowercasing depends on the characters that follow: "A\u{3a3}" lowercases
/// to "a\u{3c2}" with a final sigma and "A\u{3a3}B" to "a\u{3c3}b". The query
/// after "B" diverges from the query after "\u{3a3}", so typing "B" matches
/// the whole query against every job and lists the jobs whose profile holds
/// "a\u{3c3}b".
#[test]
fn typing_a_job_query_lists_what_a_fresh_match_of_the_whole_query_lists() {
    let profiles = ["a\u{3c3}b", "a\u{3c2}", "ab", "xa\u{3c3}b", "CAB"];
    let extra = profiles
        .iter()
        .enumerate()
        .map(|(n, profile)| {
            json!({"id": id(10 + n), "profile": profile, "campaign": "c",
                   "run": 0, "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": "pass"},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(10 + n))}]})
        })
        .collect();
    let mut app = loaded(extra);
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    let mut typed = String::new();
    for c in "A\u{3a3}B".chars() {
        app.type_char(c);
        typed.push(c);
        let narrowed = listed_ids(&app);
        app.relist();
        assert_eq!(narrowed, listed_ids(&app), "after {typed:?}");
    }
    assert!(listed_ids(&app).contains(&id(10)));
    assert!(listed_ids(&app).contains(&id(13)));
    app.paste("0");
    let narrowed = listed_ids(&app);
    app.relist();
    assert_eq!(narrowed, listed_ids(&app));
    assert!(narrowed.is_empty());
}

#[test]
fn escape_after_a_filter_change_keeps_the_filter_the_user_chose() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    press(&mut app, KeyCode::Char('p'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('f'));
    assert_eq!(app.filter, JobFilter::Unsettled);
    press(&mut app, KeyCode::Esc);
    assert!(app.search(app.tab).is_empty());
    assert_eq!(app.filter, JobFilter::Unsettled);
}

#[test]
fn escape_restores_a_filter_other_than_the_default() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('f'));
    press(&mut app, KeyCode::Char('f'));
    assert_eq!(app.filter, JobFilter::Unsettled);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p2");
    assert_eq!(app.filter, JobFilter::All);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter, JobFilter::Unsettled);
    assert!(app.listed.is_empty());
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.listed.len(), 3);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter, JobFilter::Unsettled);
    assert!(app.listed.is_empty());
}

fn settled(n: usize, profile: &str, class: &str) -> serde_json::Value {
    json!({"id": id(n), "profile": profile, "campaign": "c", "run": n, "variant": "v",
           "state": "settled", "result": {"attempt": 1, "class": class},
           "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
}

fn snapshot(jobs: Vec<serde_json::Value>) -> Snapshot {
    parsed(json!({"jobs": jobs}))
}

/// Four finished attempts seen at `observed_ms`. At 7,200,000 one finish is
/// too old for the last hour, two bound it and one is later than the
/// observation; at 10,800,001 all but the last are too old.
pub(crate) fn four_finishes(observed_ms: u64) -> Snapshot {
    let jobs: Vec<_> = [3_599_999, 3_600_000, 7_200_000, 18_000_000]
        .into_iter()
        .enumerate()
        .map(|(n, finished_ms)| {
            let mut job = settled(n, "p", "pass");
            job["attempts"][0]["finished_ms"] = json!(finished_ms);
            job
        })
        .collect();
    parsed(json!({"observed_ms": observed_ms, "jobs": jobs}))
}

#[test]
fn a_smaller_snapshot_clamps_the_selection_to_its_last_row() {
    let mut app = profiles(20);
    app.select(18);
    let jobs = (3..8)
        .map(|n| settled(n, &format!("profile-{n:03}"), "pass"))
        .collect();
    app.feed(snapshot(jobs), Duration::from_millis(5));
    assert_eq!(app.selected(), app.rows(Tab::Profiles) - 1);
}

#[test]
fn the_selected_job_stays_selected_when_a_new_snapshot_reorders_the_list() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "a", "violation"), settled(2, "b", "violation")];
    app.feed(snapshot(jobs.clone()), Duration::from_millis(5));
    app.tab = Tab::Jobs;
    app.select(1);
    let chosen = app.job(1).unwrap().0.id.clone();
    let mut more = vec![settled(0, "0", "engine-failure")];
    more.extend(jobs);
    app.feed(snapshot(more), Duration::from_millis(5));
    assert_eq!(app.job(app.selected()).unwrap().0.id, chosen);
}

#[test]
fn a_held_job_named_by_its_record_path_is_flagged_critical() {
    let held = json!({"id": id(7), "held": "job binding differs"});
    let short = json!({"id": "bad", "held": "job binding differs"});
    let app = loaded(vec![held, short]);
    assert_eq!(app.flag(&id(7)), Some(Severity::Critical));
    assert_eq!(app.flag("bad"), Some(Severity::Critical));
    assert!(
        app.naming(&id(7))
            .any(|signal| signal.detector == "held-record")
    );
    assert_eq!(&listed_ids(&app)[..1], [id(7)].as_slice());
}

#[test]
fn naming_lists_each_signal_that_names_a_job_once_in_signal_order() {
    let signal = |severity, subjects: &[String]| Signal {
        severity,
        domain: crate::outcome::Domain::Service,
        detector: "test",
        title: String::new(),
        detail: String::new(),
        subjects: subjects.to_vec(),
        group: None,
    };
    let both = [
        format!("jobs/{}", id(1)),
        format!("{}-0001", id(1)),
        format!("{}-0001", id(2)),
    ];
    let jobs: Vec<crate::snapshot::Job> = [id(1), id(2), id(3), id(1)]
        .into_iter()
        .map(|id| crate::snapshot::Job {
            id,
            ..Default::default()
        })
        .collect();
    let ids = super::ids::IdIndex::new(&jobs);
    let signals = [
        signal(Severity::Warning, &both),
        signal(Severity::Critical, &both[..1]),
        signal(Severity::Info, &both[2..]),
    ];
    let populations = super::populations::Populations::new(&jobs);
    let named: Vec<Vec<usize>> = signals
        .iter()
        .map(|signal| signal_jobs(signal, &populations, &jobs, &ids))
        .collect();
    assert_eq!(named, [vec![0, 1, 3], vec![0, 3], vec![1]]);
    let naming = |job| naming(&named, job).collect::<Vec<_>>();
    assert_eq!(naming(0), [0, 1]);
    assert_eq!(naming(1), [0, 2]);
    assert!(naming(2).is_empty());
    assert_eq!(
        naming(3),
        naming(0),
        "a job that shares an id is named with it"
    );
}

#[test]
fn critical_jobs_list_before_warning_jobs_whatever_their_outcome_rank() {
    let mut app = Monitor::new();
    let jobs = vec![
        settled(1, "service", "unsuccessful"),
        settled(2, "simulator", "engine-failure"),
        settled(3, "passing", "pass"),
    ];
    app.feed(snapshot(jobs), Duration::from_millis(5));
    assert_eq!(app.flag(&id(2)), Some(Severity::Critical));
    assert_eq!(app.flag(&id(1)), Some(Severity::Warning));
    assert_eq!(listed_ids(&app), vec![id(2), id(1)]);
}

#[test]
fn a_variant_cut_for_a_focus_label_keeps_whole_characters() {
    let job = json!({"id": id(3), "profile": "p", "campaign": "c", "run": 0,
                     "variant": format!("a{}", "é".repeat(9)), "state": "settled",
                     "result": {"attempt": 1, "class": "pass"},
                     "attempts": [{"number": 1, "attempt": format!("{}-0001", id(3))}]});
    let mut app = loaded(vec![job]);
    app.tab = Tab::Profiles;
    let row = app
        .derived()
        .unwrap()
        .matrix
        .rows
        .iter()
        .position(|row| row.variant.starts_with('a'))
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    let label = &app.focus.as_ref().unwrap().label;
    assert!(label.ends_with(&format!("a{}", "é".repeat(7))), "{label}");
}

#[test]
fn a_job_named_by_a_warning_and_a_critical_signal_keeps_the_critical_flag() {
    let mut app = Monitor::new();
    let mut both = settled(1, "service", "unsuccessful");
    both["attempts"] = json!([{"number": 1, "held": "binding differs"}]);
    let jobs = vec![both, settled(2, "other", "unsuccessful")];
    app.feed(snapshot(jobs), Duration::from_millis(5));
    let severities: Vec<Severity> = app.naming(&id(1)).map(|signal| signal.severity).collect();
    assert!(severities.contains(&Severity::Warning), "{severities:?}");
    assert!(severities.contains(&Severity::Critical), "{severities:?}");
    assert_eq!(app.flag(&id(1)), Some(Severity::Critical));
    assert_eq!(app.flag(&id(2)), Some(Severity::Warning));
    assert_eq!(listed_ids(&app), vec![id(1), id(2)]);
}

#[test]
fn a_held_attempt_directory_flags_and_opens_its_job() {
    let held = json!({"id": format!("attempts/{}", id(4)), "held": "not captured"});
    let mut app = Monitor::new();
    let snapshot = parsed(json!({
        "format": 1, "observed_ms": 10_000_001,
        "jobs": [{"id": id(4), "profile": "p4", "campaign": "c", "run": 0,
                  "variant": "v", "state": "running"}],
        "findings": [held],
    }));
    app.feed(snapshot, Duration::from_millis(5));
    assert_eq!(app.flag(&id(4)), Some(Severity::Critical));
    app.tab = Tab::Signals;
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "held-record")
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec![id(4)]);
}

#[test]
fn a_running_job_that_a_signal_names_is_a_problem_and_lists_first() {
    let stuck = json!({"id": id(9), "profile": "long", "campaign": "c", "run": 0,
                       "variant": "v", "state": "running",
                       "attempts": [{"number": 1, "attempt": format!("{}-0001", id(9)),
                                     "intent_ms": 1}]});
    let app = loaded(vec![stuck]);
    assert_eq!(listed_ids(&app), vec![id(9), id(1)]);
}

#[test]
fn a_job_search_narrows_the_list_and_escape_restores_the_filter_it_replaced() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p2");
    assert_eq!(listed_ids(&app), vec![id(2)]);
    assert_eq!(app.filter, JobFilter::All);
    press(&mut app, KeyCode::Esc);
    assert!(!app.searching());
    assert_eq!(app.filter, JobFilter::Problems);
    assert_eq!(listed_ids(&app), vec![id(1)]);
}

#[test]
fn a_committed_job_search_stays_until_escape() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    press(&mut app, KeyCode::Char('p'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.listed.len(), 3);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(app.selected(), 2);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter, JobFilter::Problems);
    assert_eq!(app.selected(), 0);
}

#[test]
fn help_consumes_keys_until_it_closes() {
    let mut app = loaded(Vec::new());
    press(&mut app, KeyCode::Char('?'));
    assert_eq!(press(&mut app, KeyCode::Char('4')), Effect::None);
    assert_eq!(app.tab, Tab::Overview);
    press(&mut app, KeyCode::Char('q'));
    assert!(!app.help);
    assert_eq!(press(&mut app, KeyCode::Char('q')), Effect::Quit);
}

#[test]
fn a_failed_fetch_keeps_the_last_snapshot_and_reports_the_error() {
    let mut app = loaded(Vec::new());
    app.fail("ssh: connection refused", Duration::from_secs(1));
    assert_eq!(app.error.as_deref(), Some("ssh: connection refused"));
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 3);
    assert_eq!(app.fetch_ms, Some(1000));
}

fn group(kind: &str, identity: &str, findings: &[String]) -> serde_json::Value {
    json!({"kind": kind, "identity": identity, "findings": findings, "profiles": ["p"],
           "runs": [0], "unresolved": 1})
}

fn with_groups(jobs: Vec<serde_json::Value>, groups: Vec<serde_json::Value>) -> Snapshot {
    parsed(json!({"jobs": jobs,
                                  "failure_groups": groups}))
}

#[test]
fn the_selected_signal_profile_and_group_stay_selected_when_rows_sort_above_them() {
    let mut app = Monitor::new();
    let jobs = vec![
        settled(1, "m", "unsuccessful"),
        settled(2, "n", "unsuccessful"),
    ];
    let groups = vec![
        group("violation", "02bb", &[format!("{}-0001", id(1))]),
        group("violation", "02cc", &[format!("{}-0001", id(2))]),
    ];
    app.feed(with_groups(jobs.clone(), groups.clone()), Duration::ZERO);
    let mut chosen = Vec::new();
    for tab in [Tab::Signals, Tab::Profiles, Tab::Findings] {
        app.tab = tab;
        let last = app.rows(tab) - 1;
        app.select(last);
        chosen.push((last, app.identity(tab, last).unwrap().to_owned()));
    }
    let mut more = vec![settled(0, "a", "violation")];
    more.extend(jobs);
    let mut groups_more = vec![group("violation", "02aa", &[format!("{}-0001", id(0))])];
    groups_more.extend(groups);
    app.feed(with_groups(more, groups_more), Duration::ZERO);
    for (tab, chosen) in [Tab::Signals, Tab::Profiles, Tab::Findings]
        .into_iter()
        .zip(chosen)
    {
        app.tab = tab;
        let (last, chosen) = chosen;
        assert_eq!(
            app.identity(tab, app.selected()),
            Some(chosen.as_str()),
            "{tab:?}"
        );
        assert!(app.selected() > last, "{tab:?} moved down with its item");
    }
}

#[test]
fn a_drilled_focus_follows_jobs_that_join_the_profile_in_a_later_snapshot() {
    let mut app = profiles(3);
    app.select(0);
    let profile = app.derived().unwrap().matrix.rows[0].profile.clone();
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.listed.len(), 1);
    let mut jobs: Vec<_> = app
        .derived()
        .unwrap()
        .snapshot
        .jobs
        .iter()
        .map(|job| {
            json!({"id": job.id, "profile": job.profile, "campaign": "c", "run": job.run,
               "variant": "v", "state": "settled", "result": {"attempt": 1, "class": "pass"},
               "attempts": [{"number": 1, "attempt": format!("{}-0001", job.id)}]})
        })
        .collect();
    jobs.push(
        json!({"id": id(40), "profile": profile, "campaign": "c", "run": 1,
                     "variant": "v", "state": "settled",
                     "result": {"attempt": 1, "class": "pass"},
                     "attempts": [{"number": 1, "attempt": format!("{}-0001", id(40))}]}),
    );
    app.feed(snapshot(jobs), Duration::ZERO);
    assert_eq!(app.listed.len(), 2);
    assert!(listed_ids(&app).contains(&id(40)));
}

#[test]
fn going_back_after_a_reordering_snapshot_selects_the_item_drilled_from() {
    let mut app = profiles(10);
    app.select(4);
    let profile = app.derived().unwrap().matrix.rows[4].profile.clone();
    press(&mut app, KeyCode::Enter);
    let mut jobs: Vec<_> = (3..13)
        .map(|n| settled(n, &format!("profile-{n:03}"), "pass"))
        .collect();
    jobs.push(settled(50, "aaa-first", "violation"));
    app.feed(snapshot(jobs), Duration::ZERO);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.tab, Tab::Profiles);
    assert_eq!(
        app.derived().unwrap().matrix.rows[app.selected()].profile,
        profile
    );
}

#[test]
fn escape_in_a_view_search_after_a_reordering_snapshot_returns_to_its_item() {
    let mut app = profiles(10);
    app.select(4);
    let profile = app.derived().unwrap().matrix.rows[4].profile.clone();
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "zzz");
    let mut jobs: Vec<_> = (3..13)
        .map(|n| settled(n, &format!("profile-{n:03}"), "pass"))
        .collect();
    jobs.push(settled(50, "aaa-first", "violation"));
    app.feed(snapshot(jobs), Duration::ZERO);
    press(&mut app, KeyCode::Esc);
    assert_eq!(
        app.derived().unwrap().matrix.rows[app.selected()].profile,
        profile
    );
}

#[test]
fn enter_on_a_failure_group_focuses_its_jobs_and_backspace_returns() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation"), settled(2, "q", "violation")];
    let groups = vec![
        group("violation", "02aa", &[format!("{}-0001", id(1))]),
        group("violation", "02bb", &["unknown-0001".to_owned()]),
    ];
    app.feed(with_groups(jobs, groups), Duration::ZERO);
    app.tab = Tab::Findings;
    let row = app
        .groups()
        .iter()
        .position(|group| group.identity.as_deref() == Some("02bb"))
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.tab,
        Tab::Findings,
        "a group that names no job opens nothing"
    );
    assert!(!app.can_go_back());
    app.select(1 - row);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.tab, Tab::Jobs);
    assert_eq!(listed_ids(&app), vec![id(1)]);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(app.tab, Tab::Findings);
    assert_eq!(app.selected(), 1 - row);
    assert!(app.focus.is_none());
}

#[test]
fn identity_less_groups_of_one_kind_keep_their_own_selection_and_jobs() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation"), settled(2, "q", "violation")];
    let groups: Vec<_> = [1, 2]
        .into_iter()
        .map(|n| {
            json!({"kind": "watchdog", "identity": null,
                   "findings": [format!("{}-0001", id(n))], "profiles": ["p"],
                   "runs": [0], "unresolved": 1})
        })
        .collect();
    app.feed(with_groups(jobs.clone(), groups.clone()), Duration::ZERO);
    app.tab = Tab::Findings;
    app.select(1);
    let chosen = app.groups()[1].findings.clone();
    let job = chosen[0].strip_suffix("-0001").unwrap().to_owned();
    app.feed(with_groups(jobs, groups), Duration::ZERO);
    assert_eq!(app.selected(), 1, "the second group stays selected");
    assert_eq!(app.groups()[app.selected()].findings, chosen);
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec![job.clone()]);
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    assert_eq!(listed_ids(&app), vec![job], "the focus re-resolves to it");
}

#[test]
fn profile_rows_that_differ_only_by_build_keep_their_own_selection_and_jobs() {
    let mut app = Monitor::new();
    let jobs: Vec<_> = ["b1", "b2"]
        .into_iter()
        .enumerate()
        .map(|(n, build)| {
            json!({"id": id(n), "profile": "p", "campaign": "c", "build": build, "run": 0,
                   "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": "violation"},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
        })
        .collect();
    app.feed(snapshot(jobs.clone()), Duration::ZERO);
    app.tab = Tab::Profiles;
    assert_eq!(app.rows(Tab::Profiles), 2);
    app.select(1);
    let build = app.derived().unwrap().matrix.rows[1].build.clone();
    app.feed(snapshot(jobs), Duration::ZERO);
    assert_eq!(app.selected(), 1, "the second build's row stays selected");
    press(&mut app, KeyCode::Enter);
    let listed = listed_ids(&app);
    assert_eq!(listed.len(), 1, "{listed:?}");
    let (job, _) = app.job(0).unwrap();
    assert_eq!(job.build, build);
    let label = &app.focus.as_ref().unwrap().label;
    assert!(label.contains(&build), "{label}");
}

#[test]
fn a_profiles_search_finds_a_row_by_its_build() {
    let mut app = Monitor::new();
    let jobs: Vec<_> = ["b1", "b2"]
        .into_iter()
        .enumerate()
        .map(|(n, build)| {
            json!({"id": id(n), "profile": "p", "campaign": "c", "build": build, "run": 0,
                   "variant": "v", "state": "settled",
                   "result": {"attempt": 1, "class": "violation"},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
        })
        .collect();
    app.feed(snapshot(jobs), Duration::ZERO);
    app.tab = Tab::Profiles;
    app.select(0);
    assert_eq!(app.derived().unwrap().matrix.rows[0].build, "b1");
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "b2");
    press(&mut app, KeyCode::Enter);
    let selected = app.selected();
    assert_eq!(app.derived().unwrap().matrix.rows[selected].build, "b2");
}

#[test]
fn a_job_search_matches_an_id_prefix_whatever_its_case() {
    let mut app = loaded(vec![
        json!({"id": "ABCDEF", "profile": "q", "campaign": "c", "run": 0, "variant": "v",
               "state": "settled", "result": {"attempt": 1, "class": "pass"},
               "attempts": [{"number": 1, "attempt": "ABCDEF-0001"}]}),
    ]);
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "abc");
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec!["ABCDEF".to_owned()]);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "ABC");
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec!["ABCDEF".to_owned()]);
}

#[test]
fn a_job_search_matches_an_outcome_label_whatever_its_case() {
    let mut app = loaded(vec![
        json!({"id": id(9), "profile": "q", "campaign": "c", "run": 0, "variant": "v",
               "state": "settled", "result": {"attempt": 1, "class": "unsuccessful"},
               "attempts": [{"number": 1, "attempt": format!("{}-0001", id(9)),
                             "sim": {"unsuccessful": "fresh GET missed"}}]}),
    ]);
    app.tab = Tab::Jobs;
    for query in ["get missed", "GET missed", "unsuccessful: fresh"] {
        press(&mut app, KeyCode::Char('/'));
        keys(&mut app, query);
        press(&mut app, KeyCode::Enter);
        assert_eq!(listed_ids(&app), vec![id(9)], "{query}");
    }
}

#[test]
fn a_findings_search_finds_a_group_by_its_identity() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation"), settled(2, "p", "violation")];
    let groups = vec![
        group("violation", "02aa", &[format!("{}-0001", id(1))]),
        group("violation", "7f3e", &[format!("{}-0001", id(2))]),
    ];
    app.feed(with_groups(jobs, groups), Duration::ZERO);
    app.tab = Tab::Findings;
    app.select(0);
    let identity = |app: &App, row: usize| {
        app.derived().unwrap().snapshot.failure_groups[row]
            .identity
            .clone()
            .unwrap()
    };
    let other = (0..2).find(|&row| identity(&app, row) == "7f3e").unwrap();
    app.select(1 - other);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "7f3e");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected(), other);
}

#[test]
fn a_signals_search_finds_a_signal_by_its_detail() {
    let mut app = loaded(vec![
        settled(5, "alpha", "unsuccessful"),
        settled(6, "beta", "unsuccessful"),
        json!({"id": id(7), "held": "job binding differs"}),
    ]);
    app.tab = Tab::Signals;
    let held = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "held-record")
        .unwrap();
    let outcome = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "outcome")
        .unwrap();
    assert!(app.signals()[outcome].detail.contains("alpha"));
    assert!(!app.signals()[outcome].title.contains("alpha"));
    app.select(held);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "alpha");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.selected(), outcome);
}

#[test]
fn a_job_search_finds_an_id_whose_lowercase_form_has_another_byte_length() {
    let mut app = loaded(vec![
        json!({"id": "\u{130}-1", "profile": "q", "campaign": "c", "run": 0, "variant": "v",
               "state": "settled", "result": {"attempt": 1, "class": "pass"},
               "attempts": [{"number": 1, "attempt": "\u{130}-1-0001"}]}),
    ]);
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "\u{130}-1");
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec!["\u{130}-1".to_owned()]);
}

#[test]
fn an_unchanged_observation_keeps_the_age_of_its_first_fetch() {
    let mut app = Monitor::new();
    let first = snapshot(vec![settled(1, "p", "pass")]);
    let derived = app.derive(first.clone());
    let now = Instant::now();
    let mut fetch = Fetch::now(Ok(derived), Duration::ZERO);
    fetch.completed = now - Duration::from_secs(100);
    fetch.completed_wall = SystemTime::now() - Duration::from_secs(100);
    app.apply(fetch);
    assert!(app.age(now).unwrap().1, "100 s without a fetch is stale");
    app.feed(first, Duration::ZERO);
    let (age, stale) = app.age(now).unwrap();
    assert!(age >= 99_000, "{age}");
    assert!(stale, "the same observation read again is as old as before");
    let mut later = snapshot(vec![settled(2, "p", "pass")]);
    later.observed_ms += 1;
    app.feed(later, Duration::ZERO);
    let (age, stale) = app.age(now).unwrap();
    assert!(age < 5_000 && !stale, "{age} {stale}");
}

/// A watch shows one observation and is paused. Its source then gives a
/// second one, whose first read takes a second, and gives it again 15, 30 and
/// 45 seconds later; 1 s and 45 s make 46 s, past the 30 s at which the next
/// snapshot is due. Rejects an age that starts at the last read of the
/// observation that a resume shows.
#[test]
fn resuming_a_repeated_held_observation_keeps_its_first_fetch_age() {
    let mut app = loaded(Vec::new());
    let mut next = app.shown();
    next.observed_ms += 1;
    press(&mut app, KeyCode::Char('p'));
    let first = Instant::now() + Duration::from_secs(16);
    let wall = SystemTime::now() + Duration::from_secs(16);
    for seconds in [0, 15, 30, 45] {
        let took = Duration::from_secs(u64::from(seconds == 0));
        let mut fetch = Fetch::now(Ok(app.derive(next.clone())), took);
        fetch.completed = first + Duration::from_secs(seconds);
        fetch.completed_wall = wall + Duration::from_secs(seconds);
        app.apply(fetch);
    }
    assert_ne!(app.shown().observed_ms, next.observed_ms);
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.shown().observed_ms, next.observed_ms);
    let (age, stale) = app.age(first + Duration::from_secs(45)).unwrap();
    assert_eq!((age, stale), (46_000, true));
}

/// Two monitors on one history: a sample the other monitor recorded while
/// this one was fetching decides whether a group is NEW in watch mode too.
/// The three observations lie an hour apart, the least age of the sample
/// that the marker prefers.
#[test]
fn observe_detects_against_the_sample_another_monitor_recorded_during_the_fetch() {
    let dir = std::env::temp_dir().join(format!(
        "campaign-monitor-observe-shared-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("h.jsonl");
    let finding = format!("{}-0001", id(1));
    let with_group = |hour: u64| {
        let mut snapshot = with_groups(
            vec![settled(1, "p", "violation")],
            vec![group("violation", "02aa", std::slice::from_ref(&finding))],
        );
        snapshot.observed_ms = hour * 3_600_000;
        snapshot
    };
    let mut stale = History::open(&path).unwrap();
    let mut empty = snapshot(Vec::new());
    empty.observed_ms = 3_600_000;
    stale.record(crate::history::Sample::of(&empty)).unwrap();
    let mut other = History::open(&path).unwrap();
    other
        .record(crate::history::Sample::of(&with_group(2)))
        .unwrap();
    let derived = Derived::observe(with_group(3), &mut stale);
    let titles: Vec<&str> = derived
        .signals
        .iter()
        .filter(|signal| signal.detector == "failure-group")
        .map(|signal| signal.title.as_str())
        .collect();
    assert_eq!(titles.len(), 1, "{titles:?}");
    assert!(!titles[0].starts_with("NEW "), "{titles:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A history holds one finished attempt at hour 2 and two at hour 3, and a
/// saved file of an earlier hour, with no finish, is opened with it. A live
/// source of a clock five minutes behind reads such a history too. Rejects a
/// trend that goes on behind the observation on screen, and one that leaves
/// that observation out.
#[test]
fn the_attempts_trend_of_an_older_saved_file_ends_at_its_observation() {
    let dir = std::env::temp_dir().join(format!("campaign-monitor-trend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let at = |hour: u64, finishes: usize| {
        let jobs: Vec<_> = (0..finishes)
            .map(|n| {
                let mut job = settled(n, "p", "pass");
                job["attempts"][0]["finished_ms"] = json!(9);
                job
            })
            .collect();
        parsed(json!({"observed_ms": hour * 3_600_000, "jobs": jobs}))
    };
    let mut history = History::open(&dir.join("h.jsonl")).unwrap().of_saved();
    for (hour, finishes) in [(2, 1), (3, 2)] {
        let sample = crate::history::Sample::of(&at(hour, finishes));
        history.record(sample).unwrap();
    }
    let trends = [1, 2, 3].map(|hour| Derived::observe(at(hour, 0), &mut history).attempts);
    assert_eq!(trends, [vec![0], vec![0, 1], vec![0, 1, 2]]);
    let mut live = History::open(&dir.join("h.jsonl")).unwrap();
    let mut behind = at(3, 0);
    behind.observed_ms -= 300_000;
    assert_eq!(Derived::observe(behind, &mut live).attempts, [0, 1]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A history file holds [`KEPT`](crate::history::KEPT) later samples, and two
/// saved files of earlier hours are opened with it, each by a monitor of its
/// own. Rejects a trend that is taken from the newest samples of the history and
/// then cut at the observation, which leaves it nothing to plot.
#[test]
fn the_attempts_trend_of_an_older_series_stands_behind_a_full_newer_one() {
    let dir =
        std::env::temp_dir().join(format!("campaign-monitor-old-trend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("h.jsonl");
    let hour = 3_600_000;
    let later: String = (0..crate::history::KEPT as u64)
        .map(|n| {
            let at = 26 * hour + n;
            format!("{{\"observed_ms\":{at},\"attempts\":9,\"identities\":[]}}\n")
        })
        .collect();
    std::fs::write(&path, later).unwrap();
    let trends = [1, 2].map(|early| {
        let mut job = settled(1, "p", "pass");
        if early == 2 {
            job["attempts"][0]["finished_ms"] = json!(9);
        }
        let mut history = History::open(&path).unwrap().of_saved();
        let shown = parsed(json!({"observed_ms": early * hour, "jobs": [job]}));
        Derived::observe(shown, &mut history).attempts
    });
    assert_eq!(trends, [vec![0], vec![0, 1]]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The screen is paused over a saved file of hour 3, whose trend has one point.
/// Another reader of the history records hour 2, and the same file comes again:
/// a resume now plots two points. Rejects a repeat that counts as the one on
/// screen since its snapshot and its signals are equal, and a note for the
/// repeat behind it, which is the one on hold.
#[test]
fn a_repeat_with_a_longer_trend_is_noted_while_paused() {
    let dir = std::env::temp_dir().join(format!("campaign-monitor-longer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("h.jsonl");
    let at = |hour: u64| parsed(json!({"observed_ms": hour * 3_600_000}));
    let open = || History::open(&path).unwrap().of_saved();
    let mut app = Monitor::new();
    app.history = open();
    app.feed(at(3), Duration::ZERO);
    press(&mut app, KeyCode::Char('p'));
    app.feed(at(3), Duration::ZERO);
    assert!(!app.holding(), "the same one again");
    let other = crate::history::Sample::of(&at(2));
    open().record(other).unwrap();
    app.feed(at(3), Duration::ZERO);
    assert!(app.holding());
    assert_eq!(app.derived().unwrap().attempts, [0]);
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.derived().unwrap().attempts, [0, 0]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The same observation comes again while the screen is paused, and the
/// identity of its failure group, which holds a tab, reads like the one on
/// screen. A selection and a drill-down follow the group by its identity as it
/// was fetched. The group is open, or closed, so that no signal names it.
/// Rejects a comparison of the two by what the screen shows alone, or by that
/// and the groups of the signals.
#[test]
fn a_repeat_with_another_group_that_reads_alike_is_noted_while_paused() {
    for unresolved in [1, 0] {
        let shown = |identity: &str| {
            let mut row = group("violation", identity, &[format!("{}-0001", id(1))]);
            row["unresolved"] = json!(unresolved);
            with_groups(Vec::new(), vec![row])
        };
        let mut app = Monitor::new();
        app.feed(shown("a       b"), Duration::ZERO);
        press(&mut app, KeyCode::Char('p'));
        for (identity, noted) in [("a       b", false), ("a\tb", true)] {
            app.feed(shown(identity), Duration::ZERO);
            assert_eq!(app.holding(), noted, "{identity:?}, {unresolved} open");
        }
    }
}

#[test]
fn two_drill_downs_go_back_through_both_focuses() {
    let stuck = json!({"id": id(9), "profile": "long", "campaign": "c", "run": 0,
                       "variant": "v", "state": "running",
                       "attempts": [{"number": 1, "attempt": format!("{}-0001", id(9)),
                                     "intent_ms": 1}]});
    let mut app = loaded(vec![stuck]);
    app.tab = Tab::Profiles;
    let row = app
        .derived()
        .unwrap()
        .matrix
        .rows
        .iter()
        .position(|row| row.profile == "long")
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    let first = app.focus.as_ref().unwrap().label.clone();
    press(&mut app, KeyCode::Char('2'));
    let signal = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "stuck-attempt")
        .unwrap();
    app.select(signal);
    press(&mut app, KeyCode::Enter);
    assert_ne!(app.focus.as_ref().unwrap().label, first);
    control(&mut app, 'o');
    assert_eq!(app.tab, Tab::Signals);
    assert_eq!(app.focus.as_ref().unwrap().label, first);
    control(&mut app, 'o');
    assert_eq!(app.tab, Tab::Profiles);
    assert_eq!(app.selected(), row);
    assert!(app.focus.is_none());
}

#[test]
fn going_back_restores_a_signal_focus_whose_subjects_grew_while_it_was_on_the_stack() {
    let mut app = Monitor::new();
    let jobs = vec![
        settled(1, "a", "unsuccessful"),
        settled(2, "b", "unsuccessful"),
    ];
    app.feed(snapshot(jobs.clone()), Duration::ZERO);
    app.tab = Tab::Signals;
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "outcome")
        .unwrap();
    app.select(row);
    press(&mut app, KeyCode::Enter);
    let mut listed = listed_ids(&app);
    listed.sort();
    assert_eq!(listed, vec![id(1), id(2)]);
    press(&mut app, KeyCode::Char('3'));
    app.select(0);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.listed.len(), 1);
    let mut grown = jobs;
    grown.push(settled(3, "c", "unsuccessful"));
    app.feed(snapshot(grown), Duration::ZERO);
    control(&mut app, 'o');
    assert_eq!(app.tab, Tab::Profiles);
    assert!(app.focus.is_some());
    let mut listed = listed_ids(&app);
    listed.sort();
    assert_eq!(listed, vec![id(1), id(2), id(3)]);
}

/// Selects the first row of Signals that `detector` raised and opens its
/// jobs.
fn open_signal(app: &mut App, detector: &str) {
    app.tab = Tab::Signals;
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.detector == detector)
        .unwrap();
    app.select(row);
    press(app, KeyCode::Enter);
}

/// The signal's key changes with its jobs, and a worse signal takes its old
/// row at the same poll. `f` drops the focus and leaves the return point, so
/// the return point has to follow the signal without it. A signal that
/// splits is found as its first part in display order, the worse one here.
#[test]
fn back_and_enter_reopen_a_signal_whose_jobs_a_poll_changed() {
    let first = settled(1, "a", "unsuccessful");
    let second = settled(2, "b", "unsuccessful");
    let alone = vec![first.clone()];
    let grown = vec![
        first.clone(),
        second.clone(),
        settled(3, "c", "engine-failure"),
    ];
    let split = vec![settled(1, "a", "engine-failure"), second.clone()];
    let both = vec![first, second];
    let (gained, part) = ("unsuccessful in 2 job(s)", "engine-failure in 1 job(s)");
    for (clear_the_focus, opened, polled, title, jobs) in [
        (false, &alone, &grown, gained, vec![id(1), id(2)]),
        (true, &alone, &grown, gained, vec![id(1), id(2)]),
        (false, &both, &split, part, vec![id(1)]),
    ] {
        let mut app = Monitor::new();
        app.feed(snapshot(opened.clone()), Duration::ZERO);
        open_signal(&mut app, "outcome");
        assert_eq!(app.listed.len(), opened.len());
        if clear_the_focus {
            press(&mut app, KeyCode::Char('f'));
        }
        app.feed(snapshot(polled.clone()), Duration::ZERO);
        control(&mut app, 'o');
        assert_eq!(
            (app.tab, app.signals()[app.selected()].title.as_str()),
            (Tab::Signals, title),
            "focus cleared: {clear_the_focus}"
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.tab, Tab::Jobs);
        let mut listed = listed_ids(&app);
        listed.sort();
        assert_eq!(listed, jobs, "{title}, focus cleared: {clear_the_focus}");
    }
}

/// With the focus cleared, only the return point sees the poll between, and
/// only its jobs at that poll lead to the row that Back takes.
#[test]
fn back_and_enter_follow_a_signal_through_two_polls_with_its_focus_cleared() {
    let first = settled(1, "a", "unsuccessful");
    let second = settled(2, "b", "unsuccessful");
    let other = settled(4, "d", "engine-failure");
    let mut app = Monitor::new();
    app.feed(snapshot(vec![first.clone(), other.clone()]), Duration::ZERO);
    app.tab = Tab::Signals;
    app.select(1);
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), [id(1)]);
    press(&mut app, KeyCode::Char('f'));
    for jobs in [
        vec![
            first,
            second.clone(),
            settled(3, "c", "unsuccessful"),
            other.clone(),
        ],
        vec![
            settled(1, "a", "pass"),
            second,
            settled(3, "c", "engine-failure"),
            other,
        ],
    ] {
        app.feed(snapshot(jobs), Duration::ZERO);
    }
    control(&mut app, 'o');
    // {1,2,3} last matched; row 0 is engine-failure {3,4}, row 1 unsuccessful {2}: 3 is in row 0.
    assert_eq!((app.tab, app.selected()), (Tab::Signals, 0));
    press(&mut app, KeyCode::Enter);
    let mut listed = listed_ids(&app);
    listed.sort();
    assert_eq!(listed, [id(3), id(4)]);
}

/// The signal names job 1, then jobs 1 and 2, then job 2 alone. Only its
/// jobs at the poll between lead from the first set to the last. Job 4 is
/// a problem too, so a list that lost its focus would show it.
#[test]
fn going_back_lists_the_held_job_after_two_polls_changed_the_signal_on_the_stack() {
    let held = |n| json!({"id": id(n), "held": "awaiting capture"});
    let steady = settled(3, "steady", "pass");
    let mut app = Monitor::new();
    app.feed(snapshot(vec![held(1), steady.clone()]), Duration::ZERO);
    open_signal(&mut app, "held-record");
    assert_eq!(listed_ids(&app), vec![id(1)]);
    press(&mut app, KeyCode::Char('3'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec![id(3)]);
    for jobs in [
        vec![held(1), held(2), steady.clone()],
        vec![
            settled(1, "first", "pass"),
            held(2),
            steady,
            settled(4, "other", "unsuccessful"),
        ],
    ] {
        app.feed(snapshot(jobs), Duration::ZERO);
    }
    control(&mut app, 'o');
    assert_eq!(app.tab, Tab::Profiles);
    let listed: Vec<(String, &str)> = (0..app.listed.len())
        .map(|row| app.job(row).unwrap())
        .map(|(job, outcome)| (job.id.clone(), outcome.label.as_str()))
        .collect();
    assert_eq!(listed, [(id(2), "held")]);
}

#[test]
fn f_clears_a_focus_and_the_back_stack_keeps_at_most_its_depth() {
    let mut app = profiles(3);
    for _ in 0..BACK_DEPTH + 5 {
        app.tab = Tab::Profiles;
        press(&mut app, KeyCode::Enter);
    }
    assert_eq!(app.back.len(), BACK_DEPTH);
    assert!(
        app.back[0].focus.is_some(),
        "the first entry, which held no focus, is the one dropped"
    );
    assert!(app.focus.is_some());
    press(&mut app, KeyCode::Char('f'));
    assert!(app.focus.is_none());
    assert_eq!(app.filter, JobFilter::All);
}

#[test]
fn a_search_on_another_tab_leaves_the_jobs_list_and_filter_alone() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p");
    press(&mut app, KeyCode::Enter);
    let jobs = listed_ids(&app);
    for tab in ['2', '3', '5'] {
        press(&mut app, KeyCode::Char(tab));
        press(&mut app, KeyCode::Char('/'));
        keys(&mut app, "violation");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);
        assert!(app.search(app.tab).is_empty());
    }
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(app.search(Tab::Jobs), "p");
    assert_eq!(listed_ids(&app), jobs);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter, JobFilter::Problems);
}

#[test]
fn two_job_searches_and_two_escapes_restore_the_filter_the_first_replaced() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p2");
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.search(Tab::Jobs), "p");
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p1");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.filter, JobFilter::All);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.filter, JobFilter::Problems);
    assert_eq!(listed_ids(&app), vec![id(1)]);
}

#[test]
fn enter_on_an_empty_search_keeps_the_previous_query() {
    let mut app = loaded(Vec::new());
    app.tab = Tab::Jobs;
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "p");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('/'));
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.search(Tab::Jobs), "p");
    assert_eq!(app.filter, JobFilter::All);
}

#[test]
fn a_view_search_without_a_match_stays_on_its_origin_and_backspace_searches_again() {
    let mut app = profiles(30);
    app.select(5);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "profile-02x");
    assert_eq!(app.selected(), 5);
    press(&mut app, KeyCode::Backspace);
    assert!(
        app.row_text(Tab::Profiles, app.selected())
            .contains("profile-02")
    );
}

/// The workload stands in an ordinary campaign, or in a calibration where one of
/// its two runs alone is a control. Rejects a comparison that opens no job or
/// another workload's, also where its runs are of two classes.
#[test]
fn a_seed_sensitive_signal_flags_and_opens_only_its_workload() {
    for (campaign, class) in [("c", None), ("calibration", Some("control"))] {
        let workload = |n: usize, variant: &str, class: Option<&str>, end: &str| {
            json!({"id": id(n), "profile": "p", "campaign": campaign, "run": n,
                   "variant": variant, "class": class, "seed": n, "state": "settled",
                   "result": {"attempt": 1, "class": end},
                   "attempts": [{"number": 1, "attempt": format!("{}-0001", id(n))}]})
        };
        let mut app = Monitor::new();
        let jobs = vec![
            workload(1, "v", class, "pass"),
            workload(2, "v", None, "violation"),
            workload(3, "w", None, "pass"),
        ];
        app.feed(snapshot(jobs), Duration::ZERO);
        let Some(row) = app
            .signals()
            .iter()
            .position(|signal| signal.detector == "seed-sensitive")
        else {
            panic!("{:?}", app.signals());
        };
        assert!(
            app.naming(&id(1))
                .any(|signal| signal.detector == "seed-sensitive")
        );
        assert!(app.flag(&id(3)).is_none());
        app.tab = Tab::Signals;
        app.select(row);
        assert!(app.can_drill());
        press(&mut app, KeyCode::Enter);
        let mut listed = listed_ids(&app);
        listed.sort();
        assert_eq!(listed, vec![id(1), id(2)], "{campaign}");
    }
}

#[test]
fn a_drilled_failure_group_follows_a_finding_added_in_a_later_snapshot() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation"), settled(2, "q", "violation")];
    let first = vec![group("violation", "02aa", &[format!("{}-0001", id(1))])];
    app.feed(with_groups(jobs.clone(), first), Duration::ZERO);
    app.tab = Tab::Findings;
    press(&mut app, KeyCode::Enter);
    assert_eq!(listed_ids(&app), vec![id(1)]);
    let both = vec![group(
        "violation",
        "02aa",
        &[format!("{}-0001", id(1)), format!("{}-0001", id(2))],
    )];
    app.feed(with_groups(jobs, both), Duration::ZERO);
    let mut listed = listed_ids(&app);
    listed.sort();
    assert_eq!(listed, vec![id(1), id(2)]);
}

/// A group is opened while it holds one profile, and the next snapshot adds
/// a finding of a second. Rejects a title that names the first profile alone
/// over the jobs of both.
#[test]
fn the_label_of_an_opened_failure_group_follows_its_profiles() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation"), settled(2, "q", "violation")];
    let first = vec![group("violation", "02aa", &[format!("{}-0001", id(1))])];
    app.feed(with_groups(jobs.clone(), first), Duration::ZERO);
    app.tab = Tab::Findings;
    press(&mut app, KeyCode::Enter);
    let label = |app: &App| app.focus.as_ref().unwrap().label.clone();
    assert_eq!(label(&app), "violation in p");
    let mut both = group(
        "violation",
        "02aa",
        &[format!("{}-0001", id(1)), format!("{}-0001", id(2))],
    );
    both["profiles"] = json!(["p", "q"]);
    app.feed(with_groups(jobs.clone(), vec![both]), Duration::ZERO);
    assert_eq!(
        (label(&app).as_str(), app.listed.len()),
        ("violation in p,q", 2)
    );
    app.feed(with_groups(jobs, Vec::new()), Duration::ZERO);
    assert_eq!(label(&app), "violation in p,q", "a group that is gone");
}

/// A signal is selected in row 0, and a search is opened on it. The next
/// snapshot adds a job to the signal, which changes its key, and puts a
/// worse one in row 0. Rejects a selection, and an origin that Esc returns
/// to, that stay in the row and so stand on the other signal.
#[test]
fn a_signal_keeps_its_selection_and_its_search_when_a_poll_changes_its_key() {
    let first = settled(1, "a", "unsuccessful");
    let grown = |more: usize| {
        let mut jobs = vec![first.clone(), settled(9, "z", "engine-failure")];
        jobs.extend((2..2 + more).map(|n| settled(n, "b", "unsuccessful")));
        snapshot(jobs)
    };
    for searching in [false, true] {
        let mut app = Monitor::new();
        app.feed(snapshot(vec![first.clone()]), Duration::ZERO);
        app.tab = Tab::Signals;
        assert_eq!(app.signals()[0].title, "unsuccessful in 1 job(s)");
        if searching {
            press(&mut app, KeyCode::Char('/'));
            keys(&mut app, "nothing");
        }
        for (more, title) in [
            (1, "unsuccessful in 2 job(s)"),
            (2, "unsuccessful in 3 job(s)"),
        ] {
            app.feed(grown(more), Duration::ZERO);
            assert_eq!(
                app.signals()[app.selected()].title,
                title,
                "searching: {searching}"
            );
        }
        if searching {
            app.select(0);
            press(&mut app, KeyCode::Esc);
            assert_eq!(
                app.signals()[app.selected()].title,
                "unsuccessful in 3 job(s)",
                "Esc returns to the signal the search started from"
            );
        }
    }
}

/// One job has two findings of its children, in two failure groups, and a
/// third group names another job. The signal of the second group is selected,
/// opened and returned to, or left by a search that selects the third. Two
/// polls each add a finding to that group, which changes the key of its
/// signal, and the second brings a group that sorts ahead; or the second of
/// them takes the group away. Rejects the first group as its successor, since
/// both name the one job, and the saved row for a group that is there.
#[test]
fn a_failure_group_s_signal_is_followed_to_its_own_group_alone() {
    let (child, other) = (format!("{}-0001-b", id(1)), format!("{}-0001", id(3)));
    let shown = |findings: usize| {
        let mut second = vec![child.clone()];
        second.extend((1..findings).map(|n| format!("{}-000{n}", id(2))));
        let mut third = group("violation", "02cc", std::slice::from_ref(&other));
        third["profiles"] = json!(["q"]);
        let mut groups = vec![
            group("violation", "02aa", &[format!("{}-0001-a", id(1))]),
            group("violation", "02bb", &second),
            third,
        ];
        if findings == 0 {
            groups.remove(1);
        }
        if findings == 3 {
            let mut ahead = group("violation", "02dd", &[format!("{}-0009", id(3))]);
            ahead["profiles"] = json!(["o"]);
            groups.push(ahead);
        }
        let jobs = (1..4).map(|n| settled(n, "p", "violation")).collect();
        with_groups(jobs, groups)
    };
    for (polls, wanted) in [([2, 3], &child), ([2, 0], &other)] {
        for route in ["selection", "return", "search"] {
            let mut app = Monitor::new();
            app.feed(shown(1), Duration::ZERO);
            app.tab = Tab::Signals;
            app.select(1);
            if route == "return" {
                press(&mut app, KeyCode::Enter);
            }
            if route == "search" {
                press(&mut app, KeyCode::Char('/'));
                keys(&mut app, "in q");
                assert_eq!(app.selected(), 2);
            }
            for findings in polls {
                app.feed(shown(findings), Duration::ZERO);
            }
            if route == "return" {
                control(&mut app, 'o');
            }
            if route == "search" {
                press(&mut app, KeyCode::Esc);
            }
            let selected = &app.signals()[app.selected()];
            assert_eq!(&selected.subjects[0], wanted, "{route}, {polls:?}");
        }
    }
}

/// The signal of a failure group is selected, opened and returned to, or left by
/// a search. The next saved snapshot holds the same group with two other
/// findings, one of the same job, and ahead of it a group of another identity
/// with a third finding of that job. Rejects a group that counts as gone since
/// it keeps none of its findings, and the other group as its successor by the
/// job.
#[test]
fn a_failure_group_s_signal_is_followed_by_the_key_of_its_group() {
    let finding = |n: usize, child: &str| format!("{}-{child}", id(n));
    let jobs: Vec<_> = (1..4).map(|n| settled(n, "p", "violation")).collect();
    let named = |identity: &str, profile: &str, findings: &[String]| {
        let mut row = group("violation", identity, findings);
        row["profiles"] = json!([profile]);
        row
    };
    let other = named("02cc", "q", &[finding(3, "0001")]);
    let first = vec![named("02bb", "p", &[finding(1, "0001-a")]), other.clone()];
    let next = vec![
        named("02aa", "o", &[finding(1, "0003-c")]),
        named("02bb", "p", &[finding(1, "0002-b"), finding(2, "0001")]),
        other,
    ];
    for route in ["selection", "return", "search"] {
        let mut app = Monitor::new();
        app.feed(with_groups(jobs.clone(), first.clone()), Duration::ZERO);
        app.tab = Tab::Signals;
        assert_eq!(app.signals()[0].subjects, [finding(1, "0001-a")]);
        if route == "return" {
            press(&mut app, KeyCode::Enter);
        }
        if route == "search" {
            press(&mut app, KeyCode::Char('/'));
            keys(&mut app, "in q");
            assert_eq!(app.selected(), 1);
        }
        app.feed(with_groups(jobs.clone(), next.clone()), Duration::ZERO);
        if route == "return" {
            let mut listed = listed_ids(&app);
            listed.sort();
            assert_eq!(listed, [id(1), id(2)]);
            control(&mut app, 'o');
        }
        if route == "search" {
            press(&mut app, KeyCode::Esc);
        }
        let selected = &app.signals()[app.selected()];
        let wanted = [finding(1, "0002-b"), finding(2, "0001")];
        assert_eq!(selected.subjects, wanted, "{route}");
    }
}

/// A closed failure group X stands ahead of an open one, Y, and its finding,
/// whose id holds a tab, reads like the finding of Y. The signal of Y is
/// selected, opened and returned to, or left by a search. Then X is open with a
/// finding of another job, and Y has one more. Rejects a signal whose group is
/// looked up by what its findings read like, which takes the job of Y to X.
#[test]
fn a_failure_group_s_signal_is_not_taken_for_one_that_reads_alike() {
    let jobs: Vec<_> = (1..5).map(|n| settled(n, "p", "violation")).collect();
    let named = |identity: &str, profile: &str, findings: &[String], unresolved: u64| {
        let mut row = group("violation", identity, findings);
        row["profiles"] = json!([profile]);
        row["unresolved"] = json!(unresolved);
        row
    };
    let tabbed = format!("{}-0001-a\tb", id(1));
    let clean = format!("{}-0001-a b", id(1));
    let other = named("02cc", "q", &[format!("{}-0001", id(4))], 1);
    let first = vec![
        named("02aa", "x", &[tabbed], 0),
        named("02bb", "y", std::slice::from_ref(&clean), 1),
        other.clone(),
    ];
    let (joined, far) = (format!("{}-0001", id(2)), format!("{}-0001", id(3)));
    let wanted = [clean, joined];
    let next = vec![
        named("02aa", "x", &[far], 1),
        named("02bb", "y", &wanted, 2),
        other,
    ];
    for route in ["selection", "return", "search"] {
        let mut app = Monitor::new();
        app.feed(with_groups(jobs.clone(), first.clone()), Duration::ZERO);
        app.tab = Tab::Signals;
        let row = (app.signals().iter())
            .position(|signal| signal.title.ends_with("in y"))
            .unwrap();
        app.select(row);
        let groups = &app.derived().unwrap().snapshot.failure_groups;
        assert_eq!(groups[0].findings, groups[1].findings, "premise");
        if route == "return" {
            press(&mut app, KeyCode::Enter);
        }
        if route == "search" {
            press(&mut app, KeyCode::Char('/'));
            keys(&mut app, "in q");
            assert_ne!(app.selected(), row);
        }
        app.feed(with_groups(jobs.clone(), next.clone()), Duration::ZERO);
        if route == "return" {
            let mut listed = listed_ids(&app);
            listed.sort();
            assert_eq!(listed, [id(1), id(2)]);
            control(&mut app, 'o');
        }
        if route == "search" {
            press(&mut app, KeyCode::Esc);
        }
        let selected = &app.signals()[app.selected()];
        assert_eq!(selected.subjects, wanted, "{route}");
    }
}

/// One job has two findings whose replays diverged, and a third finding names
/// another job. The signal of the second is selected, or a search leaves it for
/// the third, and then that finding is disposed `resolved`. Rejects the signal
/// of the first finding as its successor, which names the same job and another
/// finding: the row counts, where the third stands now.
#[test]
fn a_triage_signal_that_is_gone_is_not_followed_to_another_finding_of_its_job() {
    let first = format!("{}-0001-a", id(1));
    let second = format!("{}-0001-b", id(1));
    let other = format!("{}-0001", id(2));
    let shown = |resolved: bool| {
        let finding = |id: &String, profile: &str, resolved: bool| {
            json!({"id": id, "resolved": resolved,
                   "verified": {"kind": "violation",
                                "admission": {"job": {"experiment": {"profile": profile}}}},
                   "triage": {"latest": {"state": "complete", "status": "diverged"},
                              "stalled": false, "limit_hit": null}})
        };
        parsed(json!({
            "jobs": [settled(1, "p", "violation"), settled(2, "q", "violation")],
            "findings": [finding(&first, "p", false), finding(&second, "p", resolved),
                         finding(&other, "q", false)],
        }))
    };
    for searching in [false, true] {
        let mut app = Monitor::new();
        app.feed(shown(false), Duration::ZERO);
        app.tab = Tab::Signals;
        app.select(1);
        assert_eq!(app.signals()[1].subjects, std::slice::from_ref(&second));
        if searching {
            press(&mut app, KeyCode::Char('/'));
            keys(&mut app, "for q");
            assert_eq!(app.selected(), 2);
        }
        app.feed(shown(true), Duration::ZERO);
        if searching {
            press(&mut app, KeyCode::Esc);
        }
        let selected = &app.signals()[app.selected()];
        assert_eq!(&selected.subjects[0], &other, "searching: {searching}");
    }
}

#[test]
fn n_on_the_last_matching_row_wraps_to_the_first_match() {
    let mut app = profiles(5);
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "profile-");
    press(&mut app, KeyCode::Enter);
    let last = app.rows(Tab::Profiles) - 1;
    app.select(last);
    press(&mut app, KeyCode::Char('n'));
    assert!(app.selected() < last);
}

#[test]
fn control_letters_do_not_enter_the_search_query() {
    let mut app = profiles(5);
    press(&mut app, KeyCode::Char('/'));
    control(&mut app, 'u');
    keys(&mut app, "p");
    assert_eq!(app.search(Tab::Profiles), "p");
}

#[test]
fn a_paste_extends_an_open_search_and_is_dropped_otherwise() {
    let mut app = profiles(30);
    app.paste("q");
    assert_eq!(
        app.tab,
        Tab::Profiles,
        "a paste outside a search does nothing"
    );
    press(&mut app, KeyCode::Char('/'));
    app.paste("profile-02");
    assert_eq!(app.search(Tab::Profiles), "profile-02");
    assert!(
        app.row_text(Tab::Profiles, app.selected())
            .contains("profile-02")
    );
}

#[test]
fn the_age_shows_whole_seconds_then_whole_minutes() {
    assert_eq!(age_text(12_345), "12s");
    assert_eq!(age_text(59_999), "59s");
    assert_eq!(age_text(125_000), "2m");
    assert_eq!(age_text(3_725_000), "1h02m");
    assert_eq!(age_text(90_000_000), "1d01h");
    assert_eq!(age_text_lasts(12_345), 655);
    assert_eq!(age_text_lasts(125_000), 55_000);
    assert_eq!(age_text_lasts(91_800_000), 1_800_000);
}

/// The one timer of the loop fires when the shown age string next changes,
/// or when the snapshot turns stale if that comes first, and never without
/// a snapshot.
#[test]
fn the_age_tick_is_due_when_the_shown_age_or_staleness_next_changes() {
    let mut app = Monitor::new();
    let now = Instant::now();
    assert!(app.next_age_change(now).is_none());
    let shown = loaded(Vec::new()).shown();
    app.feed(shown, Duration::ZERO);
    let fetched = app.fetched_at.unwrap();
    let at = fetched + Duration::from_millis(12_300);
    let (age, stale) = app.age(at).unwrap();
    assert_eq!((age_text(age), stale), ("12s".to_owned(), false));
    let tick = app.next_age_change(at).unwrap();
    assert!(tick <= fetched + Duration::from_millis(13_000), "{tick:?}");
    assert_ne!(age_text(app.age(tick).unwrap().0), "12s");
    // A 15 s poll of a 5 ms fetch is due 30 s after it returned. Once the
    // age reads in minutes, the tick still lands on the stale turn.
    app.fetch_ms = Some(0);
    app.snapshot_fetch_ms = Some(0);
    let at = fetched + Duration::from_millis(29_500);
    assert!(!app.age(at).unwrap().1);
    let tick = app.next_age_change(at).unwrap();
    assert!(tick <= fetched + Duration::from_millis(30_001), "{tick:?}");
    let at = fetched + Duration::from_secs(70);
    assert!(app.age(at).unwrap().1, "70 s after a 15 s poll is stale");
    assert_eq!(
        app.next_age_change(at),
        Some(fetched + Duration::from_secs(120))
    );
}

fn flashed(app: &App) -> String {
    app.flash_at(Instant::now())
        .map(|flash| flash.text.clone())
        .unwrap_or_default()
}

/// A key that cannot act says why instead of doing nothing.
#[test]
fn keys_that_cannot_act_flash_the_reason() {
    let mut app = loaded(Vec::new());
    press(&mut app, KeyCode::Char('j'));
    assert!(
        flashed(&app).contains("acts on every list"),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('2'));
    press(&mut app, KeyCode::Char('f'));
    assert!(
        flashed(&app).contains("f (filter) acts on Jobs"),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('n'));
    assert!(flashed(&app).contains("need a search"), "{}", flashed(&app));
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "zzz");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('n'));
    assert!(
        flashed(&app).contains("no match for \"zzz\""),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('4'));
    press(&mut app, KeyCode::Enter);
    assert!(flashed(&app).starts_with("enter:"), "{}", flashed(&app));
    keys(&mut app, "gx");
    assert!(
        flashed(&app).contains("gx is not a key"),
        "{}",
        flashed(&app)
    );
    assert_eq!(app.pending(), None);
}

#[test]
fn a_flash_expires_after_its_deadline_and_wakes_the_loop() {
    let mut app = loaded(Vec::new());
    app.notify(Level::Info, "hello");
    let now = Instant::now();
    let until = app.flash_at(now).unwrap().until;
    assert!(app.next_change(now).unwrap() <= until);
    assert!(app.flash_at(until).is_none());
}

/// `p` holds new snapshots while the shown one stays; resuming applies the
/// newest held one.
#[test]
fn pause_holds_snapshots_until_resume_applies_the_newest() {
    let mut app = loaded(Vec::new());
    press(&mut app, KeyCode::Char('p'));
    assert!(app.paused);
    let jobs = (0..5).map(|n| settled(n, "p", "violation")).collect();
    app.feed(snapshot(jobs), Duration::ZERO);
    app.feed(snapshot(vec![settled(7, "q", "violation")]), Duration::ZERO);
    assert!(app.holding());
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 3);
    press(&mut app, KeyCode::Char('p'));
    assert!(!app.paused && !app.holding());
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 1);
    assert!(
        app.take_resumed().is_some(),
        "the replaced snapshot is handed back"
    );
}

#[test]
fn y_on_a_failure_group_copies_a_replay_command_that_names_the_cgroup_root() {
    let mut app = Monitor::new();
    let jobs = vec![settled(1, "p", "violation")];
    let finding = format!("{}-0001", id(1));
    let groups = vec![group("violation", "02aa", std::slice::from_ref(&finding))];
    app.feed(with_groups(jobs, groups), Duration::ZERO);
    press(&mut app, KeyCode::Char('5'));
    assert_eq!(
        press(&mut app, KeyCode::Char('y')),
        Effect::Yank(format!(
            "campaign triage --state /state --cgroup-root \"${{CAMPAIGN_CGROUP_ROOT:?}}\" \
             --from-run {finding} --step replay"
        ))
    );
}

#[test]
fn asking_whether_y_can_copy_a_signal_costs_the_same_for_any_subject_count() {
    let named = |subjects: usize| {
        let mut app = Monitor::new();
        let finding = format!("{}-0001", id(1));
        let groups = vec![group("violation", "02aa", &[finding])];
        app.feed(
            with_groups(vec![settled(1, "p", "violation")], groups),
            Duration::ZERO,
        );
        app.tab = Tab::Signals;
        app.data_mut().signals[0].subjects = (0..subjects).map(id).collect();
        app
    };
    let median = |app: &App| {
        let mut times: Vec<Duration> = (0..51)
            .map(|_| {
                let started = std::time::Instant::now();
                assert!(std::hint::black_box(app).can(Action::Yank));
                started.elapsed()
            })
            .collect();
        times.sort();
        times[times.len() / 2]
    };
    let (small, large) = (named(100), named(100_000));
    let floor = median(&small).max(Duration::from_micros(5));
    let asked = median(&large);
    assert!(
        asked <= floor * 10,
        "{asked:?} at 10^5 subjects against {floor:?} at 100"
    );
}

#[test]
fn a_snapshot_held_while_paused_still_clears_the_shown_fetch_error() {
    let mut app = loaded(Vec::new());
    press(&mut app, KeyCode::Char('p'));
    app.fail("ssh: connection refused", Duration::ZERO);
    assert_eq!(app.error.as_deref(), Some("ssh: connection refused"));
    app.feed(snapshot(vec![settled(7, "q", "violation")]), Duration::ZERO);
    assert!(
        app.paused && app.holding(),
        "the snapshot is held, not shown"
    );
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 3);
    assert_eq!(app.error, None, "the latest fetch succeeded");
    let mut derived = app.derive(snapshot(vec![settled(8, "q", "violation")]));
    Arc::get_mut(&mut derived).unwrap().history_error = Some("history not recorded: x".into());
    app.apply(Fetch::now(Ok(derived), Duration::ZERO));
    assert!(app.paused && app.holding());
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 3);
    assert_eq!(app.error.as_deref(), Some("history not recorded: x"));
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 1);
    assert_eq!(app.error.as_deref(), Some("history not recorded: x"));
}

#[test]
fn resuming_keeps_the_error_of_a_fetch_that_failed_after_the_held_snapshot() {
    let mut app = loaded(Vec::new());
    press(&mut app, KeyCode::Char('p'));
    app.feed(snapshot(vec![settled(7, "q", "violation")]), Duration::ZERO);
    app.fail("ssh: connection refused", Duration::ZERO);
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.derived().unwrap().snapshot.jobs.len(), 1);
    assert_eq!(app.error.as_deref(), Some("ssh: connection refused"));
    app.feed(snapshot(vec![settled(8, "q", "violation")]), Duration::ZERO);
    assert_eq!(app.error, None, "a later snapshot clears the error");
}

#[test]
fn y_refuses_a_job_id_profile_or_subject_whose_display_form_differs_from_its_value() {
    let mut app = loaded(vec![
        json!({"id": "a\tb", "profile": "p\u{1b}q", "campaign": "c", "run": 0,
               "variant": "v", "state": "settled",
               "result": {"attempt": 1, "class": "violation"},
               "attempts": [{"number": 1, "attempt": "a\tb-0001"}]}),
        json!({"id": "h\tk", "held": "job binding differs"}),
    ]);
    press(&mut app, KeyCode::Char('4'));
    let row = listed_ids(&app)
        .iter()
        .position(|id| id.starts_with('a'))
        .unwrap();
    app.select(row);
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("control character"),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('3'));
    let row = app
        .derived()
        .unwrap()
        .matrix
        .rows
        .iter()
        .position(|row| row.profile.contains("\\u{1b}"))
        .unwrap();
    app.select(row);
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("control character"),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('2'));
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "held-record")
        .unwrap();
    app.select(row);
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("a subject holds a control character"),
        "{}",
        flashed(&app)
    );
}

/// The reason of a job's unavailable history holds a tab, and its display text
/// is the text that one operand of `y` has: the state path, a finding, a job or
/// a profile. The operand itself is clean, or holds that tab as well. Rejects a
/// refusal that goes by the text alone, whoever it was cleaned for, and a copy
/// of an operand that was changed for the screen.
#[test]
fn y_asks_its_own_operand_whether_the_screen_changed_it() {
    let (dirty, clean) = ("/a\tb", "/a      b");
    for (tab, operand) in [
        (Tab::Findings, "state"),
        (Tab::Findings, "finding"),
        (Tab::Signals, "finding"),
        (Tab::Jobs, "job"),
        (Tab::Profiles, "profile"),
    ] {
        for value in [clean, dirty] {
            let text =
                |name: &str, other: &str| (if name == operand { value } else { other }).to_owned();
            let mut job = settled(1, &text("profile", "p"), "violation");
            job["id"] = json!(text("job", &id(1)));
            let mut held = settled(2, "q", "pass");
            held["attempts_held"] = json!({"held": dirty});
            let mut app = Monitor::new();
            app.feed(
                parsed(json!({
                    "state": text("state", "/state"), "jobs": [job, held],
                    "failure_groups": [group("violation", "02aa", &[text("finding", "a-0001")])],
                })),
                Duration::ZERO,
            );
            app.tab = tab;
            let row = (0..app.rows(tab)).position(|row| match tab {
                Tab::Signals => app.signals()[row].detector == "failure-group",
                Tab::Jobs => app.job(row).unwrap().0.profile == "p",
                Tab::Profiles => app.derived().unwrap().matrix.rows[row].profile != "q",
                _ => true,
            });
            app.select(row.unwrap());
            let copied = press(&mut app, KeyCode::Char('y'));
            let case = format!("{operand} {value:?} on {}: {copied:?}", tab.name());
            if value == dirty {
                assert_eq!(copied, Effect::None, "{case}");
                assert!(flashed(&app).contains("control character"), "{case}");
            } else {
                let Effect::Yank(copied) = copied else {
                    panic!("{case}: {}", flashed(&app));
                };
                assert!(copied.contains(clean), "{case}");
            }
        }
    }
}

/// The first finding of a group is resolved, and its id reads like the one of an
/// open finding of another group once the tab of that one is expanded, so the
/// rows of the two cannot be told apart by what the screen has. Rejects a
/// command for the resolved one, and a refusal for a group whose open finding
/// has an id that no other one reads like.
#[test]
fn y_takes_no_command_for_a_finding_whose_id_another_one_reads_like() {
    let asked = |other: &str, findings: [(&str, bool); 2]| {
        let rows = [(other, false), findings[0], findings[1]].map(|(id, resolved)| {
            json!({"id": id, "resolved": resolved, "triage": null,
                   "verified": {"kind": "violation",
                                "admission": {"job": {"experiment": {"profile": "p"}}}}})
        });
        let mut app = Monitor::new();
        app.feed(
            parsed(json!({"findings": rows, "failure_groups": [
                group("violation", "02aa", &findings.map(|(id, _)| id.to_owned())),
                group("violation", "03bb", &[other.to_owned()]),
            ]})),
            Duration::ZERO,
        );
        app.tab = Tab::Findings;
        (press(&mut app, KeyCode::Char('y')), flashed(&app))
    };
    let (dirty, clean) = ("a\tb", "a       b");
    let (copied, said) = asked(dirty, [(clean, true), ("c", false)]);
    assert_eq!(copied, Effect::None);
    assert!(said.contains("control character"), "{said}");
    for (other, findings) in [
        ("z", [(clean, true), ("c", false)]),
        (dirty, [("c", false), (clean, true)]),
    ] {
        let (copied, said) = asked(other, findings);
        let Effect::Yank(copied) = copied else {
            panic!("{other:?} beside {findings:?}: {said}");
        };
        assert!(copied.contains(" --from-run c --step replay"), "{copied}");
    }
}

#[test]
fn y_refuses_subjects_past_the_copy_bound() {
    let mut app = Monitor::new();
    let finding = format!("{}-0001", id(1));
    let groups = vec![group("violation", "02aa", std::slice::from_ref(&finding))];
    app.feed(
        with_groups(vec![settled(1, "p", "violation")], groups),
        Duration::ZERO,
    );
    app.tab = Tab::Signals;
    app.data_mut().signals[0].subjects = (0..17).map(|_| "x".repeat(1 << 20)).collect();
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("the subjects exceed"),
        "{}",
        flashed(&app)
    );
}

#[test]
fn y_copies_the_selected_job_id_and_flashes_when_nothing_is_selected() {
    let mut app = loaded(Vec::new());
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("acts on every list"),
        "{}",
        flashed(&app)
    );
    press(&mut app, KeyCode::Char('4'));
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::Yank(id(1)));
    assert_eq!(flashed(&app), "asked the terminal to copy the job id");
    press(&mut app, KeyCode::Char('/'));
    keys(&mut app, "nothing");
    press(&mut app, KeyCode::Enter);
    assert_eq!(press(&mut app, KeyCode::Char('y')), Effect::None);
    assert!(
        flashed(&app).contains("no job is selected"),
        "{}",
        flashed(&app)
    );
}

#[test]
fn groups_whose_places_differ_in_a_sanitized_character_keep_two_keys() {
    let build = "b".repeat(64);
    let row = |place: &str, finding: &str| {
        json!({"kind": "panic", "identity": null, "cause": null, "place": place, "build": build,
               "reason": "the run panicked", "findings": [finding], "profiles": ["p"],
               "runs": [0], "unresolved": 1})
    };
    let groups = vec![
        row("src/a\tb.rs:1:1", "x-0001"),
        row("src/a   b.rs:1:1", "y-0001"),
    ];
    let derived = Derived::observe(with_groups(Vec::new(), groups), &mut History::in_memory());
    let shown: Vec<_> = derived.snapshot.failure_groups.iter().collect();
    assert_eq!(shown[0].place.as_deref(), Some("src/a   b.rs:1:1"));
    assert_eq!(shown[0].place, shown[1].place);
    let keys = &derived.keys[Tab::Findings.index()];
    let fetched = |place: &str| format!("5:panic@64:{build}{place}");
    assert_eq!(
        keys[..],
        [fetched("src/a\tb.rs:1:1"), fetched("src/a   b.rs:1:1")]
    );
}
