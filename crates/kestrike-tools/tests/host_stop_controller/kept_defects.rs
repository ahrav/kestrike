use std::cell::Cell;
use std::rc::Rc;

use super::plane::{ALARMS, Action, CALLER, STATUS, State};
use super::sealing::{marks_in, window_end};
use super::steps::{Step, errno, links, syncs};
use super::{COPY, Case, listing, text_of};
use crate::host_stop_support::free_lock;

fn panic_in_the_sync_after(case: &Case, name: &'static str) {
    let mut linked = false;
    case.plant(Box::new(move |_, step| {
        if links(step, name) {
            linked = true;
        } else if linked && syncs(step) {
            panic!("a planted sync fault");
        }
        None
    }));
}

/// A sync panic after the link unwinds before the run counts `roles.json` as written. The run exits
/// 2 with `roles.json` as the only mark in `injection/`.
#[test]
fn a_panic_after_the_roles_marks_link_leaves_it_uncounted() {
    let mut case = Case::new("roles-panic-after-link");
    panic_in_the_sync_after(&case, "roles.json");
    let code = case.run();
    assert_eq!(code, 2, "{}", case.output());
    let stderr = case.stderr();
    assert!(
        stderr.contains("panic: a planted sync fault before roles.json stood"),
        "{stderr}"
    );
    assert!(stderr.contains("may stand"), "{stderr}");
    assert_eq!(case.ops(), [CALLER, STATUS]);
    assert_eq!(
        listing(&case.evidence),
        ["injection", "injection/roles.json", COPY]
    );
}

/// A sync panic after the link of `abort.json` unwinds before the abort path counts it as written:
/// `abort.json` stands beside `roles.json` and `stop.json`, standard error names `abort.json` as
/// unwritten and the run exits 1.
#[test]
fn a_panic_after_the_abort_marks_link_leaves_it_uncounted() {
    let mut case = Case::new("abort-panic-after-link");
    case.faulted(
        Action::Hook(Box::new(|state| {
            state.flip("gd2-guardrail-5", "ALARM");
            Action::Answer
        })),
        false,
    );
    panic_in_the_sync_after(&case, "abort.json");
    let code = case.run();
    assert_eq!(code, 1, "{}", case.output());
    let names: Vec<String> = case.marks().into_keys().collect();
    assert_eq!(names, ["abort", "roles", "stop"]);
    assert!(
        case.stderr().starts_with(
            "host-stop-controller: abort.json is unwritten: panic: a planted sync fault"
        ),
        "{}",
        case.stderr()
    );
}

/// A sync panic after the link of `collected.json` unwinds before `seal` counts the mark as
/// written: `seal` exits 2 with a line that ends `nothing written`, and `collected.json` stands in
/// `injection/` beside the marks the seal found there.
#[test]
fn a_panic_after_the_seals_link_leaves_it_uncounted() {
    let mut case = Case::new("seal-panic-after-link");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    let mut marks = marks_in(&root);
    panic_in_the_sync_after(&case, "collected.json");
    let at = case.lengths();
    assert_eq!(case.seal_at(&root), 2, "{}", case.output());
    assert_eq!(
        case.since(at),
        (
            String::new(),
            "host-stop-controller: panic: a planted sync fault; nothing written\n".to_owned()
        )
    );
    marks.push("collected.json".to_owned());
    marks.sort();
    assert_eq!(marks_in(&root), marks);
    drop(free_lock(&root.join("injection")));
}

/// The planted hook returns `EIO` on the first sync after the link of `name`, causing the write to
/// unlink the mark, and panics at the directory sync that follows the unlink, before the write
/// returns.
fn panic_in_the_sync_after_the_unlink_of(case: &Case, name: &'static str) {
    let mut at = 0;
    case.plant(Box::new(move |_, step| {
        match at {
            0 if links(step, name) => at = 1,
            1 if syncs(step) => {
                at = 2;
                return Some(errno(libc::EIO));
            }
            2 if matches!(step, Step::Unlink(unlinked) if *unlinked == name) => at = 3,
            3 if matches!(step, Step::FsyncDirectory(_)) => {
                at = 4;
                panic!("a planted sync fault");
            }
            _ => {}
        }
        None
    }));
}

/// When the directory sync after the mark's unlink panics, `seal` exits 2 with a line ending in
/// `nothing written`, and `injection/` holds the marks the seal found there. `run` exits 2 with the
/// refusal that says `injection/` is removed, and the evidence directory holds the package's copy
/// alone.
#[test]
fn a_panic_after_a_marks_unlink_leaves_the_name_vacant_and_the_mark_uncounted() {
    let mut case = Case::new("seal-panic-after-unlink");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    let marks = marks_in(&root);
    panic_in_the_sync_after_the_unlink_of(&case, "collected.json");
    let at = case.lengths();
    assert_eq!(case.seal_at(&root), 2, "{}", case.output());
    assert_eq!(
        case.since(at),
        (
            String::new(),
            "host-stop-controller: panic: a planted sync fault; nothing written\n".to_owned()
        )
    );
    assert_eq!(marks_in(&root), marks);
    drop(free_lock(&root.join("injection")));

    let mut case = Case::new("roles-panic-after-unlink");
    panic_in_the_sync_after_the_unlink_of(&case, "roles.json");
    assert_eq!(case.run(), 2, "{}", case.output());
    assert_eq!(
        (case.stdout(), case.stderr()),
        (
            String::new(),
            format!(
                "host-stop-controller: refused: panic: a planted sync fault before roles.json \
                 stood; {} is removed{}\n",
                case.evidence.join("injection").display(),
                super::spent_clause(&case)
            )
        )
    );
    assert_eq!(case.ops(), [CALLER, STATUS]);
    assert_eq!(listing(&case.evidence), [COPY]);
}

pub(crate) fn stall_before_the_requests_wall_reading(case: &Case, stall: f64) {
    let readings = Cell::new(0);
    case.plane.borrow_mut().ticking = Some(Rc::new(move |state: &mut State| {
        let quiet = state.log.last().is_some_and(|l| {
            l.op == ALARMS && l.time.is_some() && !l.marks.iter().any(|m| m == "stop")
        });
        if quiet && state.stops().is_empty() {
            readings.set(readings.get() + 1);
            if readings.get() == 3 {
                state.t += stall;
            }
        }
    }));
}

#[test]
fn a_stall_before_the_requests_wall_reading_moves_no_end_of_the_window() {
    for stall in [0.0, 3.0] {
        let mut case = Case::new("window-stall");
        case.plane.borrow_mut().transition_offset = -4;
        stall_before_the_requests_wall_reading(&case, stall);
        assert_eq!(case.run(), 0, "{stall}: {}", case.output());

        for outside in [-7, 6] {
            let mut case = Case::new("window-stall-outside");
            case.plane.borrow_mut().transition_offset = outside;
            stall_before_the_requests_wall_reading(&case, stall);
            let found = case.assert_aborted(
                "stop-not-shown",
                &["roles", "stop", "abort"],
                None,
                Some("does not show the request"),
            );
            assert_eq!(
                text_of(&found["abort"], "cause"),
                "stop-not-shown",
                "{stall} {outside}"
            );
        }
    }
}
