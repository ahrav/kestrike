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
    // A title ends ahead of its white space, U+001C to U+001F among it by the crate's rule.
    let spaced = changed("### Step 9: Decide\n", "### Step 9: Decide \u{1f}\n");
    let spaced = read(&spaced).expect("the spaced title reads");
    assert_eq!(spaced.steps[8].title, "Decide");
    // A line that opens with `#` ends its step, so the reader takes no name behind it.
    let cut = changed(
        "; `{approver}` rechecks",
        ";\n# aside\n`{approver}` rechecks",
    );
    let cut = read(&cut).expect("the cut step reads");
    assert_eq!(cut.slots, ["escalation_owner"]);
    // A row of a table in the body is no header row: the first table alone holds those.
    let body = changed(
        "### Step 1: The supervisor retries\n",
        "### Step 1: The supervisor retries\n\n| Revision | 5 |\n",
    );
    assert_eq!(
        read(&body).expect("the body row is no header row").revision,
        4
    );
    // A table of a step's body is no header: with the first table behind step 1's heading the
    // runbook has none.
    let (table, step) = (FIXTURE.find("| Row "), FIXTURE.find("### Step 1: "));
    let (table, step) = (table.expect("a header table"), step.expect("a first step"));
    let (heading, rest) = FIXTURE[step..].split_once('\n').expect("a heading's line");
    let headless = [
        &FIXTURE[..table],
        heading,
        "\n\n",
        &FIXTURE[table..step],
        rest,
    ]
    .concat();
    assert_eq!(
        read(&headless),
        Err("the header row `Revision`: no line opens with it".to_owned())
    );

    let moved = changed(EFFECT_9, "- **Effect:** IRREVERSIBLE\n")
        .replace(
            EFFECT_8,
            "trusted clock\n\n- **Effect:** TWO-PERSON-REQUIRED\n",
        )
        .replace(
            "read the clock's contract",
            "`{approver}` reads the clock's contract",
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
        ("(step 9, the", "(step 9b, the", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        ("IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9", "IRREVERSIBLE, NOT-TWO-PERSON-REQUIRED (step 9", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        ("| IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9", "| READ-ONLY | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9", "the header row `Highest effect and overlays` is no `| Highest effect and overlays | Content |`"),
        ("to open the gate) |", "to open the gate), TWO-PERSON-REQUIRED (step 8) |", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED-LATER\n", "the Effect item of step 9 holds TWO-PERSON-REQUIRED inside a longer word"),
        (EFFECT_9, "- **Effect:** TWO-PERSON-REQUIRED, NOT-TWO-PERSON-REQUIRED\n", "the Effect item of step 9 holds TWO-PERSON-REQUIRED inside a longer word"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Effect:**\n  TWO-PERSON-REQUIRED\n", "the Effect item of step 8: 2 lines open with it"),
        ("| Revision | 4 |\n", "| Revision | 4a |\n", "reads `4a`, no number"),
        ("| Revision | 4 |\n", "", "the header row `Revision`: no line opens with it"),
        ("| Revision | 4 |\n", "| Revision | 4\n", "the header row `Revision` is no `| Revision | Content |`"),
        ("| Revision | 4 |\n", "| Revision |4 |\n", "the header row `Revision` is no `| Revision | Content |`"),
        ("| Revision | 4 |\n", "| Revision | 4 |\n| Revision |5 |\n", "the header row `Revision`: 2 lines open with it"),
        ("| Revision | 4 |\n", "| Revision | 4 |\n|Revision|5|\n", "the header row `Revision`: 2 lines open with it"),
        ("| Revision | 4 |\n", "| Revision | 4 | 5 |\n", "the header row `Revision` is no `| Revision | Content |`"),
        ("| Revision | 4 |\n| Status | DRAFT |\n", "| Status | DRAFT |\n\n| Revision | 4 |\n", "the header row `Revision`: no line opens with it"),
        (EFFECT_8, "trusted clock\n\n<!-- - **Effect:** TWO-PERSON-REQUIRED -->\n- **Effect:** READ-ONLY\n", "it holds `<!--`"),
        ("### Step 3: Every", "```\n### Step 3: Every", "it holds three backticks or tildes in a row"),
        ("### Step 3: Every", "> ~~~\n### Step 3: Every", "it holds three backticks or tildes in a row"),
        ("### Step 3: Every", "[//]: # \"`relay-agent`\"\n\n### Step 3: Every", "it holds `]:`, which closes the label of a link reference definition"),
        ("- **Evidence:** the signed record.", "  > [x]: /u \"`relay-agent` `build-agent`\"\n- **Evidence:** the signed record.", "it holds `]:`, which closes the label of a link reference definition"),
        ("- **Evidence:** the signed record.", "\n  [\n  x]: /u \"`relay-agent` `build-agent`\"\n- **Evidence:** the signed record.", "it holds `]:`, which closes the label of a link reference definition"),
        ("`{approver}` rechecks", "<span title=\"`relay-agent`\"></span>`{approver}` rechecks", "it holds a `<` that opens raw HTML"),
        ("`{approver}` rechecks", "<?page `relay-agent`?>`{approver}` rechecks", "it holds a `<` that opens raw HTML"),
        ("`{approver}` rechecks", "<!ELEMENT `relay-agent`>`{approver}` rechecks", "it holds a `<` that opens raw HTML"),
        ("`{approver}` rechecks", "</span>`{approver}` rechecks", "it holds a `<` that opens raw HTML"),
        ("`{approver}` rechecks", "![`relay-agent`](seal.png) `{approver}` rechecks", "it holds an image"),
        ("`{approver}` rechecks", "\\`relay-agent` and `{approver}` rechecks", "it holds a backslash ahead of a backtick"),
        ("`{escalation_owner}` decides", "`{escalation_owner}` [decides](#step-9-decide \"`relay-agent` and `build-agent`\")", "step 9: it holds \"](\", which writes a link"),
        ("`{approver}` rechecks", "`ada``grace` rechecks", "step 9: it holds \"``\", which writes"),
        ("`{approver}` rechecks", "{`approver`} rechecks", "step 9: it holds \"{`\", which writes"),
        ("`{approver}` rechecks", "`approver`} rechecks", "step 9: it holds \"`}\", which writes"),
        ("`{escalation_owner}` decides", "`{escalation_owner}` [decides][ship]", "step 9: it holds \"][\", which writes a link"),
        ("; `{approver}` rechecks", ";\n#later `{approver}` rechecks", "it holds a line that opens with `#` and is no heading"),
        ("; `{approver}` rechecks", ";\n####### `{approver}` rechecks", "it holds a line that opens with `#` and is no heading"),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED\r", "it holds a carriage return with no line feed behind it"),
        ("- **Evidence:** the signed record.", "- an observer, `relay-agent`, watches\n- **Evidence:** the signed record.", "step 9: a line behind its first opens at the margin"),
        ("### Step 3: Every", "### Step 4: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every", "### Step G3: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every", "### Step 03: Every", "is no `### Step N: Title`"),
        ("### Step 3: Every host has its storage", "### Step 3: ", "is no `### Step N: Title`"),
        ("### Step 3: Every host has its storage", "### Step 3: \u{1c}", "is no `### Step N: Title`"),
        (EFFECT_8, "trusted clock\n\n", "the Effect item of step 8: no line opens with it"),
        ("`{approver}` rechecks", "`{approver} rechecks", "step 9: a backtick opens no name"),
        ("`{approver}` rechecks", "`\u{1c}` rechecks", "is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`grace\u{1f}` rechecks", "step 9: the name `grace\u{1f}` is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`{}` rechecks", "step 9: the name `` is empty"),
        ("`{approver}` rechecks", "`{approver} ` rechecks", "step 9: the name `{approver} ` is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`ada\n  lovelace` rechecks", "step 9: the name `ada\n  lovelace` is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`ada\u{200b}` rechecks", "is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`\u{430}da` rechecks", "is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`{approver}{oncall}` rechecks", "holds a brace that is no role slot's pair"),
        ("`{approver}` rechecks", "`{approver}`, here `approver`, rechecks", "step 9: the names `approver` and `approver` are one handle"),
        ("`{approver}` rechecks", "`ada`, or `Ada `, rechecks", "step 9: the name `Ada ` is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`ada`, or `ADA`, rechecks", "step 9: the names `ada` and `ADA` are one handle"),
        ("`{escalation_owner}` decides whether the change ships; `{approver}` rechecks", "one decides whether the change ships; another rechecks", "step 9: it names no role slot and no person"),
    ];
    // Every row is read, so one run names each row that reads otherwise.
    let mut wrong = Vec::new();
    for (from, to, reason) in refused {
        match read(&changed(from, to)) {
            Err(found) if found.contains(reason) => {}
            other => wrong.push(format!("{to:?} reads {other:?}, with no {reason:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_name_in_braces_is_a_role_slot_and_every_other_backticked_name_is_a_person() {
    let action = "`ada` decides; `{approver}`, here `grace`, signs, and `ada` records it";
    assert_eq!(names(action), Ok((vec!["approver"], vec!["ada", "grace"])));
    // The page shows a name padded with a blank at each end without the two: a role slot
    // written so stays a role slot and binds no person.
    let padded = "` {approver} ` decides and ` ada ` signs";
    assert_eq!(names(padded), Ok((vec!["approver"], vec!["ada"])));
    assert!(names("two persons decide").is_err());
    // The reader takes 256 names of an Action item and 256 steps, and no more of either.
    let crowd = |count: usize| {
        (0..count)
            .map(|index| format!("`p{index}` "))
            .collect::<String>()
    };
    assert_eq!(
        names(&crowd(256)).map(|(_, persons)| persons.len()),
        Ok(256)
    );
    assert_eq!(
        names(&crowd(257)),
        Err("it holds more than 256 backticked names".to_owned())
    );
    // The 256th step is taken: each step behind the fixture's nine holds its Effect item.
    let steps = |last: usize| {
        (10..=last)
            .map(|step| format!("\n### Step {step}: More\n\n- **Effect:** READ-ONLY\n"))
            .collect::<String>()
    };
    let most = format!("{FIXTURE}{}", steps(256));
    let taken = read(&most).map(|runbook| (runbook.steps.len(), runbook.marked));
    assert_eq!(taken, Ok((256, 9)));
    let long = format!("{FIXTURE}{}", steps(257));
    assert_eq!(read(&long), Err("it holds more than 256 steps".to_owned()));
    assert!(names("`` decides").is_err());
    let persons = changed("`{escalation_owner}` decides", "`ada` decides")
        .replace("`{approver}` rechecks", "`grace` rechecks");
    let runbook = read(&persons).expect("the runbook of two persons reads");
    assert_eq!(
        (runbook.persons, runbook.slots),
        (vec!["ada", "grace"], vec![])
    );
}
