//! Rendering tests: every view draws at the minimum size, a table keeps its
//! selected row on screen and names the rows it shows, detail panes count
//! what they cannot show, copy-paste commands quote snapshot text, and the
//! header's age and staleness follow the poll schedule.

use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;
use serde_json::{Value, json};

use super::*;
use crate::poll::{Clocks, Fetch};
use crate::state::JobFilter;
use crate::state::tests::{Monitor, four_finishes, key, parsed};
use crate::tui::theme::{ColorDepth, Glyphs};
use ratatui::style::Modifier;

fn job(n: usize, profile: &str, class: &str) -> Value {
    json!({"id": format!("{n:064x}"), "profile": profile, "campaign": "c", "run": n,
           "variant": "v1", "state": "settled", "attempts_allowed": 3,
           "result": {"attempt": 1, "class": class},
           "attempts": [{"number": 1, "attempt": format!("{n:064x}-0001"), "intent_ms": 1,
                         "finished_ms": 9, "finished": {"class": class, "binding": "matching"},
                         "sim": {"cause": "violation, violating Progress"}}]})
}

fn app(jobs: Vec<Value>, extra: Value) -> Monitor {
    let mut snapshot = json!({
        "format": 1, "observed_ms": 5_000_000, "state": "/state",
        "config": {"verified": {"config": {"wall": 1800, "slots": 1}}},
        "variants": {"v1": {"turns": 20000}},
        "jobs": jobs,
    });
    for (key, value) in extra.as_object().unwrap() {
        snapshot[key] = value.clone();
    }
    let mut app = Monitor::new();
    app.feed(parsed(snapshot), Duration::from_millis(3));
    app
}

fn theme() -> Theme {
    Theme::resolve(ColorDepth::Ansi16, Glyphs::Unicode)
}

fn screen(app: &App, width: u16, height: u16) -> String {
    let theme = theme();
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let keymap = Keymap::default_map();
    terminal
        .draw(|frame| draw(frame, app, &theme, &keymap))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn findings() -> Value {
    json!({
        "findings": [{"id": "a-0001", "blocker": true,
                      "verified": {"admission": {"job": {"experiment": {"profile": "get", "run": 0}}}},
                      "triage": {"latest": {"status": "reproduced"}}}],
        "release_blockers": ["a-0001"],
        "failure_groups": [{"kind": "violation", "identity": "02aa",
                            "cause": "violation, violating Progress",
                            "findings": ["a-0001"], "profiles": ["get"], "runs": [0],
                            "unresolved": 1}],
    })
}

#[test]
fn every_tab_renders_at_every_supported_size_and_names_its_content() {
    let mut app = app(
        vec![
            job(0, "get", "violation"),
            json!({"id": "bad", "held": "job binding differs"}),
        ],
        findings(),
    );
    for (tab, expected) in [
        (Tab::Overview, "1 held"),
        (Tab::Signals, "violating Progress"),
        (Tab::Profiles, "get"),
        (Tab::Jobs, "violation"),
        (Tab::Findings, "<text>"),
    ] {
        app.tab = tab;
        let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
        assert!(!shown.contains("enlarge the terminal"), "{tab:?}: {shown}");
        assert!(
            shown.contains(expected),
            "{tab:?} at the minimum lacks {expected:?}: {shown}"
        );
        for (width, height) in [(MIN_WIDTH - 1, MIN_HEIGHT), (MIN_WIDTH, MIN_HEIGHT - 1)] {
            let shown = screen(&app, width, height);
            assert!(
                shown.contains("enlarge the terminal"),
                "{width}x{height}: {shown}"
            );
        }
    }
    for (width, height) in [(80, 24), (120, 40), (200, 55)] {
        for (tab, expected) in [
            (Tab::Overview, "release blockers"),
            (Tab::Signals, "violating Progress"),
            (Tab::Profiles, "get"),
            (Tab::Jobs, "violation"),
            (Tab::Findings, "<id> = a-0001"),
        ] {
            app.tab = tab;
            let shown = screen(&app, width, height);
            assert!(
                shown.contains(expected),
                "{tab:?} at {width}x{height} lacks {expected:?}"
            );
        }
    }
}

#[test]
fn a_terminal_below_the_minimum_size_shows_the_signal_counts_and_the_minimum() {
    let mut app = app(
        vec![
            job(0, "get", "violation"),
            job(1, "put", "unsuccessful"),
            job(2, "del", "engine-failure"),
        ],
        findings(),
    );
    let critical = app
        .signals()
        .iter()
        .filter(|s| s.severity == Severity::Critical)
        .count();
    let warning = app
        .signals()
        .iter()
        .filter(|s| s.severity == Severity::Warning)
        .count();
    assert!(critical > 0 && warning > 0 && critical != warning);
    let shown = screen(&app, 40, 12);
    assert!(
        shown.contains(&format!("!! {critical} critical · ! {warning} warning")),
        "{shown}"
    );
    assert!(shown.contains("enlarge the terminal to 60x16"), "{shown}");
    assert!(shown.contains("q quits"), "{shown}");
    app.help = true;
    assert!(screen(&app, 40, 12).contains("ctrl-c quits"));
}

/// Rejects a zero in the place of a count that nothing was observed for: a
/// compact screen says that it waits, then why the fetch failed, and counts
/// from the first snapshot on. Rejects as well an error whose long source
/// command takes the room of its cause.
#[test]
fn compact_counts_wait_for_the_first_snapshot() {
    let mut app = Monitor::new();
    let first = |shown: &str| shown.lines().next().unwrap().trim_end().to_owned();
    let waiting = first(&screen(&app, MIN_WIDTH - 1, MIN_HEIGHT));
    app.source = format!("ssh -- {} campaign status", "h".repeat(200));
    let error = format!("`{}` exited with exit status: 255: refused", app.source);
    app.fail(&error, Duration::from_secs(1));
    let failed = screen(&app, MIN_WIDTH, 3);
    app.feed(parsed(json!({})), Duration::from_millis(3));
    let counted = first(&screen(&app, MIN_WIDTH, 3));
    assert_eq!(counted, "!! 0 critical · ! 0 warning");
    assert_eq!(
        [waiting, first(&failed)],
        [
            "waiting for the first snapshot from test",
            "exited with exit status: 255: refused"
        ],
    );
    assert!(failed.contains("enlarge the terminal"), "{failed}");
    assert!(failed.contains("q quits"), "{failed}");
}

/// `p` is pressed ahead of the first snapshot, so the one that comes is held
/// and nothing is counted. Rejects a small screen that goes on waiting for
/// it, and one that says so no more once a later poll fails.
#[test]
fn a_snapshot_held_ahead_of_the_first_one_is_named_on_a_small_screen() {
    let mut app = Monitor::new();
    key(&mut app, KeyCode::Char('p').into());
    let held = "a snapshot is held while paused; p shows it";
    assert!(!screen(&app, 59, 16).contains(held));
    app.feed(parsed(json!({})), Duration::ZERO);
    for (width, height) in [(59, 16), (80, 24)] {
        let shown = screen(&app, width, height);
        assert!(shown.contains(held), "{shown}");
        assert!(!shown.contains("waiting for"), "{shown}");
    }
    app.fail("ssh: refused", Duration::ZERO);
    let shown = screen(&app, 59, 16);
    assert!(shown.starts_with("ssh: refused "), "{shown}");
    assert!(shown.contains(held), "{shown}");
}

/// A saved snapshot whose path alone takes more than the two rows of the
/// first line, and a program of such a path. Rejects a first line that is
/// full of the path and cuts the cause.
#[test]
fn the_first_line_of_a_small_screen_names_the_cause_ahead_of_a_long_path() {
    let missing = format!("/{}/snap.json", "d".repeat(150));
    let refused = "No such file or directory (os error 2)";
    for source in [
        crate::source::Source::File(missing.clone().into()),
        crate::source::Source::local(&missing, "/s"),
    ] {
        let error = source.fetch(crate::source::Limits::default()).unwrap_err();
        assert_eq!(error, format!("{missing}: {refused}"));
        let mut app = Monitor::new();
        app.source = source.describe();
        app.fail(&error, Duration::ZERO);
        let shown = screen(&app, 59, 3).replace('\n', "");
        assert!(shown.contains("d/snap.json: No such file"), "{shown}");
        assert!(shown.contains("(os error 2)"), "{shown}");
    }
}

#[test]
fn the_overview_at_the_minimum_size_lists_signal_rows() {
    let app = app(vec![job(0, "get", "violation")], findings());
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(shown.contains(&app.signals()[0].title[..20]), "{shown}");
}

#[test]
fn outcomes_that_do_not_fit_are_counted_in_a_more_row() {
    let classes = [
        "violation",
        "unsuccessful",
        "engine-failure",
        "signal",
        "incomplete",
        "disagreement",
        "rejected",
        "oom",
        "watchdog",
        "interrupted",
    ];
    let jobs = classes
        .iter()
        .enumerate()
        .flat_map(|(n, class)| [job(2 * n, "p", class), job(2 * n + 1, "p", class)])
        .collect();
    let app = app(jobs, json!({}));
    let shown = screen(&app, 80, 24);
    let more = shown
        .lines()
        .find(|line| line.contains("more outcomes"))
        .unwrap();
    assert!(more.contains("     16  in 8 more outcomes"), "{more}");
    assert!(more.contains("+3 more"), "{more}");
    assert!(shown.contains("settled by outcome (10)"), "{shown}");
}

/// Two rules of one failure share the 32 columns that Overview leaves for a
/// name at 69. Rejects two rows that read alike and say of no cut.
#[test]
fn the_overview_marks_cut_settled_outcome_names() {
    let rules = [
        "a required witness never fired",
        "a required witness was never armed",
    ];
    let jobs = [rules[0], rules[0], rules[1]].into_iter().enumerate();
    let jobs = jobs.map(|(n, rule)| {
        let mut row = job(n, "cluster-broad", "unsuccessful");
        row["attempts"][0]["sim"] = json!({"unsuccessful": rule});
        row
    });
    let app = app(jobs.collect(), json!({}));
    for (width, names) in [
        (
            120,
            [
                "2  unsuccessful: a required witness never fired ",
                "1  unsuccessful: a required witness was never armed ",
            ],
        ),
        (
            69,
            [
                "2  unsuccessful: a required witnes…│",
                "1  unsuccessful: a required witnes…│",
            ],
        ),
    ] {
        let shown = screen(&app, width, 32);
        for name in names {
            assert!(shown.contains(name), "{width} lacks {name:?}: {shown}");
        }
    }
}

#[test]
fn the_selected_job_stays_visible_in_a_list_longer_than_the_screen() {
    let jobs = (0..500)
        .map(|n| job(n, &format!("profile-{n:03}"), "violation"))
        .collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Jobs;
    app.selections[Tab::Jobs.index()] = 499;
    let shown = screen(&app, 120, 40);
    let table = above(&shown, " job · paths under");
    assert!(table.contains("profile-499"), "{table}");
    assert!(!table.contains("profile-000"), "{table}");
    assert!(table.contains("rows 484-500 of 500"), "{table}");
    app.selections[Tab::Jobs.index()] = 0;
    let table = above(&screen(&app, 80, 24), " job · paths under").to_owned();
    assert!(table.contains("profile-000"), "{table}");
    assert!(table.contains("rows 1-"), "{table}");
}

/// The screen text above the first line containing `marker`, which must be
/// on screen.
fn above<'a>(shown: &'a str, marker: &str) -> &'a str {
    let end = shown
        .find(marker)
        .unwrap_or_else(|| panic!("no {marker:?} on screen: {shown}"));
    &shown[..end]
}

#[test]
fn the_selected_row_stays_visible_in_long_profile_and_finding_lists() {
    let jobs = (0..300)
        .map(|n| job(n, &format!("profile-{n:03}"), "pass"))
        .collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    app.selections[Tab::Profiles.index()] = 299;
    let table = above(&screen(&app, 120, 40), " workload ").to_owned();
    assert!(table.contains("profile-299"), "{table}");
    assert!(!table.contains("profile-000"), "{table}");
    let groups: Vec<Value> = (0..60)
        .map(|n| {
            json!({"kind": "violation", "identity": format!("id{n:02}"),
                        "cause": format!("cause-{n:02}"), "findings": [], "profiles": ["get"],
                        "runs": [0], "unresolved": 0})
        })
        .collect();
    let mut app = self::app(
        vec![job(0, "get", "pass")],
        json!({"failure_groups": groups}),
    );
    app.tab = Tab::Findings;
    app.selections[Tab::Findings.index()] = 59;
    let table = above(&screen(&app, 120, 40), " group · paths under").to_owned();
    assert!(table.contains("cause-59"), "{table}");
    assert!(!table.contains("cause-00"), "{table}");
    assert!(table.contains("of 60"), "{table}");
}

#[test]
fn a_held_job_shows_only_its_identity_and_reason() {
    let mut app = app(
        vec![json!({"id": "bad", "held": "job binding differs"})],
        json!({}),
    );
    app.tab = Tab::Jobs;
    let shown = screen(&app, 120, 40);
    assert!(shown.contains("held: job binding differs"), "{shown}");
    assert!(!shown.contains("seed 0"), "{shown}");
    let row = shown.lines().find(|line| line.contains("job bad")).unwrap();
    assert!(!row.contains("/0"), "{row}");
    assert!(row.contains(" - "), "{row}");
}

/// A pane of three rows at 80 columns, where the reason, the record's place and
/// the id of a held job take four, and a larger one. The table cuts the id, so the
/// pane alone gives it whole. Rejects a pane that drops the id for the place, and
/// one that leaves the place out and does not say so.
#[test]
fn a_short_pane_keeps_the_id_of_a_held_job_ahead_of_its_record_s_place() {
    let id = format!("3f{:062x}", 0xa9);
    let held = json!({"id": id, "held": "unknown job entry"});
    let mut app = app(vec![held], json!({}));
    app.tab = Tab::Jobs;
    let record = format!("jobs/3f/{id}.json");
    let notice = "enlarge the pane for the path of its record";
    for (height, place, other) in [(16, notice, &*record), (24, &*record, "enlarge")] {
        let shown = screen(&app, 80, height);
        for part in ["held: unknown job entry", &format!("job {id}"), place] {
            assert!(shown.contains(part), "lacks {part:?}: {shown}");
        }
        assert!(!shown.contains(other), "{shown}");
    }
}

