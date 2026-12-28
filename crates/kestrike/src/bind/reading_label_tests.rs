//! The labels a refused reading of the processes prints: one for each
//! cause of the closed list, in the line `kestrike-bind` prints, in the
//! tool's header and in the bind runbook.
//!
//! The in-use check refuses with `Unverifiable` under the label of the
//! cause its descriptor walk or one of its two ring readings gave. The
//! cases that drive a reading to a cause stand with that reading's own
//! cases and take the printed line from [`printed`], or format the
//! refusal the check returned as the tool does. The cases here hold
//! the list itself: each cause maps to the label the list gives its
//! reading, a cause a reading cannot give maps to that reading's `unread`,
//! and the two documents an operator reads name each label once.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::binder::BindError;
use super::identity::{COVERED, IdentityError, ring_label, walk_label};
use super::walk::{CLOSINGS, ENTRY, Unanswered};

/// The line `kestrike-bind` prints for an in-use check that refuses under
/// `label`.
pub(super) fn printed(label: &'static str) -> String {
    let refusal = BindError::Identity(IdentityError::Unverifiable(label));
    format!("kestrike-bind: {refusal}")
}

/// Each cause with the label of a walk and of a ring pass that gave it.
pub(super) const LABELS: [(Unanswered, &str, &str); 9] = [
    (Unanswered::Moving, "processes-moving", "rings-moving"),
    (Unanswered::Listing, "processes-listing", "rings-listing"),
    (Unanswered::Threads, "processes-threads", "rings-threads"),
    (
        Unanswered::Descriptors,
        "processes-descriptors",
        "rings-unread",
    ),
    (Unanswered::Reads, "processes-unread", "rings-reads"),
    (Unanswered::Passes, "processes-unread", "rings-passes"),
    (
        Unanswered::Capability,
        "processes-capability",
        "rings-unread",
    ),
    (Unanswered::Walker, "processes-walker", "rings-unread"),
    (Unanswered::Unread, "processes-unread", "rings-unread"),
];

/// The closed list: the walk's seven labels, the ring pass's six and the
/// label of a covered entry of `proc`.
const CLOSED: [&str; 14] = [
    "processes-capability",
    "processes-covered",
    "processes-descriptors",
    "processes-listing",
    "processes-moving",
    "processes-threads",
    "processes-unread",
    "processes-walker",
    "rings-listing",
    "rings-moving",
    "rings-passes",
    "rings-reads",
    "rings-threads",
    "rings-unread",
];

/// The row of [`LABELS`] that holds `cause`. The match names every cause,
/// so a cause added to the list fails the build here until this match
/// names its row.
const fn row(cause: Unanswered) -> usize {
    match cause {
        Unanswered::Moving => 0,
        Unanswered::Listing => 1,
        Unanswered::Threads => 2,
        Unanswered::Descriptors => 3,
        Unanswered::Reads => 4,
        Unanswered::Passes => 5,
        Unanswered::Capability => 6,
        Unanswered::Walker => 7,
        Unanswered::Unread => 8,
    }
}

/// Each cause prints the label the closed list gives its reading, in the
/// line the tool prints, and the labels the two readings and a covered
/// entry print are that list and no other label.
#[test]
fn each_cause_of_a_refused_reading_prints_a_label_of_the_closed_list() {
    let line = |label: &str| format!("kestrike-bind: identity: unverifiable what={label}");
    let mut labels = BTreeSet::from([COVERED]);
    for (at, (cause, walk, ring)) in LABELS.into_iter().enumerate() {
        assert_eq!(row(cause), at, "{cause:?} stands in its own row");
        assert_eq!(
            (walk_label(cause), ring_label(cause)),
            (walk, ring),
            "{cause:?}"
        );
        assert_eq!(
            [walk_label(cause), ring_label(cause)].map(printed),
            [line(walk), line(ring)],
            "{cause:?}"
        );
        labels.extend([walk, ring]);
    }
    assert_eq!(labels.into_iter().collect::<Vec<_>>(), CLOSED);
    assert_eq!(printed(COVERED), line("processes-covered"));
}

/// `HEADER` names the `kestrike-bind` help file relative to the repository
/// root.
const HEADER: &str = "crates/kestrike/help/kestrike-bind.md";

/// The text of `path`, a file of the repository named from its root, with
/// each run of whitespace as one space.
fn words(path: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    let text =
        fs::read_to_string(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Step 3 of the bind runbook routes each label by the line the tool
/// prints under it, once, so an operator who reads a refused bind finds
/// its remedy under the words on the terminal. It routes no other line of
/// a process reading: eight lines name a `processes` label and six a
/// `rings` label.
#[test]
fn the_bind_runbook_routes_each_label_of_a_refused_reading_as_the_tool_prints_it() {
    let runbook = words("docs/runbooks/failover/RB-bind-volume.md");
    for label in CLOSED {
        let line = format!("`{}`", printed(label));
        assert_eq!(runbook.matches(&line).count(), 1, "{line}");
    }
    let lines = |reading: &str| {
        let line = format!("unverifiable what={reading}");
        runbook.matches(&line).count()
    };
    assert_eq!(
        (lines("processes"), lines("rings")),
        (8, 6),
        "the runbook routes no label outside the list"
    );
}

/// The tool's header names each label of the list once, in the form the
/// tool prints it in, names no other label of a process reading and names
/// no refusal of a reading in its Debug form.
#[test]
fn the_tool_s_header_names_each_label_of_a_refused_reading_once() {
    let header = words(HEADER);
    for label in CLOSED {
        let named = format!("`{label}`");
        assert_eq!(header.matches(&named).count(), 1, "{named}");
    }
    assert_eq!(
        (
            header.matches("`processes").count(),
            header.matches("`rings").count()
        ),
        (8, 6),
        "the header names no label outside the list"
    );
    assert_eq!(
        header.matches("Identity(Unverifiable(\"processes").count(),
        0,
        "the header names the labels as the tool prints them"
    );
}

/// The tool's header states how long a closing reading can wait, and a
/// check's three readings together, in the figures the walk's constants
/// hold: the windows a reading waits through, the wait behind each pass,
/// and their products in seconds. Each statement stands in the header
/// once, so a constant that moves without the header fails here.
#[test]
fn the_tool_s_header_states_the_closing_windows_and_their_waits_as_the_walk_holds_them() {
    let header = words(HEADER);
    let window = ENTRY.as_millis();
    let reading = (ENTRY * u32::try_from(CLOSINGS).unwrap()).as_secs();
    let check = 3 * reading;
    for stated in [
        format!("one further pass over the process table and the {window} ms behind it"),
        format!(
            "through {CLOSINGS} windows, so it can wait {reading} seconds, with the time of its \
             {CLOSINGS} passes on top"
        ),
        format!("can run more than {check} seconds before it answers"),
    ] {
        assert_eq!(header.matches(&stated).count(), 1, "{stated}");
    }
}
