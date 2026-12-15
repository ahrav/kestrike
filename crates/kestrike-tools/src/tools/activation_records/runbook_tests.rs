//! Cases of the runbook reader over the fixture runbook of nine steps and texts changed from it.

use super::{MARK, Opened, field_span, names, read, step_span};

const FIXTURE: &str = include_str!("../../../tests/activation_records/fixtures/RB-activation.md");
const EFFECT_8: &str = "trusted clock\n\n- **Effect:** READ-ONLY\n";
const EFFECT_9: &str = "- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED\n";

/// `changed` is the fixture with the one place of `from` reading `to`.
fn changed(from: &str, to: &str) -> String {
    assert_eq!(FIXTURE.matches(from).count(), 1, "{from:?} stands once");
    FIXTURE.replace(from, to)
}

/// The fixture holds the word in its header row, in two lines of prose and in one Effect item,
/// and the reader marks the one step whose Effect item holds it.
#[test]
fn the_mark_is_read_from_the_one_effect_item_and_the_words_other_places_mark_no_step() {
    assert_eq!(FIXTURE.matches(MARK).count(), 4);
    let runbook = read(FIXTURE).expect("the fixture reads");
    assert_eq!((runbook.revision, runbook.marked), (4, 9));
    let numbers = |steps: &[super::Step<'_>]| steps.iter().map(|step| step.number).collect();
    let (all, ahead): (Vec<u64>, Vec<u64>) = (numbers(&runbook.steps), numbers(runbook.ahead()));
    assert_eq!((all, ahead), ((1..=9).collect(), (1..=8).collect()));
    assert_eq!(runbook.steps[6].title, "A planned request has a bound");
    assert_eq!(runbook.slots, ["escalation_owner", "approver"]);
    assert!(runbook.persons.is_empty(), "{:?}", runbook.persons);

    // Carriage returns ahead of the line feeds and a missing last line feed change no reading.
    let returns = FIXTURE.replace('\n', "\r\n");
    for text in [returns.as_str(), FIXTURE.trim_end()] {
        let other = read(text).expect("the text reads");
        assert_eq!((other.marked, &other.slots), (9, &runbook.slots));
        assert_eq!(other.steps[8].title, "Decide");
    }
    // A line that opens with `#` ends its step, so the reader takes no name behind it.
    let cut = changed(
        "; `{approver}` rechecks",
        ";\n# aside\n`{approver}` rechecks",
    );
    let cut = read(&cut).expect("the cut step reads");
    assert_eq!(cut.slots, ["escalation_owner"]);

    let moved = changed(EFFECT_9, "- **Effect:** IRREVERSIBLE\n")
        .replace(
            EFFECT_8,
            "trusted clock\n\n- **Effect:** TWO-PERSON-REQUIRED\n",
        )
        .replace("(step 9, the", "(step 8, the");
    let runbook = read(&moved).expect("the moved mark reads");
    assert_eq!((runbook.marked, runbook.ahead().len()), (8, 7));
}

#[test]
fn a_step_and_an_item_are_cut_at_the_one_line_that_opens_with_their_name() {
    let step = &FIXTURE[step_span(FIXTURE, "1").expect("step 1 stands once")];
    assert!(step.starts_with("### Step 1: The supervisor retries\n"));
    assert!(step.ends_with("one run.\n\n"), "{step:?}");
    let action = &step[field_span(step, "Action").expect("one Action item")];
    let whole = "confirm that the supervisor reruns an ended incarnation after a backoff\n  \
                 (`Incarnation::next`).\n";
    assert_eq!(action, whole);
    let last = &FIXTURE[step_span(FIXTURE, "9").expect("step 9 stands once")];
    assert!(last.ends_with("the signed record.\n"), "{last:?}");
    assert_eq!(step_span(FIXTURE, "10"), Err(Opened(0)));
    assert_eq!(field_span(step, "Deviation"), Err(Opened(0)));
    // A name that holds a line feed opens no line, though the text holds its bytes in a row.
    let across = "Effect:** READ-ONLY\n- **Precondition";
    assert!(step.contains(&format!("- **{across}:** ")));
    assert_eq!(field_span(step, across), Err(Opened(0)));
    let twice = format!("{FIXTURE}\n### Step 1: again\n");
    assert_eq!(step_span(&twice, "1"), Err(Opened(2)));
    assert_eq!(field_span(FIXTURE, "Action"), Err(Opened(9)));
    assert_eq!(Opened(0).to_string(), "no line opens with it");
    assert_eq!(Opened(2).to_string(), "2 lines open with it");
}

#[test]
fn a_runbook_with_no_marked_step_or_two_or_a_header_of_another_step_gives_no_reading() {
    #[rustfmt::skip]
    let refused = [
        (EFFECT_9, "- **Effect:** IRREVERSIBLE\n", "TWO-PERSON-REQUIRED are []"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** TWO-PERSON-REQUIRED\n", "are [8, 9]"),
        ("(step 9, the", "(step 8, the", "does not read `TWO-PERSON-REQUIRED (step 9`"),
        ("(step 9, the", "(step 90, the", "does not read `TWO-PERSON-REQUIRED (step 9`"),
        (", TWO-PERSON-REQUIRED (step 9, the", " (step 9, the", "does not read"),
        ("| Revision | 4 |\n", "| Revision | 4a |\n", "reads `4a`, no number"),
        ("| Revision | 4 |\n", "", "the header row `Revision`: no line opens with it"),
        ("### Step 3: Every", "### Step 4: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every", "### Step G3: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every", "### Step 03: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every host has its storage", "### Step 3: ", "is no `### Step N: Title`"),
        (EFFECT_8, "trusted clock\n\n", "the Effect item of step 8: no line opens with it"),
        ("`{approver}` rechecks", "`{approver} rechecks", "step 9: a backtick opens no name"),
        ("`{approver}` rechecks", "`{}` rechecks", "step 9: a backtick opens no name"),
        ("`{approver}` rechecks", "`{approver}`, here `approver`, rechecks", "step 9: a name stands both in braces"),
    ];
    for (from, to, reason) in refused {
        let found = read(&changed(from, to)).expect_err(reason);
        assert!(found.contains(reason), "{found}");
    }
}

#[test]
fn a_name_in_braces_is_a_role_slot_and_every_other_backticked_name_is_a_person() {
    let action = "`ada` decides; `{approver}`, here `grace`, signs, and `ada` records it";
    assert_eq!(names(action), Ok((vec!["approver"], vec!["ada", "grace"])));
    assert_eq!(names("two persons decide"), Ok((vec![], vec![])));
    assert!(names("`` decides").is_err());
    let persons = changed("`{escalation_owner}` decides", "`ada` decides")
        .replace("`{approver}` rechecks", "`grace` rechecks");
    let runbook = read(&persons).expect("the runbook of two persons reads");
    assert_eq!(
        (runbook.persons, runbook.slots),
        (vec!["ada", "grace"], vec![])
    );
}