/// The guide of the supervisor and the head of its `layout.rs` give the layout
/// of a state directory in the same words. The case lays two jobs of two
/// directories out by these words, one that ran and one that took a branch: the
/// record of each, the standard output of an attempt by the name that its command
/// gives it, and a stray file with the bare id beside the record, which a status
/// holds as a row of its own. It opens what the Jobs tab prints, below the state
/// directory. Rejects a path without the shard, a shard of other characters than
/// the first two, the name of a file that the attempt has not, the record given as
/// the place of the stray, and a path for a row whose id is no whole one: a held
/// row can have the name of a stray entry or the path of one for its id.
#[test]
fn an_attempt_s_printed_path_names_the_shard_of_its_job() {
    let (jobs, attempts) = ("jobs/<xx>/", "attempts/<xx>/<id>/<nnnn>/");
    let layout = format!(
        "in `{jobs}` and its attempts in `{attempts}`, where `<xx>` is the first two characters \
         of the job id"
    );
    for text in [
        include_str!("../../../campaign-supervisor/README.md"),
        include_str!("../../../campaign-supervisor/src/layout.rs"),
    ] {
        let words: Vec<&str> = text
            .split_whitespace()
            .filter(|word| *word != "//!")
            .collect();
        assert!(words.join(" ").contains(&layout), "lacks {layout:?}");
    }
    // A folder of this run alone: one that stands under a name is another's.
    let base = format!("campaign-monitor-paths-{}", std::process::id());
    let state = (0..)
        .map(|n| std::env::temp_dir().join(format!("{base}-{n}")))
        .find(|folder| match std::fs::create_dir(folder) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(error) => panic!("{}: {error}", folder.display()),
        })
        .unwrap();
    let ran = |id: &str| {
        let mut row = job(7, "get", "pass");
        row["id"] = json!(id);
        row["result"]["attempt"] = json!(7);
        row["attempts"][0]["number"] = json!(7);
        row["attempts"][0]["attempt"] = json!(format!("{id}-0007"));
        row
    };
    let held = |id: &str| json!({"id": id, "held": "unknown job entry"});
    // The lines of the selected row's pane that hold a path. The row's id, which
    // can look like one, stands behind `job`.
    let places = |app: &Monitor| {
        let shown = screen(app, 240, 40);
        let pane = &shown[shown.find(" job · paths under").unwrap()..];
        (pane.lines())
            .take_while(|line| !line.starts_with('└'))
            .map(|line| line.trim_matches(['│', ' ']))
            .filter(|line| line.contains('/') && !line.starts_with("job "))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let printed = |rows: Vec<Value>| {
        let mut app = app(Vec::new(), json!({}));
        app.filter = JobFilter::All;
        app.tab = Tab::Jobs;
        app.feed(parsed(json!({"jobs": rows})), Duration::ZERO);
        let mut each = vec![places(&app)];
        for _ in 1..rows.len() {
            key(&mut app, KeyCode::Char('j').into());
            each.push(places(&app));
        }
        each.sort();
        each
    };
    for (shard, output) in [("3f", "run.stdout"), ("a0", "branch.stdout")] {
        let id = format!("{shard}{:062x}", 0xa9);
        let lay = |place: &str, file: &str| {
            let place = place.replace("<xx>", shard).replace("<id>", &id);
            let path = state.join(place.replace("<nnnn>", "0007")).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        };
        let (stream, record) = (
            format!("artifacts/{id}-0007/{output}"),
            format!("{id}.json"),
        );
        lay(attempts, &stream);
        lay(jobs, &record);
        lay(jobs, &id);
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).ok();
        let each = printed(vec![ran(&id), held(&id)]);
        let [[artifacts], [stray]] = [&each[0][..], &each[1][..]] else {
            panic!("one place for each row: {each:?}");
        };
        let found = read(state.join(artifacts).join(output));
        assert_eq!(found, Some(stream), "{each:?}");
        let Some(path) = stray.strip_prefix("record of this id, if any: ") else {
            panic!("not said to be the record: {stray}");
        };
        assert_eq!(read(state.join(path)), Some(record), "{each:?}");
    }
    let id = format!("3f{:062x}", 0xa9);
    for id in [
        "stray",
        "jobs/zz",
        "é",
        "3",
        &id[..63],
        &format!("{id}0"),
        &id.to_uppercase(),
        &format!("{}g", &id[..63]),
    ] {
        for row in [ran(id), held(id)] {
            assert_eq!(printed(vec![row]), [Vec::<String>::new()], "{id}");
        }
    }
    std::fs::remove_dir_all(&state).unwrap();
}

/// A queued row with a seed of 0, and the same row without one. Rejects a
/// missing seed that reads as the seed 0.
#[test]
fn a_job_without_a_seed_shows_none() {
    let mut row = json!({"id": "a", "profile": "get", "campaign": "c", "run": 0, "seed": 0,
                         "variant": "v1", "state": "queued"});
    let mut app = app(Vec::new(), json!({}));
    app.filter = JobFilter::All;
    app.tab = Tab::Jobs;
    for said in ["run 0 · seed 0 · variant v1", "run 0 · seed - · variant v1"] {
        app.feed(parsed(json!({"jobs": [row]})), Duration::ZERO);
        let shown = screen(&app, 120, 40);
        assert!(shown.contains(said), "lacks {said:?}: {shown}");
        row.as_object_mut().unwrap().remove("seed");
    }
}

/// A queued job has run no attempt. The same job with a settlement that names
/// attempt 1 and a history that is held can have run, and one whose history has
/// a gap has run more than the two attempts listed. Rejects `no attempts yet`
/// and a count of 0 for the second, and the two of the third as its whole
/// count.
#[test]
fn an_unavailable_attempt_history_is_not_shown_as_no_attempts_yet() {
    let hold = "settlement entry has no attempt history";
    let queued = json!({"id": "a", "profile": "get", "campaign": "c", "run": 0,
                        "variant": "v1", "attempts_allowed": 3, "state": "queued",
                        "attempts": []});
    let mut held = queued.clone();
    held["state"] = json!("held");
    held["result"] = json!({"attempt": 1, "class": "violation"});
    held["attempts_held"] = json!({"held": hold});
    let mut gapped = held.clone();
    gapped["attempts"] = json!([{"number": 1}, {"number": 3}]);
    gapped["attempts_held"] = json!({"held": "attempt history has gaps or duplicates"});
    let mut app = app(Vec::new(), json!({}));
    app.filter = JobFilter::All;
    app.tab = Tab::Jobs;
    let unavailable = format!("attempt history unavailable: {hold}");
    for (row, said, unsaid) in [
        (queued, [" 0/3 ", "no attempts yet"], "unavailable"),
        (held, [" ?/3 ", &unavailable], "no attempts yet"),
        (gapped, [" 2+/3 ", " 0003 "], " 2/3 "),
    ] {
        app.feed(parsed(json!({"jobs": [row]})), Duration::ZERO);
        let shown = screen(&app, 120, 40);
        for said in said {
            assert!(shown.contains(said), "lacks {said:?}: {shown}");
        }
        assert!(!shown.contains(unsaid), "{shown}");
    }
}

/// Four attempts with an intent at 4 s: a finish dated 1 s by a clock that
/// stepped back, a finish whose time cannot be told and behind which its job
/// waits for the next attempt, a finish at 7 s, and one that still runs, seen
/// at 64 s and at 124 s. Rejects a wall time that counts on behind a finish,
/// also where the job is not settled, and a cure that blanks the other two.
#[test]
fn a_finished_attempt_without_a_wall_time_does_not_age_in_jobs() {
    let finished = |n: usize, profile: &str, finished_ms: Value| {
        let mut row = job(n, profile, "pass");
        row["attempts"][0]["intent_ms"] = json!(4_000);
        row["attempts"][0]["finished_ms"] = finished_ms;
        row
    };
    let mut running = job(3, "open", "pass");
    running["state"] = json!("running");
    running["result"] = json!(null);
    running["attempts"][0] = json!({"number": 1, "attempt": "d-0001", "intent_ms": 4_000});
    let mut waiting = finished(1, "undated", json!(null));
    waiting["state"] = json!("waiting");
    waiting["result"] = json!(null);
    let jobs = json!([
        finished(0, "reversed", json!(1_000)),
        waiting,
        finished(2, "ordered", json!(7_000)),
        running,
    ]);
    let mut app = app(Vec::new(), json!({}));
    app.filter = JobFilter::All;
    app.tab = Tab::Jobs;
    for (observed_ms, open) in [(64_000, "1m00s"), (124_000, "2m00s")] {
        let next = json!({"observed_ms": observed_ms, "jobs": jobs});
        app.feed(parsed(next), Duration::ZERO);
        let shown = screen(&app, 80, 24);
        let wall = |profile: &str| {
            let row = shown.lines().find(|line| line.contains(profile)).unwrap();
            let cells = row.trim_end_matches('│').split_whitespace();
            cells.last().unwrap().to_owned()
        };
        let walls = [" reversed ", " undated ", " ordered ", " open "].map(wall);
        assert_eq!(walls, ["-", "-", "3.0s", open], "{shown}");
    }
}

#[test]
fn the_profile_header_labels_each_tenth_run_with_its_tens_digit() {
    let jobs = (8..23).map(|n| job(n, "get", "pass")).collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, 120, 30);
    let header = shown.lines().find(|line| line.contains("profile")).unwrap();
    let tens = shown
        .lines()
        .nth(shown.lines().position(|line| line == header).unwrap() - 1);
    assert!(header.contains("8 9 0 1 2 3 4 5 6 7 8 9 0 1 2"), "{header}");
    assert!(
        tens.unwrap().contains("0   1                   2"),
        "{tens:?}"
    );
}

#[test]
fn help_lists_every_key_and_the_glyph_legend() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.tab = Tab::Profiles;
    app.help = true;
    let shown = screen(&app, 120, 40);
    for expected in [
        "^d/^u",
        "gg",
        "G",
        "H/M/L",
        "zz",
        "zt",
        "zb",
        "n/N",
        "^o",
        "h/l/←/→",
        "? or esc closes",
        "k killed",
    ] {
        assert!(shown.contains(expected), "help lacks {expected:?}");
    }
}

#[test]
fn the_profile_fail_column_counts_failures_outside_the_run_window() {
    let mut jobs: Vec<Value> = (0..200).map(|n| job(n, "get", "pass")).collect();
    jobs[3] = job(3, "get", "violation");
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, 80, 24);
    let row = shown.lines().find(|line| line.contains("get ")).unwrap();
    assert!(row.contains("   1"), "{row}");
    assert!(!row.contains('✗'), "run 3 lies outside the window: {row}");
    assert!(shown.contains("with service failures"), "{shown}");
}

#[test]
fn runs_past_ninety_nine_add_a_hundreds_header_line() {
    let jobs = (95..105).map(|n| job(n, "get", "pass")).collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, 120, 30);
    let lines: Vec<&str> = shown.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.contains("profile"))
        .unwrap();
    assert!(
        lines[header].contains("5 6 7 8 9 0 1 2 3 4"),
        "{}",
        lines[header]
    );
    assert!(
        lines[header - 2].contains("0         1"),
        "{}",
        lines[header - 2]
    );
}

#[test]
fn sparse_run_headers_mark_every_tens_change_and_runs_past_999_get_a_thousands_line() {
    let jobs = [8, 19, 21, 35]
        .iter()
        .map(|n| job(*n, "get", "pass"))
        .collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, 120, 30);
    let lines: Vec<&str> = shown.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.contains("profile"))
        .unwrap();
    assert!(lines[header].contains("8 9 1 5"), "{}", lines[header]);
    assert!(
        lines[header - 1].contains("0 1 2 3"),
        "{}",
        lines[header - 1]
    );
    let jobs = [998, 999, 1000, 1204]
        .iter()
        .map(|n| job(*n, "get", "pass"))
        .collect();
    let mut app = self::app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, 120, 30);
    let lines: Vec<&str> = shown.lines().collect();
    let header = lines
        .iter()
        .position(|line| line.contains("profile"))
        .unwrap();
    assert!(lines[header].contains("8 9 0 4"), "{}", lines[header]);
    assert!(
        lines[header - 1].contains("9   0 0"),
        "{}",
        lines[header - 1]
    );
    assert!(
        lines[header - 2].contains("9   0 2"),
        "{}",
        lines[header - 2]
    );
    assert!(lines[header - 3].contains("0   1"), "{}", lines[header - 3]);
}

#[test]
fn multibyte_variant_id_and_identity_text_is_cut_on_character_boundaries() {
    let mut row = job(0, "get", "violation");
    row["variant"] = json!("ééééééééé");
    row["id"] = json!("ééééééééééééé");
    let mut app = app(
        vec![row],
        json!({"failure_groups": [{"kind": "violation", "identity": "éééééééééééééééé",
                                   "findings": [], "profiles": ["get"], "runs": [0],
                                   "unresolved": 1}]}),
    );
    for tab in [Tab::Profiles, Tab::Jobs, Tab::Findings] {
        app.tab = tab;
        screen(&app, 200, 55);
    }
    let mut row = job(0, "get", "violation");
    row["variant"] = json!(format!("a{}", "é".repeat(8)));
    row["id"] = json!(format!("a{}", "é".repeat(12)));
    let identity = format!("a{}", "é".repeat(24));
    let mut app = self::app(
        vec![row],
        json!({"failure_groups": [{"kind": "violation", "identity": identity,
                                   "findings": [], "profiles": ["get"], "runs": [0],
                                   "unresolved": 1}]}),
    );
    app.filter = JobFilter::All;
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    for (tab, expected) in [
        (Tab::Profiles, format!("a{}", "é".repeat(7))),
        (Tab::Jobs, format!("a{}", "é".repeat(11))),
        (Tab::Findings, format!("a{}", "é".repeat(15))),
    ] {
        app.tab = tab;
        let shown = screen(&app, 200, 55);
        assert!(shown.contains(&expected), "{tab:?}: {shown}");
    }
}

#[test]
fn a_finding_id_in_the_commands_is_quoted_as_one_shell_word() {
    let mut extra = findings();
    extra["findings"][0]["id"] = json!("$(touch x)");
    extra["failure_groups"][0]["findings"] = json!(["$(touch x)"]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, 200, 55);
    assert!(shown.contains("--from-run '$(touch x)'"), "{shown}");
    assert!(shown.contains("--finding '$(touch x)'"), "{shown}");
    assert!(!shown.contains("run $(touch"), "{shown}");
    assert!(
        shown.contains("--cgroup-root \"${CAMPAIGN_CGROUP_ROOT:?}\""),
        "{shown}"
    );
}

#[test]
fn a_panic_group_shows_its_reason_in_the_findings_row_and_in_its_search_text() {
    let line = "the run panicked at src/net/owner.rs:10:9: a pair is held";
    let mut extra = findings();
    extra["failure_groups"][0] = json!({
        "kind": "panic", "identity": null,
        "cause": "infrastructure truncated, stop unavailable",
        "place": "src/net/owner.rs:10:9", "reason": line,
        "findings": ["a-0001"], "profiles": ["get"], "runs": [0], "unresolved": 1,
    });
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, 200, 55);
    assert!(shown.contains(line), "{shown}");
    assert!(!shown.contains("infrastructure truncated"), "{shown}");
    let searched = app.row_text(Tab::Findings, 0);
    assert!(searched.contains(line), "{searched}");
}

