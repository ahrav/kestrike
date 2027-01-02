//! The case of a run over a host key with no assignment, as `init` with `none` leaves a state directory. It
//! stands in a module of its own below the run's cases, whose helpers it uses. The lab suite starts it with
//! every case of the owner binary's test target; the lane's list of lab cases names the cases of the files
//! its rule reads, and this file is none of them.

use super::*;

/// A host key with no assignment starts no owner. Over a state directory as `init` with `none` leaves it, the
/// host key with no record and no assignment, a run ends with status 1 at its mappings, and so it does over
/// this host's record that binds none. Once a record binds the volume and no `init` has signed for it, the
/// run goes on to the assignment's read and ends there with status 1 and the line of an absent assignment,
/// ahead of the gates, the store and the dataplane. Each run leaves both directories as they stood. The
/// three ends are the ones a run has today over such a directory; the case holds the form to them, so a form
/// that left an assignment of any kind beside the key, which a start would then read, fails here.
#[test]
fn a_run_over_a_host_key_with_no_assignment_ends_at_its_mappings_or_at_the_assignment_s_read() {
    let _locks = locking();
    let (files, state, config) = keyed_host("run-key-ahead");
    let (mapped, aside) = (state.join("mappings"), files.join("record.aside"));
    std::fs::rename(&mapped, &aside).expect("the record set aside");
    let none = [
        "init",
        "--config",
        config.to_str().expect("a path of text"),
        "none",
    ];
    let laid = crate::lab_tests::invoked(&none, Some("i-0123456789abcdef0"));
    // The key file stood, as behind a call that ended between its two writes: it is kept.
    let wrote = "init: the principal key file kept, the host key written; no assignment is signed: this \
                 host binds no volume, and init without none signs one once its mappings name the volume\n";
    assert_eq!(laid, (Some(0), wrote.to_owned(), String::new()));
    assert!(state.join("host.key").exists() && !state.join("assignment").exists());

    let before = snapshot([&files, &state]);
    let (status, lines, _) = planned_run(&config, None, BUDGETS);
    let unread = "kestrike-owner: run: the mappings: Io(";
    assert!(
        status == 1 && lines.starts_with(unread) && lines.lines().count() == 1,
        "{status}: {lines}"
    );
    assert_eq!(snapshot([&files, &state]), before);
    record(&state, None);
    let unbound = "kestrike-owner: run: the mappings record no volume\n";
    assert_eq!(
        planned_run(&config, None, BUDGETS),
        (1, unbound.to_owned(), 0)
    );

    // The bind: the record names the volume, and no `init` has signed for it yet.
    std::fs::rename(&aside, &mapped).expect("the record put back");
    let before = snapshot([&files, &state]);
    let (status, lines) = ran(&line(&config, "1", "none"));
    let unassigned = format!("{PLACED}{UNSTARTED}Assignment(Length)\n");
    assert_eq!((status, lines), (1, unassigned));
    assert_eq!(snapshot([&files, &state]), before);
    removed([files, state]);
}