/// The runs column takes 16 characters, and less on a narrow screen, where
/// `10 runs 1000-1009` takes 17. Rejects `10 runs 1000-100`, which reads as
/// a range that ends at run 100: a number on screen is whole or ends in a
/// mark. The runs of the last group lie apart, in no order and one of them
/// twice. Rejects an end that is counted on from the first run.
#[test]
fn group_run_range_keeps_both_whole_endpoints() {
    let apart = [
        1050, 1000, 1007, 1003, 1021, 1011, 1044, 1030, 1026, 1038, 1000,
    ];
    for (runs, whole) in [
        ((100..110).collect(), " 10 runs 100-109 "),
        ((1000..1010).collect(), " 10 in 1000-1009 "),
        ((1000..2000).collect(), " 1000 runs "),
        (apart.to_vec(), " 10 in 1000-1050 "),
    ] {
        let runs: Vec<u64> = runs;
        let group = json!({"kind": "violation", "identity": "02aa", "profiles": ["get"],
                           "findings": [], "runs": runs, "unresolved": 0});
        let mut app = app(Vec::new(), json!({"failure_groups": [group]}));
        app.tab = Tab::Findings;
        for width in (MIN_WIDTH..=80).chain([120, 200]) {
            let shown = screen(&app, width, 24);
            let row = shown.lines().find(|line| line.contains(" get ")).unwrap();
            let cut = width < 80 && row.contains("… ");
            assert!(cut || row.contains(whole), "{width}, {whole}: {row}");
        }
    }
}

/// Two failures, and the workloads and jobs under them, that differ behind
/// the width of their column. Rejects a cut without a mark, which shows both
/// as one and the same, and a cut that takes the run of a job.
#[test]
fn a_name_cut_in_a_table_ends_in_a_mark() {
    let cause = |plant: &str| format!("violation, violating Progress of the {plant} fence");
    let group = |plant: &str| {
        json!({"kind": "violation", "identity": plant, "cause": cause(plant), "runs": [0],
               "findings": [], "profiles": ["cluster-broad", "cluster-late-leak"],
               "unresolved": 1})
    };
    let long = "cluster-broad-under-a-slow-disk";
    let mut row = job(0, long, "violation");
    row["campaign"] = json!("nightly-of-december");
    let mut other = job(1, long, "pass");
    other["campaign"] = json!("nightly-of-november");
    let groups = json!([group("upload"), group("rekey")]);
    let mut app = app(vec![row, other], json!({"failure_groups": groups}));
    app.filter = JobFilter::All;
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    for (tab, width, cut) in [
        (
            Tab::Findings,
            80,
            " violating Progress o… cluster-broad,clust… ",
        ),
        (
            Tab::Signals,
            80,
            " violation, violating Progress of the upload fence in c…",
        ),
        (
            Tab::Overview,
            80,
            " violation, violating Progress of the upload fence in clu…",
        ),
        (
            Tab::Profiles,
            80,
            " nightly-of-dece… cluster-broad-under-a-slow-… ",
        ),
        (Tab::Jobs, 120, " nightly-of-de…/0 "),
    ] {
        app.tab = tab;
        let shown = screen(&app, width, 24);
        assert!(shown.contains(cut), "{tab:?} lacks {cut:?}: {shown}");
    }
    app.tab = Tab::Findings;
    for width in MIN_WIDTH..=160 {
        let shown = screen(&app, width, 24);
        let table = above(&shown, " group · paths under");
        let rows = table
            .lines()
            .filter(|line| line.contains("2/0") || line.contains("1/0"));
        for row in rows {
            let whole = row.contains("upload fence ") || row.contains("rekey fence ");
            assert!(whole || row.contains('…'), "{width}: {row}");
        }
    }
}

#[test]
fn the_findings_commands_compact_to_fit_a_long_id_at_the_minimum_size() {
    let id = format!("{}-0001", "f".repeat(64));
    let mut extra = findings();
    extra["findings"][0]["id"] = json!(id);
    extra["failure_groups"][0]["findings"] = json!([id]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    let detail = &shown[shown.find(" group · paths under").unwrap()..];
    assert!(detail.contains("campaign dispose"), "{detail}");
}

#[test]
fn commands_quote_a_state_path_with_a_space_or_an_apostrophe() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    app.tab = Tab::Findings;
    app.data_mut().snapshot.state = "/st ate/o'k".into();
    let shown = screen(&app, 200, 55);
    assert!(shown.contains(r"--state '/st ate/o'\''k'"), "{shown}");
}

#[test]
fn the_header_keeps_the_age_and_a_fetch_error_ahead_of_a_long_source() {
    let lock = json!({"holders": [{"command": "dispatch", "mode": "exclusive", "pid": 41234}]});
    let mut app = app(vec![job(0, "get", "pass")], json!({"lock": lock}));
    app.source = format!(
        "ssh -o BatchMode=yes {} campaign status --state /s",
        "h".repeat(40)
    );
    app.fail("ssh: connection refused", Duration::from_secs(1));
    let header = screen(&app, 80, 24).lines().next().unwrap().to_owned();
    assert!(header.contains("old"), "{header}");
    assert!(header.contains("ssh: connection refused"), "{header}");
}

#[test]
fn a_snapshot_taken_within_the_poll_schedule_is_not_stale() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.fetch_ms = Some(60_000);
    app.fetched_at = Some(Clocks::now() - Duration::from_secs(298));
    let stale = |app: &App| {
        let line = header::summary(app, &theme(), 200, Clocks::now()).0;
        line.spans
            .iter()
            .find(|span| span.content.contains("old"))
            .unwrap()
            .content
            .contains("STALE")
    };
    assert!(!stale(&app), "60 s fetches poll every 240 s");
    app.fetched_at = Some(Clocks::now() - Duration::from_secs(400));
    assert!(stale(&app));
}

#[test]
fn the_trend_plots_attempt_counts_once_two_samples_exist() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    let shown = screen(&app, 120, 40);
    assert!(
        shown.contains("1 of 2 samples at or before this observation"),
        "{shown}"
    );
    assert!(!shown.contains("fewer than two samples"), "{shown}");
    assert!(!shown.contains("adds one"), "{shown}");
    let next = parsed(json!({
        "format": 1, "observed_ms": 5_060_000, "state": "/state",
        "jobs": [job(0, "get", "pass"), job(1, "get", "pass")],
    }));
    app.feed(next, Duration::from_millis(3));
    let shown = screen(&app, 120, 40);
    assert!(!shown.contains("fewer than two samples"), "{shown}");
    assert!(!shown.contains("collecting samples"), "{shown}");
    assert!(!shown.contains("of 2 samples"), "{shown}");
    assert!(
        shown.contains("last 2 samples · finished attempts 1-2"),
        "{shown}"
    );
}

#[test]
fn overview_counts_the_finishes_of_the_last_hour() {
    for (observed_ms, line) in [
        (7_200_000, "attempts   4 finished · 2 in the last hour"),
        (10_800_001, "attempts   4 finished · 0 in the last hour"),
    ] {
        let mut app = Monitor::new();
        app.feed(four_finishes(observed_ms), Duration::ZERO);
        let shown = screen(&app, 120, 40);
        assert!(shown.contains(line), "Overview lacks {line:?}:\n{shown}");
    }
}

#[test]
fn the_jobs_title_counts_a_focused_signals_jobs_after_a_poll_adds_one() {
    use crate::tui::keymap::Action;
    let (first, passing) = (job(1, "a", "unsuccessful"), job(3, "c", "pass"));
    let mut app = app(vec![first.clone(), passing.clone()], json!({}));
    app.update(Action::Open(Tab::Signals));
    app.selections[Tab::Signals.index()] = app
        .signals()
        .iter()
        .position(|signal| signal.detector == "outcome")
        .unwrap();
    app.update(Action::Drill);
    let title = |app: &App| {
        let shown = screen(app, 120, 40);
        let line = shown.lines().find(|line| line.contains(" jobs · focus "));
        line.expect("Jobs names its focus").to_owned()
    };
    let before = title(&app);
    assert!(
        before.contains("1 of 2 jobs · focus unsuccessful in 1 job(s)"),
        "{before}"
    );
    let grown = json!({"jobs": [first, job(2, "b", "unsuccessful"), passing]});
    app.feed(parsed(grown), Duration::ZERO);
    let after = title(&app);
    assert!(
        after.contains("2 of 3 jobs · focus unsuccessful in 2 job(s)"),
        "{after}"
    );
    let renamed = [1, 2].map(|n| job(n, "a", "engine-failure"));
    app.feed(parsed(json!({"jobs": renamed})), Duration::ZERO);
    let same_key = title(&app);
    assert!(
        same_key.contains("2 of 2 jobs · focus engine-failure in 2 job(s)"),
        "{same_key}"
    );
}

/// A group of `p` is opened, and the next snapshot adds a finding of a profile
/// with a long name. At 60 columns the title has 56: 11 for the count, 3 for
/// the separator, 6 for the word and 36 for the label, its mark included. Where
/// a million jobs are listed the count takes 49, and both the count and the
/// label are cut. Rejects a title that drops the focus where its label or the
/// count is long, and a cut with no mark.
#[test]
fn the_jobs_title_keeps_the_focus_and_cuts_its_label_to_the_room() {
    let (near, far) = ("p", "q-with-a-long-profile-name-for-the-test");
    let group = |members: usize, profiles: &[&str]| {
        let ids: Vec<String> = (1..=members).map(|n| format!("{n:064x}-0001")).collect();
        json!([{"kind": "violation", "identity": "02aa", "findings": ids, "profiles": profiles,
                "runs": [0], "unresolved": 1}])
    };
    let jobs = [
        job(1, near, "violation"),
        job(2, far, "violation"),
        job(3, "r", "pass"),
    ];
    let mut app = app(jobs.to_vec(), json!({"failure_groups": group(1, &[near])}));
    app.tab = Tab::Findings;
    key(&mut app, KeyCode::Enter.into());
    let title = |app: &App, width: u16| {
        let shown = screen(app, width, MIN_HEIGHT);
        let line = shown.lines().find(|line| line.contains(" jobs"));
        line.expect("Jobs has a title").to_owned()
    };
    let before = title(&app, MIN_WIDTH);
    assert!(
        before.contains(" 1 of 3 jobs · focus violation in p "),
        "{before}"
    );
    let grown = json!({"jobs": jobs, "failure_groups": group(2, &[near, far])});
    app.feed(parsed(grown), Duration::ZERO);
    for (width, wanted) in [
        (
            MIN_WIDTH,
            " 2 of 3 jobs · focus violation in p,q-with-a-long-profil… ",
        ),
        (
            80,
            " 2 of 3 jobs · focus violation in p,q-with-a-long-profile-nam… ",
        ),
    ] {
        let after = title(&app, width);
        assert!(after.contains(wanted), "{width} lacks {wanted:?}: {after}");
    }
    app.listed = vec![0; 1_000_000];
    app.selections[Tab::Jobs.index()] = 999_999;
    let full = title(&app, MIN_WIDTH);
    assert!(full.contains("-1000000 of 100… · focus … "), "{full}");
}

/// A search stands in a drilled list whose label would take the whole title. At
/// 60 columns the two share 33 behind the count, of which the search has 16 at
/// most while the label needs more than the rest. Rejects a title that names
/// the focus alone, as if each of its jobs were listed, one that gives the room
/// of the label to the search, and a cut with no mark.
#[test]
fn the_jobs_title_names_a_search_beside_a_long_focus() {
    let far = "omega-with-a-long-profile-name";
    let titled = |query: &str, listed: usize, width: u16| {
        let ids: Vec<String> = (1..=2).map(|n| format!("{n:064x}-0001")).collect();
        let group = json!({"kind": "violation", "identity": "02aa", "findings": ids,
                           "profiles": ["alpha", far], "runs": [0], "unresolved": 2});
        let jobs = vec![
            job(1, "alpha", "violation"),
            job(2, far, "violation"),
            job(3, "r", "pass"),
        ];
        let mut app = app(jobs, json!({"failure_groups": [group]}));
        app.tab = Tab::Findings;
        key(&mut app, KeyCode::Enter.into());
        key(&mut app, KeyCode::Char('/').into());
        for letter in query.chars() {
            key(&mut app, KeyCode::Char(letter).into());
        }
        key(&mut app, KeyCode::Enter.into());
        if listed > 0 {
            app.listed = vec![0; listed];
            app.selections[Tab::Jobs.index()] = listed - 1;
        }
        let shown = screen(&app, width, MIN_HEIGHT);
        let line = shown.lines().find(|line| line.contains(" focus "));
        line.expect("Jobs names its focus").to_owned()
    };
    for (query, listed, width, wanted) in [
        (
            "alpha",
            0,
            MIN_WIDTH,
            " 1 of 3 jobs · focus violation in alpha… · search \"alpha\" ",
        ),
        (
            far,
            0,
            MIN_WIDTH,
            " 1 of 3 jobs · focus violation in alp… · search \"omega-w… ",
        ),
        (
            far,
            0,
            120,
            " 1 of 3 jobs · focus violation in alpha,omega-with-a-long-pro… · \
             search \"omega-with-a-long-profile-name\" ",
        ),
        (
            "alpha",
            1_000_000,
            MIN_WIDTH,
            " 1000000 of 3 jobs, rows 999997-1000000 o… · focus … · /… ",
        ),
    ] {
        let title = titled(query, listed, width);
        assert!(title.contains(wanted), "{width} lacks {wanted:?}: {title}");
    }
}

/// A group of 120 findings has 12 open, which is one column more than its cell
/// holds at each width. Rejects `12/12`, which reads as a whole group open.
#[test]
fn a_count_of_open_findings_that_is_cut_has_its_mark() {
    let ids: Vec<String> = (1..=120).map(|n| format!("a-{n:04}")).collect();
    let group = json!({"kind": "violation", "identity": "02aa", "cause": "c", "findings": ids,
                       "profiles": ["get"], "runs": [7], "unresolved": 12});
    let mut app = app(Vec::new(), json!({"failure_groups": [group]}));
    app.tab = Tab::Findings;
    for width in [MIN_WIDTH, 80, 200] {
        let shown = screen(&app, width, 40);
        let row = shown.lines().find(|line| line.contains("▌ violation"));
        let row = row.expect("the group has a row");
        assert!(row.contains(" 12/1…"), "{width}: {row}");
    }
}

#[test]
fn jobs_columns_appear_as_the_table_widens() {
    let mut app = app(vec![job(0, "get", "violation")], json!({}));
    app.tab = Tab::Jobs;
    let header = |width| {
        let shown = screen(&app, width, 40);
        shown
            .lines()
            .find(|line| line.contains("outcome"))
            .unwrap()
            .to_owned()
    };
    let narrow = header(80);
    for absent in ["campaign/run", "att", " job"] {
        assert!(!narrow.contains(absent), "{narrow}");
    }
    assert!(narrow.contains("wall"), "{narrow}");
    let wide = header(200);
    for present in ["campaign/run", "wall", "att", "job"] {
        assert!(wide.contains(present), "{wide}");
    }
}

#[test]
fn the_outcome_column_shows_whole_campaign_inconclusive_labels_at_eighty_columns() {
    let mut app = app(vec![job(0, "get", "inconclusive")], json!({}));
    app.data_mut().outcomes[0].label = "inconclusive: limit no_progress".into();
    app.tab = Tab::Jobs;
    app.filter = JobFilter::All;
    app.listed = vec![0];
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("inconclusive: limit no_progress"), "{shown}");
}

/// Three unsuccessful jobs on the Jobs tab whose labels name a rule. The
/// first two rules share their first 17 columns; the third label is the
/// longest a summary can name.
fn ruled() -> (Monitor, [&'static str; 3]) {
    let labels = [
        "unsuccessful: a required witness never fired",
        "unsuccessful: a required witness was never armed",
        "unsuccessful: fewer exact reads than the profile requir",
    ];
    let mut app = app(
        (0..3)
            .map(|n| job(n, "cluster-broad", "unsuccessful"))
            .collect(),
        json!({}),
    );
    for (outcome, label) in app.data_mut().outcomes.iter_mut().zip(labels) {
        outcome.label = label.into();
    }
    app.tab = Tab::Jobs;
    app.filter = JobFilter::All;
    app.listed = vec![0, 1, 2];
    (app, labels)
}

/// The table rows of a Jobs screen: the lines that hold the state column.
fn job_rows(shown: &str) -> Vec<&str> {
    shown
        .lines()
        .filter(|line| line.contains("settled"))
        .collect()
}

#[test]
fn the_outcome_column_widens_to_the_rule_qualified_labels_on_screen() {
    let (app, labels) = ruled();
    let shown = screen(&app, 200, 40);
    let rows = job_rows(&shown);
    assert_eq!(rows.len(), 3, "{shown}");
    for (row, label) in rows.iter().zip(labels) {
        assert!(row.contains(&format!(" {label} ")), "{row}");
    }
}

#[test]
fn a_label_wider_than_the_outcome_column_ends_in_a_mark_and_the_profile_keeps_its_minimum() {
    let (app, _) = ruled();
    let shown = screen(&app, 80, 24);
    let rows = job_rows(&shown);
    let cut = [
        "unsuccessful: a required witness never fi…",
        "unsuccessful: a required witness was neve…",
        "unsuccessful: fewer exact reads than the …",
    ];
    assert_eq!(rows.len(), 3, "{shown}");
    for (row, cut) in rows.iter().zip(cut) {
        assert!(row.contains(&format!(" {cut} cluster-bro… ")), "{row}");
    }
    let header = shown.lines().find(|line| line.contains("outcome")).unwrap();
    assert!(header.contains("wall"), "{header}");
}

/// At every supported width a row shows its whole label or a marked cut of
/// it at least as wide as the widest unqualified label, whichever columns
/// the width adds.
#[test]
fn no_width_cuts_an_outcome_label_without_a_mark() {
    let (app, labels) = ruled();
    for width in layout::MIN_WIDTH..=200 {
        let shown = screen(&app, width, 24);
        let rows = job_rows(&shown);
        assert_eq!(rows.len(), 3, "{width}: {shown}");
        for (row, label) in rows.iter().zip(labels) {
            let marked = (31..=crate::tui::text::width(label))
                .any(|room| row.contains(&format!(" {} ", crate::tui::text::clip(label, room))));
            assert!(marked, "{width}: {row}");
        }
    }
}

#[test]
fn help_at_the_minimum_size_scrolls_to_its_last_row() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.help = true;
    let top = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(top.contains("j/k scroll"), "{top}");
    assert!(!top.contains("queued"), "{top}");
    app.update(crate::tui::keymap::Action::HelpBottom);
    let bottom = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(bottom.contains("queued"), "{bottom}");
    assert!(bottom.contains("? or esc closes"), "{bottom}");
}

#[test]
fn help_grows_to_its_wrapped_rows_while_the_screen_has_room() {
    let mut app = app(Vec::new(), json!({}));
    app.help = true;
    for height in [50, 80] {
        let shown = screen(&app, MIN_WIDTH, height);
        assert!(
            shown.contains("· queued") && !shown.contains("help · rows"),
            "help hides rows with room below it:\n{shown}"
        );
        let edge = shown
            .lines()
            .find_map(|line| Some(line.split_once("┌ help ·")?.0.chars().count()))
            .unwrap_or_else(|| panic!("no help popup:\n{shown}"));
        let mut below = shown.lines().skip_while(|line| !line.contains("· queued"));
        assert_eq!(
            below.nth(1).and_then(|line| line.chars().nth(edge)),
            Some('└'),
            "help does not end below its last row at {height} rows:\n{shown}"
        );
    }
}

/// A mistyped `g` command answers "? lists the keys", so help on Overview
/// lists the `g` keys that act there and leaves out `gg`, which needs rows.
#[test]
fn help_on_overview_lists_the_keys_that_act_after_g() {
    let mut app = app(Vec::new(), json!({}));
    let type_keys = |app: &mut Monitor, text: &str| {
        for c in text.chars() {
            key(app, KeyCode::Char(c).into());
        }
    };
    type_keys(&mut app, "gx");
    let mistyped = screen(&app, 120, 60);
    assert!(mistyped.contains("? lists the keys"), "{mistyped}");
    type_keys(&mut app, "?");
    assert_eq!(app.tab, Tab::Overview);
    let help = screen(&app, 120, 60);
    let after_g = help
        .split_once("After g")
        .and_then(|(_, rest)| rest.split_once("Severity"))
        .map(|(section, _)| section)
        .unwrap_or_else(|| panic!("help on Overview lacks \"After g\":\n{help}"));
    let rows: Vec<String> = after_g
        .lines()
        .map(|row| row.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    for entry in ["gt next tab", "gT previous tab", "esc cancel"] {
        assert!(
            rows.iter().any(|row| row.contains(entry)),
            "\"After g\" on Overview lacks {entry:?}:\n{help}"
        );
    }
    assert!(!after_g.contains("gg "), "{help}");
    type_keys(&mut app, "?g");
    key(&mut app, KeyCode::Esc.into());
    assert!(app.flash.is_none(), "esc after g is a key");
    type_keys(&mut app, "t");
    assert_eq!(app.tab, Tab::Overview, "esc cancels the pending g");
    for (pressed, tab) in [
        ("gt", Tab::Signals),
        ("gT", Tab::Overview),
        ("gT", Tab::Findings),
    ] {
        type_keys(&mut app, pressed);
        assert_eq!(app.tab, tab, "{pressed}");
    }
}

#[test]
fn the_dispose_command_fits_the_findings_detail_at_eighty_columns() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    app.tab = Tab::Findings;
    let shown = screen(&app, 80, 24);
    assert!(shown.contains("--evidence <text>"), "{shown}");
}

#[test]
fn the_profiles_run_window_follows_the_run_shift() {
    let jobs = (0..200).map(|n| job(n, "get", "pass")).collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let newest = screen(&app, 80, 24);
    assert!(newest.contains("-199 of 200"), "{newest}");
    app.run_shift.set(1000);
    let oldest = screen(&app, 80, 24);
    assert!(oldest.contains("runs 0-"), "{oldest}");
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('0')),
    );
    screen(&app, 80, 24);
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('l')),
    );
    let moved = screen(&app, 80, 24);
    assert!(
        moved.contains("runs 1-"),
        "l after 0 moves the window: {moved}"
    );
}

#[test]
fn four_digit_runs_leave_a_profile_row_at_the_minimum_size() {
    let jobs = (1000..1040).map(|n| job(n, "get", "pass")).collect();
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    let table = above(&shown, " workload ");
    assert!(
        table
            .lines()
            .any(|line| line.contains("get ") && line.contains('✓')),
        "{table}"
    );
}

#[test]
fn overflow_notes_lead_the_table_titles_at_small_sizes() {
    let jobs: Vec<Value> = (0..300)
        .map(|n| job(n, &format!("a-very-long-profile-name-{n:03}"), "violation"))
        .collect();
    let mut app = app(jobs, json!({}));
    for (width, height) in [(80, 24), (MIN_WIDTH, MIN_HEIGHT)] {
        app.tab = Tab::Profiles;
        assert!(screen(&app, width, height).contains("300 workloads, rows 1-"));
        app.tab = Tab::Jobs;
        assert!(screen(&app, width, height).contains("of 300 jobs, rows 1-"));
    }
    let groups: Vec<Value> = (0..60)
        .map(|n| {
            json!({"kind": "violation", "identity": format!("id{n:02}"),
                   "cause": format!("cause-{n:02}"), "findings": [], "profiles": ["get"],
                   "runs": [0], "unresolved": 0})
        })
        .collect();
    let mut app = self::app(
        vec![job(0, "get", "pass")],
        json!({"failure_groups": groups}),
    );
    app.tab = Tab::Findings;
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(shown.contains("60 failure groups, rows 1-"), "{shown}");
}

#[test]
fn the_selected_signal_stays_visible_past_the_first_screen() {
    let groups: Vec<Value> = (0..60)
        .map(|n| {
            json!({"kind": "violation", "identity": format!("id{n:02}"),
                   "cause": format!("cause-{n:02}"), "findings": [], "profiles": ["get"],
                   "runs": [0], "unresolved": 1})
        })
        .collect();
    let mut app = self::app(
        vec![job(0, "get", "pass")],
        json!({"failure_groups": groups}),
    );
    app.tab = Tab::Signals;
    app.selections[Tab::Signals.index()] = app.signals().len() - 1;
    let table = above(&screen(&app, 120, 40), " detail ").to_owned();
    assert!(
        table.contains(&app.signals().last().unwrap().title),
        "{table}"
    );
    assert!(
        table.contains(&format!("of {}", app.signals().len())),
        "{table}"
    );
}

#[test]
fn detail_panes_count_the_attempts_subjects_and_findings_they_cannot_show() {
    let mut row = job(0, "get", "violation");
    let attempt = row["attempts"][0].clone();
    row["attempts"] = json!(
        (1..=10)
            .map(|n| {
                let mut attempt = attempt.clone();
                attempt["number"] = json!(n);
                attempt
            })
            .collect::<Vec<_>>()
    );
    let mut app = app(vec![row], json!({}));
    app.tab = Tab::Jobs;
    let shown = screen(&app, 80, 24);
    let detail = &shown[shown.find(" job · paths under").unwrap()..];
    assert!(detail.contains("more attempts"), "{detail}");
    let ids: Vec<String> = (0..40).map(|n| format!("{:064x}-{n:04}", 0)).collect();
    let rows: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
    let mut app = self::app(
        vec![job(0, "get", "violation")],
        json!({"findings": rows, "failure_groups": [{"kind": "violation", "identity": "02aa",
               "findings": ids, "profiles": ["get"], "runs": [0], "unresolved": 40}]}),
    );
    app.tab = Tab::Findings;
    let shown = screen(&app, 120, 40);
    assert!(shown.contains("more findings"), "{shown}");
    app.tab = Tab::Signals;
    let row = app
        .signals()
        .iter()
        .position(|signal| signal.subjects.len() == 40)
        .unwrap();
    app.selections[Tab::Signals.index()] = row;
    for (width, height) in [(80, 24), (MIN_WIDTH, MIN_HEIGHT)] {
        let shown = screen(&app, width, height);
        assert!(shown.contains("more"), "{width}x{height}: {shown}");
    }
}

/// A paused screen shows a signal of 40 jobs while the source already gives
/// 40 others under the same title. A `check` reads the source anew, so it
/// lists the others. Rejects a hint that promises the rest of this signal
/// there, and a `y` that copies what the screen does not show.
#[test]
fn a_short_signal_pane_says_where_the_rest_of_this_signal_is() {
    let failed = |from: usize| -> Vec<Value> {
        let jobs = from..from + 40;
        jobs.map(|n| job(n, "a-profile-with-a-long-name", "unsuccessful"))
            .collect()
    };
    let mut app = app(failed(0), json!({}));
    app.tab = Tab::Signals;
    key(&mut app, KeyCode::Char('p').into());
    let later = json!({"observed_ms": 5_015_000, "jobs": failed(40)});
    app.feed(parsed(later), Duration::ZERO);
    for (height, hint) in [
        (24, " more; y copies all 40"),
        (MIN_HEIGHT, "more than fits here; enlarge the pane"),
    ] {
        let shown = screen(&app, MIN_WIDTH, height);
        assert!(shown.contains(hint), "{height}: {shown}");
        assert!(!shown.contains("check"), "{height}: {shown}");
    }
    let crate::state::Effect::Yank(copied) = key(&mut app, KeyCode::Char('y').into()) else {
        panic!("y copies the subjects");
    };
    let shown: Vec<String> = (0..40).map(|n| format!("{n:064x}")).collect();
    assert_eq!(copied, shown.join(" "));
    // A forecast rests on the samples of this watch, which no `check` of the
    // same file has.
    let free = |observed_ms: u64, free_gib: u64| {
        let space = json!({"free_bytes": free_gib << 30, "free_inodes": 1_000_000});
        parsed(json!({"observed_ms": observed_ms, "space": space}))
    };
    let mut app = Monitor::new();
    app.feed(free(3_600_000, 110), Duration::ZERO);
    app.feed(free(7_200_000, 100), Duration::ZERO);
    app.tab = Tab::Signals;
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(shown.contains("fills in about 10h00m"), "{shown}");
    assert!(shown.contains("; enlarge the pane"), "{shown}");
}

/// A group of 40 findings in run order, of which the last is the only one
/// open, so the commands name it. Its replay ends between two snapshots.
/// Rejects a list that stops ahead of it and counts its result under `more
/// findings`, and one that lists it twice.
#[test]
fn visible_members_include_the_replay_targets_updated_triage() {
    let ids: Vec<String> = (1..=40).map(|run| format!("a-{run:04}")).collect();
    let state = |target: Value| {
        let rows: Vec<Value> = (1..=40)
            .zip(&ids)
            .map(|(run, id)| {
                let reduced = json!({"latest": {"state": "complete", "status": "reduced"},
                                     "stalled": false, "limit_hit": null});
                json!({"id": id, "resolved": run < 40,
                       "verified": {"kind": "violation", "admission": {"job": {"experiment":
                           {"profile": "get", "run": run}}}},
                       "triage": if run < 40 { reduced } else { target.clone() }})
            })
            .collect();
        json!({"findings": rows,
               "failure_groups": [{"kind": "violation", "identity": "02aa", "findings": ids,
                                   "profiles": ["get"], "runs": (1..=40).collect::<Vec<u64>>(),
                                   "unresolved": 1}]})
    };
    let mut app = app(Vec::new(), state(json!({"state": "pending"})));
    app.tab = Tab::Findings;
    for (target, result) in [
        (json!({"state": "pending"}), "pending"),
        (
            json!({"latest": {"state": "complete", "status": "reproduced"},
                   "stalled": false, "limit_hit": null}),
            "reproduced",
        ),
    ] {
        app.feed(parsed(state(target)), Duration::ZERO);
        for (width, height) in [(80, 24), (120, 40)] {
            let shown = screen(&app, width, height);
            assert!(shown.contains("▸ <id> = a-0040"), "{shown}");
            let member = format!("▸ a-0040 · get run 40 · triage {result} · ");
            assert_eq!(shown.matches(&member).count(), 1, "{width}: {shown}");
            let listed = shown.matches(" · triage ").count();
            let rest = format!("  {} more findings", 40 - listed);
            assert!(listed > 2 && shown.contains(&rest), "{width}: {shown}");
        }
    }
}

/// A failure group names two findings whose ids read alike once the tab of one
/// is expanded. Rejects a list that leaves out each member that reads like the
/// target, and counts it as one that a larger pane would show.
#[test]
fn two_members_that_read_alike_each_have_their_line() {
    let clean = "a       b";
    for ids in [["a\tb", clean], [clean, "a\tb"]] {
        let rows = ids.map(|id| {
            json!({"id": id, "triage": null,
                   "verified": {"kind": "violation", "admission": {"job": {"experiment": {
                       "profile": "get", "run": 3}}}}})
        });
        let group = json!({"kind": "violation", "identity": "02aa", "findings": ids,
                           "profiles": ["get"], "runs": [3], "unresolved": 2});
        let mut app = app(
            Vec::new(),
            json!({"findings": rows, "failure_groups": [group]}),
        );
        app.tab = Tab::Findings;
        let shown = screen(&app, 120, 40);
        for marker in ["▸", " "] {
            let member = format!("│{marker} {clean} · get run 3 · triage none");
            assert_eq!(shown.matches(&member).count(), 1, "{marker:?}: {shown}");
        }
        assert!(!shown.contains("more findings"), "{shown}");
    }
}

/// The same two ids, and the two findings differ in their build and in the
/// result of their replay. Rejects a line that takes the build and the result of
/// the finding that it reads like, and a command or a copy for either, whose id
/// another one reads like.
#[test]
fn two_members_that_read_alike_each_show_their_own_build_and_result() {
    let clean = "a       b";
    let builds = ["0123456789abcdef".repeat(4), "fedcba9876543210".repeat(4)];
    for ids in [["a\tb", clean], [clean, "a\tb"]] {
        let row = |id: &str, build: &String, status: &str| {
            json!({"id": id,
                   "triage": {"latest": {"state": "complete", "status": status},
                              "stalled": false, "limit_hit": null},
                   "verified": {"kind": "violation", "admission": {"job": {"experiment": {
                       "profile": "get", "run": 3, "pins": {"build": build}}}}}})
        };
        let rows = [
            row(ids[0], &builds[0], "reproduced"),
            row(ids[1], &builds[1], "unreproduced"),
        ];
        let group = json!({"kind": "violation", "identity": "02aa", "findings": ids,
                           "profiles": ["get"], "runs": [3], "unresolved": 2});
        let mut app = app(
            Vec::new(),
            json!({"findings": rows, "failure_groups": [group]}),
        );
        app.tab = Tab::Findings;
        let shown = screen(&app, 120, 40);
        for member in [
            format!("│▸ {clean} · get run 3 · build 0123456789ab · triage reproduced"),
            format!("│  {clean} · get run 3 · build fedcba987654 · triage unreproduced"),
        ] {
            assert_eq!(shown.matches(&member).count(), 1, "{member}: {shown}");
        }
        assert!(shown.contains("two ids read alike"), "{shown}");
        assert!(!shown.contains("campaign triage --state"), "{shown}");
        let effect = key(&mut app, KeyCode::Char('y').into());
        assert_eq!(effect, crate::state::Effect::None);
    }
}

/// One rule that failed in the same run of two builds, with both findings
/// open, so they stand in one group whose own `build` is null.
/// Rejects a line with no build, and one with the build of its group.
#[test]
fn a_finding_s_line_names_the_build_that_failed() {
    let builds = ["0123456789abcdef".repeat(4), "fedcba9876543210".repeat(4)];
    let rows: Vec<Value> = ["a-0001", "b-0001"]
        .iter()
        .zip(&builds)
        .map(|(id, build)| {
            json!({"id": id, "triage": null,
                   "verified": {"kind": "violation", "admission": {"job": {"experiment":
                       {"profile": "get", "run": 3, "pins": {"build": build}}}}}})
        })
        .collect();
    let group = json!({"kind": "violation", "identity": "02aa", "build": null,
                       "findings": ["a-0001", "b-0001"], "profiles": ["get"], "runs": [3],
                       "unresolved": 2});
    let mut app = app(
        Vec::new(),
        json!({"findings": rows, "failure_groups": [group]}),
    );
    app.tab = Tab::Findings;
    let shown = screen(&app, 120, 40);
    for line in [
        "a-0001 · get run 3 · build 0123456789ab · triage none",
        "b-0001 · get run 3 · build fedcba987654 · triage none",
    ] {
        assert!(shown.contains(line), "lacks {line:?}: {shown}");
    }
}

/// Two findings with ids of the supervisor's length. At 80x19 the pane has two
/// rows for them, and a line with its build takes both. Rejects a pane that
/// drops the result of a replay for the build, and one that drops the build
/// where there is room for it.
#[test]
fn a_finding_s_result_stays_where_its_build_does_not_fit() {
    let ids = [1, 2].map(|n| format!("{n:064x}-0001"));
    let rows = [(&ids[0], 1), (&ids[1], 2)].map(|(id, run)| {
        json!({"id": id,
               "verified": {"kind": "violation", "admission": {"job": {"experiment":
                   {"profile": "cluster-broad", "run": run,
                    "pins": {"build": "0123456789abcdef".repeat(4)}}}}},
               "triage": {"latest": {"state": "complete", "status": "reproduced"},
                          "stalled": false, "limit_hit": null}})
    });
    let group = json!({"kind": "violation", "identity": "02aa", "findings": ids,
                       "profiles": ["cluster-broad"], "runs": [1, 2], "unresolved": 2});
    let mut app = app(
        Vec::new(),
        json!({"state": "/s", "findings": rows, "failure_groups": [group]}),
    );
    app.tab = Tab::Findings;
    let target = "▸ 0000000000000000… · cluster-broad run 1";
    let short = screen(&app, 80, 19);
    let result = format!("{target} · triage reproduced · undisposed");
    assert!(short.contains(&result), "{short}");
    assert_eq!(
        short.matches("reproduced · undisposed").count(),
        2,
        "{short}"
    );
    for (width, height) in [(80, 24), (200, 55)] {
        let shown = screen(&app, width, height);
        let named = format!("{target} · build 0123456789ab");
        assert!(shown.contains(&named), "{width}: {shown}");
        let results = shown.matches("reproduced · undisposed").count();
        assert_eq!(results, 2, "{width}: {shown}");
    }
}

/// A failed run that two signals name, its outcome and the seed change of its
/// workload, with one attempt. At 120x18 the pane has two rows behind the
/// identity, and at 60x16 none. Rejects a pane that drops a signal and the
/// attempt and speaks of the attempts alone, one that counts none for a
/// history that is unavailable, and one that counts the attempts listed beside
/// a gap as all of them.
#[test]
fn a_short_jobs_pane_counts_both_lists_it_cannot_show() {
    let mut failed = job(1, "get", "unsuccessful");
    let passed = job(2, "get", "pass");
    let detail = |failed: &Value, width: u16, height: u16| {
        let mut app = app(vec![failed.clone(), passed.clone()], json!({}));
        app.tab = Tab::Jobs;
        let shown = screen(&app, width, height);
        shown[shown.find(" job · paths under").unwrap()..].to_owned()
    };
    let whole = detail(&failed, 120, 20);
    assert_eq!(whole.matches("warning: ").count(), 2, "{whole}");
    assert!(whole.contains("  1 more attempts"), "{whole}");
    let counted = "the job has 2 signal(s), 1 attempt(s); enlarge the pane";
    for (width, height) in [(120, 18), (MIN_WIDTH, MIN_HEIGHT)] {
        let short = detail(&failed, width, height);
        assert!(short.contains(counted), "{width}x{height}: {short}");
    }
    failed["attempts"][0]["number"] = json!(2);
    failed["attempts_held"] = json!({"held": "attempt history has gaps or duplicates"});
    let gapped = detail(&failed, MIN_WIDTH, MIN_HEIGHT);
    assert!(gapped.contains(" 1+ attempt(s); "), "{gapped}");
    failed["attempts"] = json!([]);
    failed["attempts_held"] = json!({"held": "attempt history cannot be listed"});
    let held = detail(&failed, MIN_WIDTH, MIN_HEIGHT);
    assert!(held.contains(" ? attempt(s); "), "{held}");
}

/// The identity of this workload takes three rows at 60 columns, and its five
/// outcomes take two, which are all the rows of the pane at any height.
/// Rejects a hint at the glyph legend that takes the place of the outcomes,
/// and a pane that leaves out counts and does not say so.
#[test]
fn workload_outcome_counts_that_fit_are_kept_ahead_of_the_legend_hint() {
    let classes = [
        "engine-failure",
        "incomplete",
        "disagreement",
        "rejected",
        "pass",
    ];
    let pane = |more: usize, width: u16| {
        let mut jobs: Vec<Value> = classes
            .iter()
            .enumerate()
            .map(|(n, class)| job(n, "sequential-read-with-background-checkpoint", class))
            .collect();
        for n in 5..5 + more {
            let mut row = job(
                n,
                "sequential-read-with-background-checkpoint",
                "unsuccessful",
            );
            row["attempts"][0]["sim"] = json!({"unsuccessful": format!("{n}{}", "x".repeat(39))});
            jobs.push(row);
        }
        for row in &mut jobs {
            row["campaign"] = json!("daily-storage-recovery-baseline-evaluation");
            row["build"] = json!("b".repeat(40));
        }
        let mut app = app(jobs, json!({}));
        app.tab = Tab::Profiles;
        let shown = screen(&app, width, 40);
        shown[shown.find(" workload ").unwrap()..].to_owned()
    };
    let (hint, all) = (
        "? shows the glyph legend",
        "enlarge the terminal for all counts",
    );
    let wide = pane(0, 200);
    assert!(wide.contains("k killed") && !wide.contains(hint), "{wide}");
    for (width, noted, other) in [(120, hint, all), (60, all, hint)] {
        let shown = pane(0, width);
        for count in classes.map(|class| format!("{class} 1")) {
            assert!(shown.contains(&count), "{width} lacks {count:?}: {shown}");
        }
        let (title, rows) = shown.split_once('\n').unwrap();
        assert!(title.contains(noted) && !title.contains(other), "{shown}");
        assert!(!rows.contains(noted), "{shown}");
    }
    let crowded = pane(3, 60);
    assert!(
        !crowded.contains("pass 1") && crowded.contains(all),
        "{crowded}"
    );
}

/// One build of a profile under two variants that differ in `disk_depth`,
/// beside another profile with an `actors` of its own. The ids take three rows
/// at 80 columns and leave the counts one.
/// Rejects the five common counts alone, and a cut that gives no number.
#[test]
fn the_workload_detail_names_the_count_that_separates_two_variants() {
    let ids = ["1", "2", "3"].map(|digit| digit.repeat(64));
    let counts = |disk_depth: u64, actors: u64| {
        json!({"actors": actors, "bytes": 16_777_216, "disk_depth": disk_depth,
               "no_progress": 5000, "records": 65_536, "same_time": 400, "turns": 20_000})
    };
    let jobs = ["upload", "upload", "verify"]
        .iter()
        .zip(&ids)
        .enumerate()
        .map(|(n, (profile, variant))| {
            let mut row = job(n, profile, "pass");
            row["build"] = json!("b".repeat(64));
            row["variant"] = json!(variant);
            row
        })
        .collect();
    let [first, second, other] = &ids;
    let variants = json!({first: counts(8, 16), second: counts(16, 16), other: counts(8, 4)});
    let mut app = app(jobs, json!({"variants": variants}));
    app.tab = Tab::Profiles;
    let five = "bytes=16777216 no_progress=5000 records=65536 same_time=400 turns=20000";
    for (wide, narrow) in [
        (
            format!("│disk_depth=8 {five} "),
            "│disk_depth=8 bytes=16777216 no_progress=5000 records=65536 +2 more ",
        ),
        (
            format!("│disk_depth=16 {five} "),
            "│disk_depth=16 bytes=16777216 no_progress=5000 records=65536 +2 more ",
        ),
        (format!("│{five} "), five),
    ] {
        for (width, height, line) in [(180, 40, wide.as_str()), (80, 24, narrow)] {
            let shown = screen(&app, width, height);
            assert!(shown.contains(line), "{width} lacks {line:?}: {shown}");
        }
        key(&mut app, KeyCode::Down.into());
    }
}

/// Two variants of one profile on one build that differ in `turns`, one of the
/// five common counts, and in `disk_depth`; a third one on another build, whose
/// `actors` differ as well; and two of another profile with equal counts.
/// Rejects a list that opens with one fixed key, the order of the keys alone, a
/// count that stands twice, a comparison across builds, and a remainder that
/// counts a key that no line would show.
#[test]
fn the_workload_detail_compares_the_variants_of_one_profile_and_build() {
    let counts = |actors: u64, disk_depth: u64, turns: u64| {
        json!({"actors": actors, "bytes": 16_777_216, "disk_depth": disk_depth,
               "no_progress": 5000, "records": 65_536, "same_time": 400, "turns": turns})
    };
    let ids = ["1", "2", "3", "4", "5"].map(|digit| digit.repeat(64));
    let jobs = [
        ("upload", "b"),
        ("upload", "b"),
        ("upload", "c"),
        ("verify", "b"),
        ("verify", "b"),
    ]
    .into_iter()
    .zip(&ids)
    .enumerate()
    .map(|(n, ((profile, build), variant))| {
        let mut row = job(n, profile, "pass");
        row["build"] = json!(build.repeat(64));
        row["variant"] = json!(variant);
        row
    })
    .collect();
    let [first, second, third, fourth, fifth] = &ids;
    let variants = json!({first: counts(16, 8, 20_000), second: counts(16, 16, 30_000),
                          third: counts(4, 8, 20_000), fourth: counts(16, 8, 20_000),
                          fifth: counts(16, 8, 20_000)});
    let mut app = app(jobs, json!({"variants": variants}));
    app.tab = Tab::Profiles;
    let five = "bytes=16777216 no_progress=5000 records=65536 same_time=400 turns=20000";
    for (variant, wide, narrow) in [
        (
            first,
            "disk_depth=8 turns=20000 bytes=16777216 no_progress=5000 records=65536 same_time=400",
            "disk_depth=8 turns=20000 bytes=16777216 no_progress=5000 records=65536 +1 more",
        ),
        (
            second,
            "disk_depth=16 turns=30000 bytes=16777216 no_progress=5000 records=65536 same_time=400",
            "disk_depth=16 turns=30000 bytes=16777216 no_progress=5000 +2 more",
        ),
        (third, five, five),
        (fourth, five, five),
        (fifth, five, five),
    ] {
        for (width, height, wanted) in [(180, 40, wide), (80, 24, narrow)] {
            let shown = screen(&app, width, height);
            let pane = &shown[shown.find(" workload ").unwrap()..];
            assert!(pane.contains(&variant[..8]), "{width}: {shown}");
            let line = pane.lines().find(|line| line.contains("bytes=")).unwrap();
            assert_eq!(line.trim_matches(['│', ' ']), wanted, "{width}: {shown}");
        }
        key(&mut app, KeyCode::Down.into());
    }
}

/// Two variants of one profile on one build that differ in `actors` alone, with
/// `disk_depth` equal, and then a third one beside them, which differs from the
/// first in `turns` and from the second in both. Rejects a fixed key beside the
/// five common ones, and a comparison with one other variant alone.
#[test]
fn the_workload_detail_names_each_count_in_which_any_other_variant_differs() {
    let counts = |actors: u64, turns: u64| {
        json!({"actors": actors, "bytes": 16_777_216, "disk_depth": 8,
               "no_progress": 5000, "records": 65_536, "same_time": 400, "turns": turns})
    };
    let (few, many, long) = (counts(16, 20_000), counts(4, 20_000), counts(16, 30_000));
    let rest = "bytes=16777216 no_progress=5000 records=65536 same_time=400";
    for (all, lines) in [
        (
            vec![few.clone(), many.clone()],
            vec![
                format!("actors=16 {rest} turns=20000"),
                format!("actors=4 {rest} turns=20000"),
            ],
        ),
        (
            vec![few, many, long],
            vec![
                format!("actors=16 turns=20000 {rest}"),
                format!("actors=4 turns=20000 {rest}"),
                format!("actors=16 turns=30000 {rest}"),
            ],
        ),
    ] {
        let mut variants = json!({});
        let jobs = (all.iter().enumerate())
            .map(|(n, counts)| {
                let variant = (n + 1).to_string().repeat(64);
                variants[&variant] = counts.clone();
                let mut row = job(n, "upload", "pass");
                row["build"] = json!("b".repeat(64));
                row["variant"] = json!(variant);
                row
            })
            .collect();
        let mut app = app(jobs, json!({"variants": variants}));
        app.tab = Tab::Profiles;
        for wanted in lines {
            let shown = screen(&app, 180, 40);
            let pane = &shown[shown.find(" workload ").unwrap()..];
            let line = pane.lines().find(|line| line.contains("bytes=")).unwrap();
            assert_eq!(line.trim_matches(['│', ' ']), wanted, "{shown}");
            key(&mut app, KeyCode::Down.into());
        }
    }
}

#[test]
fn the_minimum_size_overview_keeps_whole_fact_counts() {
    let mut jobs: Vec<Value> = (0..12).map(|n| job(n, "get", "pass")).collect();
    for n in 12..24 {
        jobs.push(
            json!({"id": format!("{n:064x}"), "profile": "get", "campaign": "c",
                         "run": n, "variant": "v1", "state": "queued"}),
        );
    }
    let app = app(
        jobs,
        json!({"space": {"free_bytes": 549_755_813_888u64, "free_inodes": 12_300_000u64},
               "probes": 123}),
    );
    let shown = screen(&app, MIN_WIDTH, MIN_HEIGHT);
    assert!(shown.contains("12 queue"), "{shown}");
    assert!(shown.contains("123 probe"), "{shown}");
}

/// At 62 columns the long storage line takes 58 of the 60 inside the pane,
/// where the mark needs three. Rejects a critical mark cut to the one
/// character of a warning, and the short line where the long one has room.
#[test]
fn overview_keeps_both_critical_marks_on_a_flagged_fact() {
    let app = app(
        vec![
            job(0, "get", "pass"),
            json!({"id": "bad", "held": "job binding differs"}),
        ],
        json!({"space": {"free_bytes": 1u64 << 30, "free_inodes": 70_000}, "probes": 1}),
    );
    let fact = |width: u16, name: &str| {
        let shown = screen(&app, width, 24);
        let line = shown.lines().find(|line| line.contains(name)).unwrap();
        line.trim_matches('│').trim_end().to_owned()
    };
    assert_eq!(
        [fact(63, "storage "), fact(62, "storage ")],
        [
            "storage    1.0 GiB free · 70.0k inodes free · 1 probe dirs !!",
            "storage 1.0 GiB free · 70.0k inodes · 1 probes !!",
        ]
    );
    for width in MIN_WIDTH..110 {
        for name in ["jobs ", "storage "] {
            let line = fact(width, name);
            assert!(line.ends_with(" !!"), "{width}: {line}");
        }
    }
}

#[test]
fn an_oversized_wall_limit_renders_without_overflow() {
    let app = app(
        vec![job(0, "get", "pass")],
        json!({"config": {"verified": {"config": {"wall": u64::MAX, "slots": 1}}}}),
    );
    let shown = screen(&app, 120, 40);
    assert!(shown.contains("wall limit"), "{shown}");
}

#[test]
fn the_minimum_size_view_names_ctrl_c_while_a_prefix_is_pending() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('g')),
    );
    let shown = screen(&app, 40, 10);
    assert!(shown.contains("ctrl-c quits"), "{shown}");
}

#[test]
fn the_header_names_the_controller_the_lock_reports() {
    let summary = |lock: Value, state: &str, theme: &Theme| {
        let mut row = job(0, "get", "pass");
        row["state"] = json!(state);
        let app = app(vec![row], json!({"lock": lock}));
        header::summary(&app, theme, 200, Clocks::now()).0
    };
    let shown = |lock: Value, state: &str| {
        summary(lock, state, &theme())
            .spans
            .iter()
            .find(|span| span.content.contains("controller") || span.content.contains(" pid "))
            .map(|span| (span.content.to_string(), span.style))
    };
    let running = json!({"holders": [
        {"command": "report", "mode": "shared", "pid": 7},
        {"command": "dispatch", "mode": "exclusive", "pid": 41234},
    ]});
    assert_eq!(shown(running, "queued").unwrap().0, "dispatch pid 41234");
    let anonymous = json!({"holders": [{"command": null, "mode": "exclusive", "pid": null}]});
    assert_eq!(shown(anonymous, "queued").unwrap().0, "controller running");
    let warned = format!("{} no visible controller", marker(Severity::Warning));
    for lock in [
        json!({"holders": []}),
        json!({"holders": [{"mode": "shared", "pid": 7}]}),
    ] {
        for state in ["queued", "waiting", "settling", "running"] {
            let (text, style) = shown(lock.clone(), state).unwrap();
            assert_eq!(
                (text.as_str(), style),
                (warned.as_str(), theme().warning),
                "{state}"
            );
        }
        let (text, style) = shown(lock, "settled").unwrap();
        assert_eq!(
            (text.as_str(), style),
            ("no visible controller", theme().muted)
        );
    }
    let plain = Theme::resolve(ColorDepth::None, Glyphs::Unicode);
    let texts = |state| -> Vec<String> {
        summary(json!({"holders": []}), state, &plain)
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect()
    };
    assert!(
        texts("queued").contains(&warned),
        "the warning survives NO_COLOR"
    );
    assert!(texts("settled").contains(&"no visible controller".to_owned()));
    for lock in [
        json!({"unknown": "/proc/locks is absent"}),
        json!({"holders": [], "unknown": "/proc/locks is absent"}),
        json!({"holders": [{"mode": "new"}]}),
        json!({}),
    ] {
        assert_eq!(shown(lock, "queued").unwrap().0, "controller unknown");
    }
    let app = app(vec![job(0, "get", "pass")], json!({}));
    let line = header::summary(&app, &theme(), 200, Clocks::now()).0;
    assert!(
        line.spans
            .iter()
            .all(|span| !span.content.contains("controller")),
        "a snapshot without lock names no controller: {line:?}"
    );
}

/// The job counts and a pending refresh come before the controller, so
/// the room that drops one keeps the others.
#[test]
fn the_header_drops_the_controller_before_the_counts_and_a_pending_refresh() {
    let lock = json!({"holders": [{"command": "dispatch", "mode": "exclusive", "pid": 41234}]});
    let mut app = app(vec![job(0, "get", "pass")], json!({"lock": lock}));
    app.refresh_asked
        .get_or_insert_with(std::time::Instant::now);
    let texts = |room: usize| -> Vec<String> {
        header::summary(&app, &theme(), room, Clocks::now())
            .0
            .spans
            .iter()
            .map(|span| span.content.to_string())
            .collect()
    };
    let wide = texts(400);
    assert!(
        wide.iter().any(|text| text == "dispatch pid 41234"),
        "{wide:?}"
    );
    assert!(
        wide.iter().any(|text| text == "refresh pending"),
        "{wide:?}"
    );
    let full: usize = wide.iter().map(|text| crate::tui::text::width(text)).sum();
    let narrow = texts(full - 2);
    assert!(
        !narrow.iter().any(|text| text.contains("pid")),
        "{narrow:?}"
    );
    assert!(
        narrow.iter().any(|text| text.contains("running ·")),
        "{narrow:?}"
    );
    assert!(
        narrow.iter().any(|text| text == "refresh pending"),
        "{narrow:?}"
    );
}

#[test]
fn a_failed_fetch_does_not_add_its_duration_to_the_snapshot_age() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.fetched_at = Some(Clocks::now() - Duration::from_secs(20));
    app.fail("timed out", Duration::from_secs(300));
    let line = header::summary(&app, &theme(), 200, Clocks::now()).0;
    let age = line
        .spans
        .iter()
        .find(|span| span.content.contains("old"))
        .unwrap();
    assert!(!age.content.contains("5m"), "{}", age.content);
}

#[test]
fn the_footer_names_the_keys_a_pending_prefix_accepts() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.tab = Tab::Profiles;
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('g')),
    );
    let shown = screen(&app, 120, 40);
    assert!(shown.contains("g…   gg first row"), "{shown}");
}

#[test]
fn a_newline_in_a_finding_id_leaves_out_the_commands() {
    let mut extra = findings();
    extra["findings"][0]["id"] = json!("a\nb");
    extra["failure_groups"][0]["findings"] = json!(["a\nb"]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, 200, 55);
    assert!(shown.contains("control character"), "{shown}");
    assert!(!shown.contains("campaign dispose"), "{shown}");
}

/// The state path is clean, and the reason of a job's unavailable history reads
/// like it once its tab is expanded. Rejects a pane that leaves the commands out
/// for the text of another.
#[test]
fn a_state_path_that_another_text_reads_like_keeps_its_commands() {
    let mut extra = findings();
    extra["state"] = json!("/a      b");
    let mut row = job(0, "get", "violation");
    row["attempts_held"] = json!({"held": "/a\tb"});
    let mut app = app(vec![row], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, 200, 55);
    assert!(
        shown.contains("campaign triage --state '/a      b' "),
        "{shown}"
    );
    assert!(
        shown.contains("campaign dispose --state '/a      b' "),
        "{shown}"
    );
}

#[test]
fn a_group_targets_its_first_unresolved_finding() {
    let mut extra = findings();
    extra["findings"] = json!([
        {"id": "a-0001", "resolved": true},
        {"id": "a-0002"},
    ]);
    extra["failure_groups"][0]["findings"] = json!(["a-0001", "a-0002"]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.tab = Tab::Findings;
    assert_eq!(app.derived().unwrap().group_summaries[0].target, Some(1));
    let shown = screen(&app, 200, 55);
    assert!(shown.contains("<id> = a-0002"), "{shown}");
}

/// A fetch returned, and the header is drawn at a reading that the case gives,
/// as is the one of the return. Behind three minutes of sleep the boot clock and
/// the wall clock went on, and the monotonic clock did not. A wall clock that is
/// set ahead or back by itself leaves the age and `STALE` as they were. Where one
/// of the two readings lacks the boot clock, or both do, the larger of the two
/// others counts, and the next draw that has both gives the age by the boot clock
/// again, with the same observation shown. Rejects an age by the monotonic clock
/// alone, one that takes the wall clock where there is a boot clock, and one that
/// is kept from draw to draw.
#[test]
fn the_header_age_counts_from_fetch_completion_on_either_clock() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    let age = |app: &App, now: Clocks| {
        header::summary(app, &theme(), 200, now)
            .0
            .spans
            .iter()
            .find(|span| span.content.contains("old"))
            .unwrap()
            .content
            .to_string()
    };
    let mut returned = |completed: Clocks, draws: &[(Clocks, &str)]| {
        let mut next = app.shown();
        next.observed_ms += 1;
        let mut fetch = Fetch::now(Ok(app.derive(next)), Duration::ZERO);
        fetch.completed = completed;
        app.apply(fetch);
        for (draw, (now, shown)) in draws.iter().enumerate() {
            assert_eq!(age(&app, *now), *shown, "draw {draw}");
        }
    };
    let (second, step) = (Duration::from_secs(1), Duration::from_secs(180));
    let both = Clocks {
        boot: Some(50_000 * second),
        ..Clocks::now()
    };
    let lacks = Clocks { boot: None, ..both };
    let awake = Clocks {
        awake: lacks.awake + 120 * second,
        ..lacks
    };
    returned(lacks, &[(awake, "snapshot 2m old STALE")]);
    let (ahead, back) = (both.wall + step, both.wall - step);
    for (from, to) in [(lacks, lacks), (both, lacks), (lacks, both)] {
        let (ahead, back) = (Clocks { wall: ahead, ..to }, Clocks { wall: back, ..to });
        let (aged, young) = ("snapshot 3m old STALE", "snapshot 0s old");
        returned(from, &[(ahead, aged), (back, young)]);
    }
    let slept = Clocks {
        awake: both.awake,
        ..both + step
    };
    returned(both, &[(slept, "snapshot 3m old STALE")]);
    for wall in [ahead, back] {
        returned(both, &[(Clocks { wall, ..both }, "snapshot 0s old")]);
    }
    let failed = Clocks {
        wall: ahead,
        ..lacks + 2 * second
    };
    let read = Clocks {
        wall: ahead,
        ..both + 3 * second
    };
    let draws = [(failed, "snapshot 3m old STALE"), (read, "snapshot 3s old")];
    returned(both, &draws);
}

#[test]
fn r_shows_a_pending_refresh_until_a_later_fetch_returns() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    let earlier = Fetch::now(Ok(app.derive(app.shown())), Duration::ZERO);
    let pressed = crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('r')),
    );
    assert_eq!(pressed, crate::state::Effect::Refresh);
    let header = |app: &App| screen(app, 120, 40).lines().next().unwrap().to_owned();
    assert!(header(&app).contains("refresh pending"));
    app.take(earlier);
    assert!(header(&app).contains("refresh pending"));
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    assert!(!header(&app).contains("refresh pending"));
}

#[test]
fn the_footer_lists_only_keys_that_act_on_the_current_view() {
    let finding = format!("{:064x}-0001", 0);
    let mut extra = findings();
    extra["findings"][0]["id"] = json!(finding);
    extra["failure_groups"][0]["findings"] = json!([finding]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    let footer = |app: &App| screen(app, 200, 40).lines().last().unwrap().to_owned();
    assert!(footer(&app).contains("1-5 tab"), "{}", footer(&app));
    assert!(!footer(&app).contains("j/k"), "{}", footer(&app));
    app.tab = Tab::Findings;
    assert!(
        footer(&app).contains("enter open as jobs"),
        "{}",
        footer(&app)
    );
    assert!(!footer(&app).contains("^o back"), "{}", footer(&app));
    assert!(!footer(&app).contains("n/N"), "{}", footer(&app));
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Enter),
    );
    assert_eq!(app.tab, Tab::Jobs);
    assert!(footer(&app).contains("^o back"), "{}", footer(&app));
    assert!(footer(&app).contains("esc clear"), "{}", footer(&app));
}

fn styled(app: &App, width: u16, height: u16, theme: &Theme) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let keymap = Keymap::default_map();
    terminal
        .draw(|frame| draw(frame, app, theme, &keymap))
        .unwrap();
    terminal
}

/// A tab in a cause would erase cells and an ESC would print as stray
/// text, so snapshot text reaches the screen as visible characters and a
/// finding id that held one leaves out its commands.
#[test]
fn snapshot_text_reaches_the_screen_without_control_characters() {
    let mut extra = findings();
    extra["failure_groups"][0]["cause"] = json!("violation, bad\tcause\u{1b}[31m");
    extra["lock"] =
        json!({"holders": [{"command": "dis\u{1b}patch", "mode": "exclusive", "pid": 9}]});
    let mut app = app(vec![job(0, "get\u{7}x", "violation")], extra);
    app.tab = Tab::Findings;
    let shown = screen(&app, 200, 55);
    assert!(shown.contains("dis\\u{1b}patch pid 9"), "{shown}");
    // The tab stops count from the start of the cause, before the view
    // drops its `violation, ` prefix.
    assert!(shown.contains("bad  cause\\u{1b}[31m"), "{shown}");
    app.tab = Tab::Profiles;
    assert!(screen(&app, 200, 55).contains("get\\u{7}x"));
    let d = app.derived().unwrap();
    assert!(
        d.signals
            .iter()
            .all(|signal| !signal.title.contains(char::is_control))
    );
}

/// A snapshot whose only job is held leaves the matrix with zero runs.
#[test]
fn profiles_with_zero_runs_render_and_title_no_runs() {
    let held = json!({"id": format!("{:064x}", 1), "held": "job binding differs"});
    let mut app = app(vec![held], json!({}));
    app.tab = Tab::Profiles;
    for (width, height) in [(60, 16), (80, 24), (160, 45)] {
        let shown = screen(&app, width, height);
        assert!(shown.contains("no runs"), "{width}x{height}: {shown}");
    }
}

/// A wide profile name is cut by display width, so the variant column
/// keeps its place.
#[test]
fn a_wide_profile_name_keeps_the_columns_after_it_in_place() {
    let jobs = vec![
        job(0, &"日本".repeat(20), "violation"),
        job(1, "get", "violation"),
    ];
    let mut app = app(jobs, json!({}));
    app.tab = Tab::Profiles;
    let terminal = styled(&app, 120, 30, &theme());
    let buffer = terminal.backend().buffer();
    let columns: Vec<u16> = (0..30)
        .filter_map(|y| {
            (0..119).find(|&x| buffer[(x, y)].symbol() == "v" && buffer[(x + 1, y)].symbol() == "1")
        })
        .take(2)
        .collect();
    assert_eq!(columns.len(), 2, "two table rows: {buffer:?}");
    assert_eq!(columns[0], columns[1], "{columns:?}");
}

/// Without color the selected row and the current tab use reverse video,
/// and the selected row also carries the marker.
#[test]
fn no_color_keeps_the_selection_and_current_tab_visible() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    app.tab = Tab::Jobs;
    let theme = Theme::resolve(ColorDepth::None, Glyphs::Unicode);
    let terminal = styled(&app, 120, 40, &theme);
    let buffer = terminal.backend().buffer();
    let row = (0..40)
        .find(|&y| buffer[(1, y)].symbol() == "▌")
        .expect("a selected row marker");
    assert!(buffer[(5, row)].modifier.contains(Modifier::REVERSED));
    let tab = (0..120)
        .find(|&x| buffer[(x, 1)].symbol() == "J")
        .expect("the Jobs tab title");
    assert!(buffer[(tab, 1)].modifier.contains(Modifier::REVERSED));
    assert!(
        buffer
            .content
            .iter()
            .all(|cell| cell.fg == ratatui::style::Color::Reset)
    );
}

/// ASCII glyphs draw nothing outside ASCII but the plain box borders.
#[test]
fn ascii_glyphs_leave_only_ascii_and_borders_on_screen() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    let next = parsed(json!({
        "format": 1, "observed_ms": 5_060_000, "state": "/state",
        "jobs": [job(0, "get", "violation"), job(1, "get", "pass")],
    }));
    app.feed(next, Duration::from_millis(3));
    let theme = Theme::resolve(ColorDepth::Ansi16, Glyphs::Ascii);
    for (tab, help) in Tab::ALL
        .into_iter()
        .flat_map(|tab| [(tab, false), (tab, true)])
    {
        app.tab = tab;
        app.help = help;
        let terminal = styled(&app, 120, 40, &theme);
        for cell in &terminal.backend().buffer().content {
            let symbol = cell.symbol();
            assert!(
                symbol.is_ascii() || "─│┌┐└┘├┤┬┴┼".contains(symbol),
                "{tab:?} help={help} drew {symbol:?}"
            );
        }
    }
}

/// `--ascii` draws a middle dot of the monitor as `-`. Rejects a command
/// whose state directory is redrawn with it, which names another directory
/// than the command that `y` copies, and a separator that stays as it is.
#[test]
fn ascii_replay_text_names_the_same_state_as_the_copy_key() {
    let theme = Theme::resolve(ColorDepth::Ansi16, Glyphs::Ascii);
    for state in [
        "trial runs-west",
        "trial runs·west",
        "trial runs·\u{fe0e}west",
        "trial runs·\u{e01ef}west",
        "trial runs☎\u{fe0e}west",
    ] {
        let mut extra = findings();
        extra["state"] = json!(state);
        let mut app = app(vec![job(0, "get", "violation")], extra);
        let drawn = |app: &App, text: &str| {
            let terminal = styled(app, 200, 55, &theme);
            let buffer = terminal.backend().buffer();
            let mut lines = (0..55).map(|y| {
                let cells = (0..200).map(|x| buffer[(x, y)].symbol());
                cells.collect::<String>()
            });
            lines.find(|line| line.contains(text)).unwrap()
        };
        app.tab = Tab::Findings;
        let replay = drawn(&app, "campaign triage --state ");
        let dispose = drawn(&app, "campaign dispose --state ");
        let crate::state::Effect::Yank(copied) = key(&mut app, KeyCode::Char('y').into()) else {
            panic!("y copies the replay command");
        };
        let named = format!("--state '{state}' ");
        assert!(copied.contains(&named), "{copied}");
        assert!(
            replay.contains(&copied),
            "shown: {replay}\ncopied: {copied}"
        );
        assert!(dispose.contains(&named), "{dispose}");
        app.tab = Tab::Signals;
        let groups = app.signals().iter();
        app.selections[Tab::Signals.index()] = groups
            .map(|signal| signal.detector)
            .position(|detector| detector == "failure-group")
            .unwrap();
        let detail = drawn(&app, "Replay with `campaign triage");
        assert!(detail.contains(&named), "{detail}");
        drawn(&app, "critical - service - detector failure-group");
    }
}

/// A state directory's name holds a middle dot with a variation selector behind
/// it, and nothing marks the path as literal: in the title of the pane on a
/// small screen, and in the line that names the source. Rejects `--ascii` that
/// takes the selector off, which names another directory, for the selector that
/// is in use and for the last one, and one that no longer redraws the separators
/// beside the path.
#[test]
fn ascii_keeps_a_dot_with_its_selector_in_a_compact_path() {
    for state in ["/runs·\u{fe0e}west", "/runs·\u{e01ef}west"] {
        let mut extra = findings();
        extra["state"] = json!(state);
        let mut app = app(vec![job(0, "get", "violation")], extra);
        app.source = format!("campaign status --state {state}");
        app.tab = Tab::Findings;
        let theme = Theme::resolve(ColorDepth::Ansi16, Glyphs::Ascii);
        let terminal = styled(&app, 60, 16, &theme);
        let cells = terminal.backend().buffer().content.iter();
        let shown: String = cells.map(|cell| cell.symbol()).collect();
        for line in [
            format!(" group - paths under {state} "),
            format!(" - campaign status --state {state} "),
        ] {
            assert!(shown.contains(&line), "lacks {line:?}: {shown}");
        }
    }
}

/// `--ascii` with a finding whose id is longer than the small screen, and a
/// source whose path holds a tab. Rejects a cut that is left as `…` since it
/// stands beside literal text, a mark of literal text that reaches the terminal,
/// and a source that is drawn without its tab, as if its name had none.
#[test]
fn ascii_draws_the_cut_of_an_id_and_the_source_as_display_text() {
    let id = format!("{:064x}-0001", 7);
    let mut extra = findings();
    extra["failure_groups"][0]["findings"] = json!([id]);
    let mut app = app(vec![job(0, "get", "violation")], extra);
    app.source = "/runs\twest.json".into();
    app.tab = Tab::Findings;
    let theme = Theme::resolve(ColorDepth::Ansi16, Glyphs::Ascii);
    let terminal = styled(&app, 60, 16, &theme);
    let cells = terminal.backend().buffer().content.iter();
    let shown: String = cells.clone().map(|cell| cell.symbol()).collect();
    let cut = format!("> <id> = {}.", &id[..48]);
    assert!(shown.contains(&cut), "{shown}");
    assert!(shown.contains("/runs   west.json"), "{shown}");
    for cell in cells {
        let known = ratatui::style::Modifier::all();
        assert!(known.contains(cell.modifier), "{:?}", cell.symbol());
    }
}

/// The layout is a pure function of the frame size and the state: below
/// the minimum the compact view takes the frame, the header and footer
/// keep their rows at every size, and the Overview drops its outcome band
/// on a short body and adds the trend from 110 columns.
#[test]
fn the_layout_keeps_its_breakpoints_without_a_terminal() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    let rect = |width, height| ratatui::layout::Rect::new(0, 0, width, height);
    assert!(layout::layout(rect(MIN_WIDTH - 1, MIN_HEIGHT), &app).is_none());
    assert!(layout::layout(rect(MIN_WIDTH, MIN_HEIGHT - 1), &app).is_none());
    for (width, height) in [(60, 16), (80, 24), (120, 40), (200, 55)] {
        let areas = layout::layout(rect(width, height), &app).unwrap();
        assert_eq!((areas.header.height, areas.footer.height), (3, 1));
        assert_eq!(areas.footer.y, height - 1);
        let layout::Body::Overview(panes) = areas.body else {
            panic!("Overview body at {width}x{height}");
        };
        assert_eq!(panes.trend.is_some(), width >= 110, "{width}x{height}");
        assert!(panes.signals.height >= 3, "{width}x{height}");
        let below = panes.signals.y + panes.signals.height;
        assert_eq!(
            below, areas.footer.y,
            "{width}x{height}: panes fill the body"
        );
    }
    let short = layout::overview(rect(60, 12), 3);
    assert_eq!(
        short.domains.height, 0,
        "the band gives its rows to the signals"
    );
    app.tab = Tab::Findings;
    let areas = layout::layout(rect(80, 24), &app).unwrap();
    let layout::Body::Split { list, detail } = areas.body else {
        panic!("Findings splits its body");
    };
    assert!(list.height <= (list.height + detail.height) * 2 / 5 + 1);
    assert_eq!(list.y + list.height, detail.y);
    let (table, pane, depth) = layout::profiles(rect(60, 12), 4);
    assert_eq!(depth, 4);
    assert_eq!(table.height + pane.height, 12);
    assert_eq!(
        layout::profiles(rect(60, 8), 4).2,
        1,
        "a short body keeps one digit"
    );
}

/// The header summary shows the severity counts, the age and PAUSED on
/// every tab, and the fetch error only while it fits.
#[test]
fn the_header_summary_keeps_counts_and_age_and_adds_the_error_when_it_fits() {
    let mut app = app(vec![job(0, "get", "violation")], findings());
    app.fail("ssh: connection refused", Duration::from_millis(5));
    crate::state::tests::key(
        &mut app,
        ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char('p')),
    );
    for tab in Tab::ALL {
        app.tab = tab;
        let top = screen(&app, 200, 40).lines().next().unwrap().to_owned();
        for part in [
            "critical",
            "warning",
            "old",
            "PAUSED",
            "running",
            "connection refused",
        ] {
            assert!(top.contains(part), "{tab:?} lacks {part:?}: {top}");
        }
    }
    let (narrow, shown) = header::summary(&app, &theme(), 50, Clocks::now());
    assert!(!shown, "{narrow}");
    let header = screen(&app, 60, 16)
        .lines()
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        header.contains("PAUSED") && header.contains("connection"),
        "{header}"
    );
}

/// The screen stands paused for an hour while another snapshot waits. At 60
/// columns the long words take all 58 inside the border ahead of `PAUSED`.
/// Rejects a bar that cuts the word which says that the screen stands still,
/// one that shortens its words with room left, one that keeps the note on the
/// held snapshot in the place of `PAUSED`, and one that puts a count behind
/// the mark of the other severity.
#[test]
fn stale_paused_snapshot_keeps_its_pause_label_at_minimum_width() {
    let mut app = app(vec![job(0, "get", "pass")], json!({}));
    app.fetched_at = Some(Clocks::now() - Duration::from_secs(3_630));
    key(&mut app, KeyCode::Char('p').into());
    let mut next = app.shown();
    next.observed_ms += 1;
    app.feed(next, Duration::ZERO);
    let top = |app: &App, width| screen(app, width, 24).lines().next().unwrap().to_owned();
    (app.data_mut().critical, app.data_mut().warnings) = (1, 3);
    for (width, bar) in [
        (
            80,
            " !! 1 critical · ! 3 warning · snapshot 1h00m old STALE · PAUSED other held ",
        ),
        (60, " !! 1 · ! 3 · 1h00m old STALE · PAUSED other held "),
    ] {
        let shown = top(&app, width);
        assert!(shown.contains(bar), "{width} lacks {bar:?}: {shown}");
    }
    (app.data_mut().critical, app.data_mut().warnings) = (100_000, 200_000);
    let crowded = top(&app, 60);
    let bar = " !! 100000 · ! 200000 · 1h00m old STALE · PAUSED ";
    assert!(crowded.contains(bar), "{crowded}");
    assert!(!crowded.contains("other"), "{crowded}");
}

/// An observation is 90 s old when the monitor is paused. Its source gives
/// the same one again, and the poll behind that fails. Rejects `other held`
/// for a repeat, its absence for an observation that is another one, older or
/// newer, and a word that calls an older one newer.
#[test]
fn an_unchanged_file_while_paused_is_not_advertised_as_a_newer_snapshot() {
    let mut app = Monitor::new();
    let snapshot = parsed(json!({}));
    let mut first = Fetch::now(Ok(app.derive(snapshot.clone())), Duration::ZERO);
    first.completed = first.completed - Duration::from_secs(90);
    app.apply(first);
    let top = |app: &App| screen(app, 180, 24).lines().next().unwrap().to_owned();
    let p = |app: &mut App| key(app, KeyCode::Char('p').into());
    p(&mut app);
    app.feed(snapshot.clone(), Duration::ZERO);
    app.fail("last poll failed", Duration::ZERO);
    let paused = top(&app);
    p(&mut app);
    let resumed = top(&app);
    for (bar, part) in [(&paused, "PAUSED"), (&paused, "STALE"), (&resumed, "STALE")] {
        assert!(bar.contains(part), "lacks {part}: {bar}");
        assert!(bar.contains("last poll failed"), "{bar}");
    }
    assert!(paused.contains("PAUSED · "), "{paused}");
    p(&mut app);
    for observed_ms in [snapshot.observed_ms - 1, snapshot.observed_ms + 1] {
        let mut next = snapshot.clone();
        next.observed_ms = observed_ms;
        app.feed(next, Duration::ZERO);
        assert!(top(&app).contains("PAUSED other held"), "{}", top(&app));
    }
}

/// The state directory runs out of inodes between two reads of one observation.
/// Rejects a pause that says nothing of the critical signal that waits, and the
/// note for a read that gives what is shown.
#[test]
fn a_repeat_with_another_signal_is_noted_while_paused() {
    let mut app = Monitor::new();
    let shown = parsed(json!({}));
    app.feed(shown.clone(), Duration::ZERO);
    key(&mut app, KeyCode::Char('p').into());
    let mut full = shown.clone();
    full.space.as_mut().unwrap().free_inodes = 0;
    for (read, noted) in [(&shown, false), (&full, true), (&shown, false)] {
        app.feed(read.clone(), Duration::ZERO);
        let top = screen(&app, 180, 24).lines().next().unwrap().to_owned();
        assert!(top.contains("PAUSED"), "{top}");
        assert_eq!(top.contains("PAUSED other held"), noted, "{top}");
    }
}

const SIZES: [(u16, u16); 4] = [(60, 16), (80, 24), (120, 40), (200, 55)];

/// The source gives the shown observation again with the same signals, and what
/// a person can do next differs: the other finding of the group is the open one,
/// the open one has a decision, its replay has a result, a resolved group lists
/// its findings in another order, a job came, the commands name another state
/// directory, or an id that reads the same holds a tab, so its command is
/// refused. Rejects a comparison of the stamps and the signals alone, or of the
/// groups and the findings beside them, a note for each repeat, and a comparison
/// that a frame makes again: the last frame meets lists that differ, and says
/// what the receipt of the repeat found.
#[test]
fn a_repeat_with_another_target_decision_or_evidence_is_noted_while_paused() {
    let finding = |id: &str, resolved: bool| {
        json!({"id": id, "resolved": resolved, "triage": null, "dispositions": [],
               "verified": {"kind": "violation", "admission": {"job": {"experiment": {
                   "profile": "get", "run": 0}}}}})
    };
    let read = |findings: [&Value; 2], members: [&str; 2]| {
        let open = findings.iter().filter(|row| row["resolved"] == false);
        parsed(json!({
            "findings": findings,
            "failure_groups": [{
                "kind": "violation", "identity": "02aa", "cause": "violation, violating Progress",
                "findings": members, "profiles": ["get"], "runs": [0],
                "unresolved": open.count()}],
        }))
    };
    let (a, b) = (finding("a-0001", false), finding("b-0001", true));
    let (a_resolved, b_open) = (finding("a-0001", true), finding("b-0001", false));
    let (mut decided, mut replayed) = (a.clone(), a.clone());
    decided["dispositions"] = json!([{"decision": "harness"}]);
    replayed["triage"] = json!({"stalled": false, "limit_hit": null,
                                "latest": {"state": "complete", "status": "reproduced"}});
    let order = ["a-0001", "b-0001"];
    let resolved = read([&a_resolved, &b], order);
    let (mut joined, mut moved) = (resolved.clone(), resolved.clone());
    joined.jobs = parsed(json!({"jobs": [job(0, "get", "pass")]}))
        .jobs
        .clone();
    moved.state = "/moved".into();
    let spelled = |id: &str| read([&finding(id, false), &b], [id, "b-0001"]);
    let top = |app: &App| screen(app, 180, 24).lines().next().unwrap().to_owned();
    for (shown, others) in [
        (
            read([&a, &b], order),
            vec![
                read([&a_resolved, &b_open], order),
                read([&decided, &b], order),
                read([&replayed, &b], order),
            ],
        ),
        (
            resolved,
            vec![read([&a_resolved, &b], ["b-0001", "a-0001"]), joined, moved],
        ),
        (spelled("a       b"), vec![spelled("a\tb")]),
    ] {
        let mut app = Monitor::new();
        app.feed(shown.clone(), Duration::ZERO);
        key(&mut app, KeyCode::Char('p').into());
        for other in others {
            let signals = &app.derive(other.clone()).signals;
            assert_eq!(signals, app.signals(), "premise: the signals are equal");
            for (again, noted) in [(&shown, false), (&other, true), (&shown, false)] {
                app.feed(again.clone(), Duration::ZERO);
                let top = top(&app);
                assert!(top.contains("PAUSED"), "{top}");
                assert_eq!(
                    top.contains("PAUSED other held"),
                    noted,
                    "{:?}: {top}",
                    again.findings
                );
            }
        }
        app.data_mut().snapshot.findings.clear();
        assert!(!top(&app).contains("other held"), "{}", top(&app));
    }
}

/// Every tab draws at the minimum, a default and two wide sizes with both
/// glyph sets, keeps the summary bar and its content, and in ASCII draws
/// nothing outside ASCII but the plain borders.
#[test]
fn every_tab_draws_at_every_size_with_both_glyph_sets() {
    let mut app = app(
        vec![job(0, "get", "violation"), job(1, "put", "unsuccessful")],
        findings(),
    );
    for glyphs in [Glyphs::Unicode, Glyphs::Ascii] {
        let theme = Theme::resolve(ColorDepth::Ansi16, glyphs);
        for (width, height) in SIZES {
            for (tab, expected) in [
                (Tab::Overview, "attempts"),
                (Tab::Signals, "violating Progress"),
                (Tab::Profiles, "get"),
                (Tab::Jobs, "violation"),
                (Tab::Findings, "a-0001"),
            ] {
                app.tab = tab;
                let terminal = styled(&app, width, height, &theme);
                let buffer = terminal.backend().buffer();
                let shown: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                let at = format!("{tab:?} at {width}x{height} with {glyphs:?}");
                assert!(shown.contains(expected), "{at} lacks {expected:?}");
                assert!(shown.contains("critical"), "{at} lacks the summary");
                if glyphs == Glyphs::Ascii {
                    let stray = buffer
                        .content
                        .iter()
                        .map(|cell| cell.symbol())
                        .find(|symbol| !symbol.is_ascii() && !"─│┌┐└┘".contains(symbol));
                    assert_eq!(stray, None, "{at}");
                }
            }
        }
    }
}

/// The selected row, the current tab and the severity flags stay visible at
/// every color depth: as the theme's selection style with color, as reverse
/// video without it, and with the flag's text marker in every case.
#[test]
fn selection_current_tab_and_severity_flags_hold_at_every_depth() {
    let mut app = app(
        vec![job(0, "get", "violation"), job(1, "put", "unsuccessful")],
        findings(),
    );
    app.tab = Tab::Jobs;
    app.filter = JobFilter::All;
    let shown = app.shown();
    app.feed(shown, Duration::ZERO);
    // The flagged job lists first; selecting the second row leaves the
    // flag drawn in its own style.
    app.selections[Tab::Jobs.index()] = 1;
    for depth in [
        ColorDepth::None,
        ColorDepth::Ansi16,
        ColorDepth::Indexed256,
        ColorDepth::TrueColor,
    ] {
        let theme = Theme::resolve(depth, Glyphs::Unicode);
        let terminal = styled(&app, 120, 40, &theme);
        let buffer = terminal.backend().buffer();
        let selected = (0..40)
            .find(|&y| buffer[(1, y)].symbol() == "▌")
            .unwrap_or_else(|| panic!("{depth:?}: no selection marker"));
        let cell = &buffer[(12, selected)];
        let tab = (0..120)
            .find(|&x| buffer[(x, 1)].symbol() == "J")
            .expect("the Jobs tab title");
        let current = &buffer[(tab, 1)];
        if depth == ColorDepth::None {
            assert!(cell.modifier.contains(Modifier::REVERSED), "{depth:?}");
            assert!(current.modifier.contains(Modifier::REVERSED), "{depth:?}");
        } else {
            assert_eq!(Some(cell.bg), theme.selection.bg, "{depth:?}");
            assert_eq!(Some(current.bg), theme.selection.bg, "{depth:?}");
        }
        let flagged: Vec<(u16, String)> = (0..40)
            .filter(|&y| {
                y > 3
                    && y != selected
                    && buffer[(0, y)].symbol() == "│"
                    && buffer[(1, y)].symbol() == " "
            })
            .filter_map(|y| {
                let flag: String = (3..5).map(|x| buffer[(x, y)].symbol()).collect();
                matches!(flag.trim(), "!!" | "!" | "i").then_some((y, flag))
            })
            .collect();
        assert!(!flagged.is_empty(), "{depth:?}: no flagged row\n{buffer:?}");
        for (y, flag) in flagged {
            let severity = match flag.trim() {
                "!!" => Severity::Critical,
                "!" => Severity::Warning,
                _ => Severity::Info,
            };
            assert_eq!(
                Some(buffer[(3, y)].fg),
                theme.severity(severity).fg,
                "{depth:?} row {y}"
            );
        }
    }
}

/// Every binding's label appears in the help overlay of a tab where it
/// acts, so help lists every key the table dispatches.
#[test]
fn the_help_overlay_lists_every_binding_label() {
    use crate::tui::keymap::{Context, Scope};
    let mut app = app(vec![job(0, "get", "violation")], findings());
    app.help = true;
    let keymap = Keymap::default_map();
    for binding in keymap.bindings() {
        let tab = match binding.scope {
            Scope::Any | Scope::Tabs => Tab::Overview,
            Scope::In(Context::Overview) => Tab::Overview,
            Scope::In(Context::Profiles) => Tab::Profiles,
            Scope::In(Context::Jobs) => Tab::Jobs,
            Scope::In(Context::Findings) => Tab::Findings,
            Scope::Lists | Scope::In(_) => Tab::Signals,
        };
        app.tab = tab;
        let shown = screen(&app, 200, 60);
        assert!(
            shown.contains(binding.label),
            "help on {tab:?} lacks {:?}: {shown}",
            binding.label
        );
    }
}

fn large_snapshot(jobs: usize) -> crate::snapshot::Snapshot {
    use crate::snapshot::{AttemptRow, Job, JobState, Settled, Snapshot};
    let classes = ["pass", "violation", "unsuccessful", "pass"];
    Snapshot {
        format: 1,
        observed_ms: 10_000_000,
        state: "/state".into(),
        config: None,
        space: None,
        probes: 0,
        held_probes: Vec::new(),
        variants: Default::default(),
        lock: Some(crate::snapshot::Lock {
            holders: Some(Vec::new()),
            unknown: None,
        }),
        jobs: (0..jobs)
            .map(|n| Job {
                id: format!("{n:064x}"),
                profile: format!("profile-{:02}", n % 40),
                campaign: "c".into(),
                run: Some((n / 40) as u64),
                variant: "v".into(),
                state: JobState::Settled,
                attempts_allowed: 1,
                result: Some(Settled {
                    attempt: Some(1),
                    class: Some(classes[n % classes.len()].into()),
                    ..Settled::default()
                }),
                attempts: vec![AttemptRow {
                    number: Some(1),
                    intent_ms: Some(1),
                    finished_ms: Some(9),
                    ..AttemptRow::default()
                }],
                ..Job::default()
            })
            .collect(),
        findings: Vec::new(),
        release_blockers: Vec::new(),
        failure_groups: Vec::new(),
    }
}

fn median_frame(app: &App, theme: &Theme) -> Duration {
    let keymap = Keymap::default_map();
    let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
    let mut frames: Vec<Duration> = (0..9)
        .map(|_| {
            let started = std::time::Instant::now();
            terminal
                .draw(|frame| draw(frame, app, theme, &keymap))
                .unwrap();
            started.elapsed()
        })
        .collect();
    frames.sort();
    frames[frames.len() / 2]
}

/// A frame builds rows only for the visible window, so at 10^5 jobs every
/// tab draws within 10 times the cost of the same tab at 100 jobs; a view
/// that built every row would cost about 1,000 times as much.
#[test]
fn a_frame_at_ten_to_the_fifth_jobs_costs_at_most_ten_times_the_visible_window() {
    let theme = theme();
    let mut small = Monitor::new();
    small.feed(large_snapshot(100), Duration::ZERO);
    let mut large = Monitor::new();
    large.feed(large_snapshot(100_000), Duration::ZERO);
    for monitor in [&mut small, &mut large] {
        monitor.filter = JobFilter::All;
        let shown = monitor.shown();
        monitor.feed(shown, Duration::ZERO);
    }
    for tab in Tab::ALL {
        small.tab = tab;
        large.tab = tab;
        let window = median_frame(&small, &theme).max(Duration::from_micros(200));
        let frame = median_frame(&large, &theme);
        assert!(
            frame <= window * 10,
            "{tab:?}: {frame:?} at 10^5 jobs against {window:?} at 100"
        );
    }
}
