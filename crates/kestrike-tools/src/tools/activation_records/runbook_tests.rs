//! Cases of the runbook reader over the fixture runbook of nine steps and texts changed from it.

use super::{MARK, Opened, field_span, header_revision, read, slots, step_span};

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

    // Carriage returns ahead of the line feeds and a missing last line feed change no reading.
    let returns = FIXTURE.replace('\n', "\r\n");
    for text in [returns.as_str(), FIXTURE.trim_end()] {
        assert_eq!(read(text).as_ref(), Ok(&runbook));
    }
    // A table behind a step's heading is no header table: with the first table behind step
    // 1's heading the runbook has none, and the heading stands ahead of the header table.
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
    let early = "line 3: a line ahead of the header table that is neither empty nor its head \
                 `| Row | Content |`";
    assert_eq!(read(&headless), Err(early.to_owned()));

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
    // An item ends at the next line that opens with `- **` alone: a line under a bare `-`
    // stays in the item.
    let step = "- **Action:** a\n- b\n- **Evidence:** c\n";
    let action = &step[field_span(step, "Action").expect("one Action item")];
    assert_eq!(action, "a\n- b\n");
}

/// A runbook in the strict form gives no reading where its numbers disagree: these refusals are
/// the reader's own, behind the form's check, and name no line.
#[test]
fn a_runbook_with_no_marked_step_or_two_or_a_header_of_another_step_gives_no_reading() {
    let action = "- **Action:** `{escalation_owner}` decides whether the change ships; `{approver}` \
                  rechecks the\n  evidence of steps 1 to 8 and signs the record only where it holds.\n";
    let split = "| Status | DRAFT |\n\n| Name | Content |\n| --- | --- |\n| Revision | 4 |\n";
    #[rustfmt::skip]
    let refused = [
        (EFFECT_9, "- **Effect:** IRREVERSIBLE\n", "TWO-PERSON-REQUIRED are []"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** TWO-PERSON-REQUIRED\n", "are [8, 9]"),
        ("(step 9, the", "(step 8, the", "does not read `TWO-PERSON-REQUIRED (step 9`"),
        ("(step 9, the", "(step 90, the", "does not read `TWO-PERSON-REQUIRED (step 9`"),
        (", TWO-PERSON-REQUIRED (step 9, the", " (step 9, the", "does not read"),
        ("(step 9, the", "(step 9b, the", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        ("IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9", "IRREVERSIBLE, NOT-TWO-PERSON-REQUIRED (step 9", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        ("to open the gate) |", "to open the gate), TWO-PERSON-REQUIRED (step 8) |", "does not read `TWO-PERSON-REQUIRED (step 9` once"),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED-LATER\n", "the Effect item of step 9 holds TWO-PERSON-REQUIRED inside a longer word"),
        (EFFECT_9, "- **Effect:** TWO-PERSON-REQUIRED, NOT-TWO-PERSON-REQUIRED\n", "the Effect item of step 9 holds TWO-PERSON-REQUIRED inside a longer word"),
        ("| Revision | 4 |\n", "| Revision | 4a |\n", "the header row `Revision` reads `4a`, no number"),
        ("| Revision | 4 |\n", "| Revision | +4 |\n", "the header row `Revision` reads `+4`, no number"),
        ("| Revision | 4 |\n", "", "the header table holds no row `Revision`"),
        ("| Revision | 4 |\n| Status | DRAFT |\n", split, "the header table holds no row `Revision`"),
        ("| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9, the decision to open the gate) |\n", "", "the header table holds no row `Highest effect and overlays`"),
        (EFFECT_8, "trusted clock\n\n", "step 8 holds no Effect item"),
        (action, "", "step 9 holds no Action item"),
        ("`{approver}` rechecks", "`{}` rechecks", "step 9: the name `` is empty"),
        ("`{approver}` rechecks", "`{the approver}` rechecks", "step 9: the name `the approver` is empty, holds a character that is no visible ASCII one"),
        ("`{approver}` rechecks", "`{approver}{oncall}` rechecks", "holds a brace that is no role slot's pair"),
        ("`{approver}` rechecks", "`{approver` rechecks", "holds a brace that is no role slot's pair"),
        ("`{approver}` rechecks", "`approver}` rechecks", "step 9: the name `approver}` is empty, holds a character that is no visible ASCII one or holds a brace that is no role slot's pair"),
        ("`{approver}` rechecks", "`x{approver}` rechecks", "holds a brace that is no role slot's pair"),
        ("`{escalation_owner}` decides whether the change ships; `{approver}` rechecks", "one decides whether the change ships; another rechecks", "step 9: it names no role slot"),
        // The reader takes the Effect item by its exact word, and the form holds an item under
        // the same letters in another case to no rule of an Effect item.
        (EFFECT_9, "- **EFFECT:** IRREVERSIBLE, TWO-PERSON-REQUIRED\n", "step 9 holds no Effect item"),
        (EFFECT_8, "trusted clock\n\n- **effect:** read only\n", "step 8 holds no Effect item"),
        // The reader takes the Action item by its exact word: an item under the same letters
        // in another case is no Action item.
        ("- **Action:** `{escalation_owner}` decides", "- **ACTION:** `{escalation_owner}` decides", "step 9 holds no Action item"),
    ];
    // Every row is read, so one run names each row that reads otherwise.
    let mut wrong = Vec::new();
    for (from, to, reason) in refused {
        match read(&changed(from, to)) {
            Err(found) if found.contains(reason) && !found.starts_with("line ") => {}
            other => wrong.push(format!("{to:?} reads {other:?}, with no {reason:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The reader of the header row takes the lines of a text one at a time and none behind the line that
/// ends the table: the fixture's title, its blank line, the table's nine lines and the blank line
/// under them. A reader that collected the lines of the text would take each line below as well, and
/// hold an entry for it.
#[test]
fn the_header_row_is_read_from_the_lines_through_the_table_s_end_alone() {
    use crate::readiness::LINES_WALKED;
    let text = format!("{FIXTURE}{}", "\n".repeat(1_000));
    let ahead = LINES_WALKED.with(std::cell::Cell::get);
    assert_eq!(header_revision(&text), Ok(4));
    assert_eq!(LINES_WALKED.with(std::cell::Cell::get) - ahead, 12);
}

/// The page ends a table ahead of a row of more than 65,535 cells, and behind rows that leave more
/// than 524,288 of its cells empty. A numbered row behind either end is an example and no revision,
/// and one behind a table at the limit is a row of it.
#[test]
fn a_header_table_ends_at_the_page_s_limits_of_cells_and_of_empty_cells() {
    let behind = |rows: String| {
        let table = "# A runbook\n\n| Row | Content |\n| --- | --- |\n";
        header_revision(&format!("{table}{rows}| Revision | 43 |\n"))
    };
    let lost = Err("the header table holds no row `Revision`".to_owned());
    let wide = |cells: usize| format!("{}|\n", "|a".repeat(cells));
    assert_eq!(behind(wide(65_535)), Ok(43));
    assert_eq!(behind(wide(65_536)), lost);
    // A row of one cell leaves one of the table's two columns empty.
    assert_eq!(behind("a\n".repeat(524_288)), Ok(43));
    assert_eq!(behind("a\n".repeat(524_289)), lost);
}

/// A mark of a figure above the header table is a line that the page does not show, and
/// `readiness check` reads the table below it, so the row is read there as well, below two blank
/// lines too. A reader that takes the mark's line for the table's first one finds no row. A
/// comment that is no mark stays a line of the text, and so does a mark that a blank line parts
/// from the table, which covers no block: a reader that passes every comment reads a row there.
#[test]
fn a_mark_of_a_figure_above_the_header_table_hides_no_revision() {
    let under = |above: &str| {
        let table = "| Row | Content |\n| --- | --- |\n| Revision | 43 |\n";
        header_revision(&format!("# A runbook\n\n{above}{table}"))
    };
    let lost = Err("the header table holds no row `Revision`".to_owned());
    assert_eq!(under("<!-- figures: bound -->\n"), Ok(43));
    assert_eq!(under("\n<!-- figures: bound -->\n"), Ok(43));
    assert_eq!(under("<!-- figure: bound -->\n"), lost);
    assert_eq!(under("<!-- note -->\n"), lost);
    assert_eq!(under("<!-- figures: bound -->\n\n"), lost);
}

#[test]
fn a_name_in_braces_is_a_role_slot_and_every_other_backticked_span_is_text() {
    let action = "`ada` decides; `{approver}`, here `grace`, signs, and `ada` records it";
    assert_eq!(slots(&[action]), Ok(vec!["approver"]));
    // The slots of an item's lines stand in the order of their first appearance.
    let lines = [
        "`{approver}` decides",
        "and `{oncall}` or `{approver}` signs",
    ];
    assert_eq!(slots(&lines), Ok(vec!["approver", "oncall"]));
    assert_eq!(
        slots(&["two persons decide"]),
        Err("it names no role slot".to_owned())
    );
    let both = Ok(vec!["escalation_owner", "approver"]);
    for words in [
        "by `Resume` or `Hold`,",
        "by a command that reads `TBD - BLOCKS EXECUTION`,",
        "as `ada`, `ADA` or `ada lovelace` would,",
    ] {
        let text = changed(
            "`{approver}` rechecks",
            &format!("`{{approver}}` {words} rechecks"),
        );
        assert_eq!(read(&text).map(|runbook| runbook.slots), both, "{words}");
    }
    let spellings = slots(&["`{approver}` decides and `{Approver}` signs"]);
    let one = "the role slots `approver` and `Approver` are one handle in two spellings";
    assert_eq!(spellings, Err(one.to_owned()));
    let crowd = |count: usize| {
        (0..count)
            .map(|index| format!("`{{p{index}}}` "))
            .collect::<String>()
    };
    assert_eq!(slots(&[&crowd(256)]).map(|slots| slots.len()), Ok(256));
    assert_eq!(
        slots(&[&crowd(257)]),
        Err("it holds more than 256 code spans".to_owned())
    );
    // The bound counts each code span of the marked step's Action item over all its lines,
    // other code and a role slot written again alike: the fixture's two role slots read with
    // 254 spans more on a further line, and one span more is refused.
    let spans = |count: usize, span: &str| {
        let line = format!(
            "only where it holds,\n  {}as read.",
            format!("`{span}` ").repeat(count)
        );
        let text = changed("only where it holds.", &line);
        read(&text).map(|runbook| runbook.slots.len())
    };
    let over = "the Action item of step 9: it holds more than 256 code spans";
    assert_eq!(spans(254, "cmd"), Ok(2));
    assert_eq!(spans(255, "cmd"), Err(over.to_owned()));
    assert_eq!(spans(255, "{approver}"), Err(over.to_owned()));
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
    // The form's check comes first: a line outside the form behind the 257th step is refused.
    let late = format!("{long}- **Evidence:** a ~ b\n");
    assert_eq!(
        read(&late),
        Err("line 1073: the mark `~` outside a code span".to_owned())
    );
    // A role slot is a code span of the marked step's Action item, and of no other item.
    let beside = changed(
        "steps 1 to 8 hold with evidence.",
        "steps 1 to 8 hold with evidence,\n  as `{witness}` saw.",
    )
    .replace(
        "- **Evidence:** the signed record.",
        "- **Evidence:** the signed record, which `{keeper}` holds\n  and `{auditor}` reads.",
    );
    assert_eq!(read(&beside), read(FIXTURE));
    let unbound = changed("`{escalation_owner}` decides", "`ada` decides")
        .replace("`{approver}` rechecks", "`grace` rechecks");
    assert_eq!(
        read(&unbound),
        Err("the Action item of step 9: it names no role slot".to_owned())
    );
}

const BRACKET: &str = "a `[` or a `]` that is no part of an inline link `[text](destination)`";
const ITEMLESS: &str = "a line at the margin of a step that is no item line";
const UNOWNED: &str = "a list marker at the margin that opens no item line";
const EFFECT_FORM: &str = "an Effect item that holds other than capitals, digits, `-`, `,`";

/// `refuses` holds each row to a refusal: the fixture with the one place of the first text
/// reading the second is refused by the row's line and by the words that name its construct.
/// Every row is read, so one run names each row that reads otherwise.
fn refuses(rows: &[(&str, &str, usize, &str)]) {
    let mut wrong = Vec::new();
    for (from, to, line, construct) in rows {
        let lead = format!("line {line}: {construct}");
        match read(&changed(from, to)) {
            Err(found) if found.starts_with(&lead) => {}
            other => wrong.push(format!("{to:?} reads {other:?}, with no {lead:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The form's check runs over the whole text ahead of any reading: a line behind the marked
/// step that leaves the form by a mark, by an inline row or by an item's indent is refused by
/// its line, alone and beside a header row that gives no reading, and the same text in the
/// form is refused by that row.
#[test]
fn a_line_outside_the_form_behind_the_marked_step_is_refused_ahead_of_any_reading() {
    let unnumbered = |evidence: &str| {
        let after = "\n### Step 10: After\n\n- **Effect:** READ-ONLY\n- **Evidence:** ";
        let late = format!("{FIXTURE}{after}{evidence}\n");
        let beside = late.replace("| Revision | 4 |", "| Revision | 4a |");
        (read(&late).err(), read(&beside).err())
    };
    for (evidence, refusal) in [
        ("a ~ b", "line 85: the mark `~` outside a code span"),
        ("a_b", "line 85: `_` outside a code span"),
        (
            "a\n   b",
            "line 86: a further line at an indent of 3, where the text above it stands at 2",
        ),
    ] {
        let refusal = Some(refusal.to_owned());
        assert_eq!(unnumbered(evidence), (refusal.clone(), refusal));
    }
    let row = "the header row `Revision` reads `4a`, no number";
    assert_eq!(unnumbered("a b"), (None, Some(row.to_owned())));
}

/// The page drops a row's second cell under a head of one column, so the header table's head
/// and its delimiter line are read, and no row stands without them.
#[test]
fn a_header_table_without_its_two_column_head_is_refused() {
    let head = "| Row | Content |\n| --- | --- |\n";
    let headless = "a header table whose head is no `| Row | Content |`";
    refuses(&[
        (head, "| Row |\n| --- |\n", 3, headless),
        (head, "| Name | Content |\n| --- | --- |\n", 3, headless),
        (head, "| Row | Text |\n| --- | --- |\n", 3, headless),
        (head, "", 3, headless),
        (
            head,
            "| Row | Content |\n| --- | text |\n",
            4,
            "a table's head with no delimiter line",
        ),
        (
            head,
            "| Row | Content |\n",
            4,
            "a table's head with no delimiter line",
        ),
        (
            head,
            "| Row | Content |\n| :-- | --- |\n",
            4,
            "a table's head with no delimiter line",
        ),
        (
            head,
            "| Row | Content |\n\n",
            4,
            "a table's head with no delimiter line",
        ),
    ]);
    // The text's end closes a table as an empty line does, and the empty text is refused at line 1.
    let bare = "line 3: a table's head with no delimiter line of `---` cells behind it";
    assert_eq!(
        read("# A runbook\n\n| Row | Content |\n"),
        Err(bare.to_owned())
    );
    let empty = "line 1: a first line that is no `# ` and the runbook's title";
    assert_eq!(read(""), Err(empty.to_owned()));
}

/// A page reads a line of text behind a table's row as a row of it, whether the line opens with
/// `|` or not, and ends the table at an empty line or where another block starts. The form takes
/// the empty line alone, so no second revision stands on a line behind the header table.
#[test]
fn a_line_behind_the_header_table_that_is_not_blank_is_refused() {
    let last = "| Evidence | The record of steps 1 to 9. |\n";
    let behind = "a line behind a table that is neither empty nor a line of it";
    refuses(&[
        (last, &format!("{last}Revision | 5 |\n"), 12, behind),
        (last, &format!("{last}Revision 5\n"), 12, behind),
        (last, &format!("{last}### Step 1: Early\n"), 12, behind),
        (
            "to 9. |\n\nSteps 1 to 8",
            "to 9. |\nSteps 1 to 8",
            12,
            behind,
        ),
    ]);
}

/// A character reference writes a brace, a hyphen or a digit that the raw line does not hold.
/// Outside a code span its `&` is refused, and an Effect item holds none of its characters.
#[test]
fn a_character_reference_is_refused() {
    refuses(&[
        (
            "`{approver}` rechecks",
            "`{approver}` and &#123;oncall&#125; recheck",
            78,
            "the mark `&`",
        ),
        (
            EFFECT_9,
            "- **Effect:** IRREVERSIBLE, TWO-PERSON&#45;REQUIRED\n",
            76,
            EFFECT_FORM,
        ),
        (
            "| Revision | 4 |",
            "| Revision | &#52; |",
            6,
            "the mark `&`",
        ),
    ]);
}

/// The page shows the word of a marked-up Effect item or header row, and the reader would not
/// count it: the texts the reader reads hold no markup, and an Effect item is one line.
#[test]
fn markup_in_an_effect_item_or_a_read_header_row_is_refused() {
    let row = "markup in a header row the reader reads";
    let repeat = "IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9";
    #[rustfmt::skip]
    refuses(&[
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, **TWO-PERSON-REQUIRED**\n", 76, EFFECT_FORM),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, `TWO-PERSON-REQUIRED`\n", 76, EFFECT_FORM),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, [TWO-PERSON-REQUIRED](README.md)\n", 76, EFFECT_FORM),
        (EFFECT_9, "- **Effect:** irreversible, TWO-PERSON-REQUIRED\n", 76, EFFECT_FORM),
        (EFFECT_8, "trusted clock\n\n- **Effect:** TWO-PERSON-**REQUIRED**\n", 68, EFFECT_FORM),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE,  TWO-PERSON-REQUIRED\n", 76, "two blanks in a row outside a code span"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Target  proof:** one run\n", 69, "two blanks in a row outside a code span"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n  TWO-PERSON-REQUIRED\n", 69, "a further line of an Effect item"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n\n  TWO-PERSON-REQUIRED\n", 70, "a further line of an Effect item"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Effect:** TWO-PERSON-REQUIRED\n", 69, "a label a second time in its step, `Effect`"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Ef**fe**ct:** TWO-PERSON-REQUIRED\n", 69, UNOWNED),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Effect :** TWO-PERSON-REQUIRED\n", 69, UNOWNED),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- ** Effect:** TWO-PERSON-REQUIRED\n", 69, UNOWNED),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **2 Effect:** TWO-PERSON-REQUIRED\n", 69, UNOWNED),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **Target_proof:** one run\n", 69, UNOWNED),
        (EFFECT_8, "trusted clock\n\n- **Effect:**  READ-ONLY\n", 68, UNOWNED),
        ("- **Evidence:** the reading.", "- **Evidence:** the reading.\n- **Action:** read it again.", 73, "a label a second time in its step, `Action`"),
        ("- **Evidence:** the signed record.", "- **Evidence:** the signed record.\n- **Evidence:** a second record.", 81, "a label a second time in its step, `Evidence`"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n- **EFFECT:** TWO-PERSON-REQUIRED\n", 69, "a label a second time in its step, `EFFECT`"),
        ("- **Evidence:** the signed record.", "- **ACTION:** `{observer}` signs.\n- **Evidence:** the signed record.", 80, "a label a second time in its step, `ACTION`"),
        ("| Revision | 4 |", "| Revision | **4** |", 6, row),
        (repeat, "IRREVERSIBLE, **TWO-PERSON-REQUIRED** (step 9", 9, row),
        (repeat, "IRREVERSIBLE, `TWO-PERSON-REQUIRED` (step 9", 9, row),
        (repeat, "IRREVERSIBLE, [TWO-PERSON-REQUIRED](README.md) (step 9", 9, row),
        ("### Step 9: Decide\n", "### Step 9: **Decide**\n", 74, "markup in a heading"),
    ]);
    // A label that differs from another of its step by more than a letter's case stands.
    let other = "trusted clock\n\n- **Effect:** READ-ONLY\n- **Effects:** none\n";
    assert_eq!(read(&changed(EFFECT_8, other)), read(FIXTURE));
    // A label of letters, a digit, a blank and a `-` stands.
    let worded = "trusted clock\n\n- **Effect:** READ-ONLY\n- **Target proof-2:** one run\n";
    assert_eq!(read(&changed(EFFECT_8, worded)), read(FIXTURE));
}

/// A link's title is no text of the page, so a link is `[text](destination)` and nothing more.
#[test]
fn a_link_with_a_title_is_refused() {
    let transport = "the change ships a request transport.";
    #[rustfmt::skip]
    refuses(&[
        (transport, "the change ships a [request transport](README.md \"TWO-PERSON-REQUIRED\").", 62, BRACKET),
        (transport, "the change ships a [request transport](README.md 'TWO-PERSON-REQUIRED').", 62, BRACKET),
        (transport, "the change ships a [request transport](README.md (TWO-PERSON-REQUIRED)).", 62, BRACKET),
        ("`{escalation_owner}` decides", "`{escalation_owner}` [decides](#step-9-decide \"`relay-agent`\")", 78, BRACKET),
    ]);
    let linked = changed(
        transport,
        "the change ships a [request transport](README.md#parameters).",
    );
    assert_eq!(read(&linked), read(FIXTURE));
}

/// A bullet indented by one blank is a sibling of the items on a page, and a line of text at
/// the margin goes on with the item's paragraph as a lazy line or, behind an empty line, stands
/// outside the items: the form takes neither as a line of the item above it.
#[test]
fn a_step_line_at_an_indent_of_one_blank_or_at_the_margin_is_refused() {
    let last = "- **Evidence:** the signed record.";
    #[rustfmt::skip]
    refuses(&[
        (last, " - an observer, `relay-agent`, watches\n- **Evidence:** the signed record.", 80, "a list marker at an indent of 1, where no open item's text stands"),
        (EFFECT_8, "trusted clock\n\n- **Effect:** READ-ONLY\n\nTWO-PERSON-REQUIRED\n", 70, ITEMLESS),
        (last, "an observer, `relay-agent`, watches\n- **Evidence:** the signed record.", 80, ITEMLESS),
        ("\n  evidence of steps 1 to 8", "\n evidence of steps 1 to 8", 79, "a further line at an indent of 1, where the text above it stands at 2"),
        ("\n  (`Incarnation::next`).", "\n   (`Incarnation::next`).", 21, "a further line at an indent of 3, where the text above it stands at 2"),
        ("### Step 9: Decide\n\n", "### Step 9: Decide\n\n  a line ahead of the items\n", 76, "a line of a step ahead of its first item"),
    ]);
}

/// A line feed, a carriage return ahead of one and a carriage return alone each end a line, in
/// the reader's own split: the three texts give one reading, and a refusal counts the same line.
#[test]
fn crlf_and_lone_cr_line_ends_read_as_line_feeds() {
    let plain = read(FIXTURE).expect("the fixture reads");
    // An empty line inside the marked step's Action item, ahead of a paragraph of the item.
    let spaced = changed(
        "ships; `{approver}` rechecks",
        "ships;\n\n  `{approver}` rechecks",
    );
    let marked = changed("`{approver}` rechecks", "`{approver}` <rechecks");
    for end in ["\r\n", "\r"] {
        let text = FIXTURE.replace('\n', end);
        assert_eq!(read(&text).as_ref(), Ok(&plain), "{end:?}");
        assert_eq!(read(text.trim_end()).as_ref(), Ok(&plain), "{end:?}");
        let (spaced, marked) = (spaced.replace('\n', end), marked.replace('\n', end));
        assert_eq!(read(&spaced).as_ref(), Ok(&plain), "{end:?}");
        let refusal = read(&marked);
        assert_eq!(
            refusal,
            Err("line 78: the mark `<` outside a code span".to_owned()),
            "{end:?}"
        );
    }
    // The three line ends in one text, each ending one line in three, in an order in which no
    // two of them read as one line end around an empty line.
    let mixed = |text: &str| -> String {
        let ends = ["\r", "\r\n", "\n"].into_iter().cycle();
        text.lines().zip(ends).flat_map(<[&str; 2]>::from).collect()
    };
    assert_eq!(read(&mixed(FIXTURE)).as_ref(), Ok(&plain));
    let refusal = mixed(&marked);
    assert_eq!(
        read(&refusal),
        Err("line 78: the mark `<` outside a code span".to_owned())
    );
}

/// A `<` or a `>` outside a code span is refused by a line that names it, and a line of raw
/// HTML at a step's margin is no item line.
#[test]
fn an_angle_bracket_is_refused_and_the_line_names_it() {
    refuses(&[
        (
            "`{approver}` rechecks",
            "<1@x.io> `{approver}` rechecks",
            78,
            "the mark `<`",
        ),
        (
            "trusted clock\n\n",
            "trusted clock\n\n<!-- hidden -->\n",
            68,
            ITEMLESS,
        ),
        (
            "Effect item is not marked.",
            "> Effect item is not marked.",
            14,
            "the mark `>`",
        ),
    ]);
    // Inside a code span each mark is text, which a page shows as it stands.
    for span in [
        "(`Vec<u8>`)",
        "(`a -> b`)",
        "(`~/records`)",
        "(`Incarnation&colon;&colon;next`)",
        "(`a | b`)",
    ] {
        let text = changed("(`Incarnation::next`)", span);
        assert_eq!(read(&text), read(FIXTURE), "{span}");
    }
}

/// A bracket that closes a label, of a link reference definition or of a reference link, is no
/// part of an inline link, wherever the label opens.
#[test]
fn a_bracket_that_writes_no_inline_link_is_refused() {
    let last = "- **Evidence:** the signed record.";
    let lead = "Effect item is not marked.";
    #[rustfmt::skip]
    refuses(&[
        (lead, "Effect item is not marked.\n[x]: /u", 15, BRACKET),
        (last, "  [x]: /u 'y'\n- **Evidence:** the signed record.", 80, BRACKET),
        (last, "  [the\n  record]: /u\n- **Evidence:** the signed record.", 81, BRACKET),
    ]);
}

/// A page shows a heading behind up to three blanks, behind a tab, at another level, under a
/// list marker and over an underline, and drops closing hashes: each is a step the reader
/// would not count, or a title it would read otherwise.
#[test]
fn an_indented_or_tabbed_or_other_heading_is_refused() {
    let (step, last) = ("### Step 9: Decide", "- **Evidence:** the signed record.");
    let other =
        "a line that opens with `#` and is neither line 1 nor `### Step 9: Title` at column 1";
    let text = "a heading whose text opens with a blank or holds a `#`";
    #[rustfmt::skip]
    refuses(&[
        (step, " ### Step 9: Decide", 74, other),
        (step, "###\tStep 9: Decide", 74, "a tab"),
        (step, "## Step 9: Decide", 74, other),
        (step, "#### Step 9: Decide", 74, other),
        (step, "###  Step 9: Decide", 74, other),
        (step, "### Step 09: Decide", 74, other),
        (step, "### Step 10: Decide", 74, other),
        (step, "### Step 8: Decide", 74, other),
        ("### Step 1: The supervisor", "### Step 2: The supervisor", 16, "a line that opens with `#` and is neither line 1 nor `### Step 1: Title` at column 1"),
        (step, "### Step 9: Decide ###", 74, text),
        ("# RB-activation: a fixture", "# RB-activation:\ta fixture", 1, "a tab"),
        ("# RB-activation: a fixture", "# RB-activation: a fixtur\u{e9}", 1, "a byte outside printable ASCII"),
        ("nine steps\n", "nine steps \n", 1, "a blank at the line's end"),
        (step, "### Step 9:  Decide", 74, text),
        (step, "Step 9: Decide\n---", 74, ITEMLESS),
        ("Effect item is not marked.\n", "Effect item is not marked.\n===\n", 15, "a line of `-`, `=`, `*` or `_` alone"),
        ("# RB-activation: a fixture runbook of nine steps\n", "RB-activation\n===\n", 1, "a first line that is no `# ` and the runbook's title"),
        ("# RB-activation: a fixture", " # RB-activation: a fixture", 1, "a first line that is no `# ` and the runbook's title"),
        ("# RB-activation: a fixture", "#  RB-activation: a fixture", 1, text),
        ("# RB-activation: a fixture", "# RB-activation: a fixture #", 1, text),
        ("# RB-activation: a fixture", "# **RB-activation**: a fixture", 1, "markup in a heading"),
        ("Effect item is not marked.\n", "Effect item is not marked.\n\n## Step 1: Early\n", 16, "a line that opens with `#` and is neither line 1 nor `### Step 1: Title` at column 1"),
        (last, "  - ### Step 10: More\n- **Evidence:** the signed record.", 80, "a heading or a second list marker behind a list marker"),
        (last, "  ### Step 10: More\n- **Evidence:** the signed record.", 80, "a line that opens with `#` and is neither line 1 nor `### Step 10: Title` at column 1"),
    ]);
}

/// A page shows an item under `*`, `+`, `N.` or `N)` as it shows one under `-`, so a second
/// Effect or Action item under such a marker is refused at the margin, and under `*`, `+` or
/// `N)` nested too. A nested `N.` that counts on from 1 reads, as text of the item above it.
#[test]
fn a_list_item_under_a_star_a_plus_or_a_number_is_refused() {
    let last = "- **Evidence:** the signed record.";
    let (starred, closed) = ("the list marker `+` or `*`", "the list marker `N)`");
    let behind = |line: &str| format!("{line}\n{last}");
    let count = "a numbered item that does not count on from 1 in its list";
    #[rustfmt::skip]
    refuses(&[
        (last, &behind("* **Action:** `relay-agent` signs"), 80, starred),
        (last, &behind("+ **Effect:** TWO-PERSON-REQUIRED"), 80, starred),
        (last, &behind("1. **Effect:** TWO-PERSON-REQUIRED"), 80, UNOWNED),
        (last, &behind("1) **Effect:** TWO-PERSON-REQUIRED"), 80, closed),
        (last, &behind("- an observer signs"), 80, UNOWNED),
        (last, &behind("  * `relay-agent` signs"), 80, starred),
        (last, &behind("  + `relay-agent` signs"), 80, starred),
        (last, &behind("  1) `relay-agent` signs"), 80, closed),
        (last, &behind("  2. `relay-agent` signs"), 80, count),
        (last, &behind("  1. a reading\n  3. a proof"), 81, count),
        (last, &behind("  1. a reading\n  1. a proof"), 81, count),
        (last, &behind("  1. a reading\n  - a part\n  2. a proof"), 82, count),
        (last, &behind("  1. a reading\n     - a part\n  3. a proof"), 82, count),
        (last, &behind("  01. `relay-agent` signs"), 80, "a list number with a leading zero"),
        (last, &behind("  1234567890. `relay-agent` signs"), 80, "a list number with a leading zero or more than nine digits"),
        (last, &behind("  -  `relay-agent` signs"), 80, "a list marker with other than one blank and its text behind it"),
        (last, &behind("  1."), 80, "a list marker with other than one blank and its text behind it"),
        (last, &behind("  - - `relay-agent` signs"), 80, "a heading or a second list marker behind a list marker"),
        ("Effect item is not marked.", "Effect item is not marked.\n- a list", 15, UNOWNED),
        ("Effect item is not marked.", "Effect item is not marked.\n1. a list", 15, UNOWNED),
    ]);
    // The count goes on behind an item nested in the item ahead.
    let counted = changed(last, &behind("  1. a reading\n     - a part\n  2. a proof"));
    assert_eq!(read(&counted), read(FIXTURE));
}

/// A role slot is a name in braces inside a code span, and a brace stands nowhere else.
#[test]
fn a_brace_outside_a_code_span_is_refused() {
    #[rustfmt::skip]
    refuses(&[
        ("`{approver}` rechecks", "{approver} rechecks", 78, "`{` outside a code span"),
        ("`{approver}` rechecks", "approver} rechecks", 78, "`}` outside a code span"),
        ("an owner process. The decision", "{an owner process}. The decision", 69, "`{` outside a code span"),
        ("| Status | DRAFT |", "| Status | {draft} |", 7, "`{` outside a code span"),
    ]);
}

/// A table stands ahead of the first step alone, so a row behind a step's heading, a table
/// behind the last step and a `|` outside a code span in a paragraph are each refused.
#[test]
fn a_pipe_outside_a_table_ahead_of_the_first_step_is_refused() {
    let first = "### Step 1: The supervisor retries\n";
    let last = "- **Evidence:** the signed record.";
    let outside = "a `|` outside a table ahead of the first step";
    #[rustfmt::skip]
    refuses(&[
        (first, "### Step 1: The supervisor retries\n\n| Revision | 5 |\n", 18, outside),
        (last, "- **Evidence:** the signed record.\n\n| Row | Content |\n| --- | --- |\n| Revision | 5 |", 82, outside),
        ("Effect item is not marked.", "Effect item | is not marked.", 14, outside),
    ]);
}

/// `~` strikes a name through on a page and fences a block, so it is refused outside a code
/// span, and a line of it at a step's margin is no item line.
#[test]
fn a_tilde_is_refused_outside_a_code_span() {
    #[rustfmt::skip]
    refuses(&[
        ("`{approver}` rechecks", "~~`{approver}`~~ rechecks", 78, "the mark `~`"),
        ("| Status | DRAFT |", "| Status | ~~DRAFT~~ |", 7, "the mark `~`"),
        ("### Step 9: Decide", "### Step 9: ~~Decide~~", 74, "the mark `~`"),
        (EFFECT_9, "- **Effect:** IRREVERSIBLE, ~~TWO-PERSON-REQUIRED~~\n", 76, EFFECT_FORM),
        ("trusted clock\n\n", "trusted clock\n\n~~~\n", 68, ITEMLESS),
        ("# RB-activation: a fixture", "# RB-activation: ~a~ fixture", 1, "the mark `~`"),
    ]);
}

/// `$` and `%` are text of a code span and nowhere else. A `"` is text wherever the line's own
/// rule takes it, so in no Effect item, and stands in no link's destination, which holds no
/// title.
#[test]
fn a_dollar_and_a_percent_stand_in_a_code_span_alone_and_a_quote_in_no_destination() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let source = "the policy's source and one run.";
    let quoted = changed(
        source,
        "the policy's source, `stat -c '%F %u' -- \"$dir/$name\"`, under \"What is left\".",
    );
    assert_eq!(read(&quoted).as_ref(), Ok(&plain));
    #[rustfmt::skip]
    refuses(&[
        (source, "the policy's source, $HOME and one run.", 22, "`$` outside a code span"),
        (source, "the policy's source and 100% of one run.", 22, "`%` outside a code span"),
        (source, "the policy's [source](README.md \"What is left\") and one run.", 22, BRACKET),
        (source, "the policy's [source](README.md\") and one run.", 22, BRACKET),
    ]);
}

/// A table ahead of the first step reads where each of its lines holds its head's count of
/// cells, with an empty line ahead of it and behind it: a page drops the cells a row holds
/// beyond its head.
#[test]
fn a_table_ahead_of_the_first_step_holds_its_heads_count_of_cells_in_each_line() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let lead = "Effect item is not marked.\n";
    let second =
        |rows: &str| format!("{lead}\n| What | Step | Line |\n| --- | --- | --- |\n{rows}");
    let read_with = changed(
        lead,
        &second("| a read | Step 7 | 61 |\n| a proof | Step 9 | 78 |\n"),
    );
    assert_eq!(read(&read_with).as_ref(), Ok(&plain));
    let unspaced = format!("{lead}| What | Step |\n| --- | --- |\n| a read | Step 7 |\n");
    let cells = |found: usize, head: usize| {
        format!("a table line of another count of cells than its head's: {found} for {head}")
    };
    #[rustfmt::skip]
    refuses(&[
        ("| Revision | 4 |", "| Revision | 4 | 5 |", 6, &cells(3, 2)),
        ("| Revision | 4 |", "| Revision |", 6, &cells(1, 2)),
        ("| Revision | 4 |", "| Revision | 4 | TWO-PERSON-REQUIRED (step 8) |", 6, &cells(3, 2)),
        ("| Revision | 4 |", "|Revision|4|", 6, "a table line that is no `| cell | cell |`"),
        ("| Revision | 4 |", "|Revision | 4 |", 6, "a table line that is no `| cell | cell |`"),
        ("| Revision | 4 |", "| Revision | 4", 6, "a table line that is no `| cell | cell |`"),
        ("| Revision | 4 |", "| Revision |  4 |", 6, "a table line that is no `| cell | cell |`"),
        ("| Revision | 4 |", "| Revision | 4 |\n| Revision | 5 |", 7, "a header row's name a second time, `Revision`"),
        (lead, &second("| a read | Step 7 | 61 | 62 |\n"), 18, &cells(4, 3)),
        (lead, &second("| a read | Step 7 |\n"), 18, &cells(2, 3)),
        (lead, &unspaced, 15, "a table with no empty line ahead of it"),
        ("nine steps\n\n| Row", "nine steps\n| Row", 2, "a table with no empty line ahead of it"),
        (lead, &format!("{lead}\n| Row | Content |\n| --- | --- |\n| Revision | 5 |\n"), 16, "a later table under the head `| Row | Content |`"),
        ("| Status | DRAFT |", "| **Revision** | 5 |", 7, "markup in a header row's name"),
        ("| Status | DRAFT |", "| `Revision` | 5 |", 7, "markup in a header row's name"),
        ("| Status | DRAFT |", "| :status: | DRAFT |", 7, CODED),
        ("| Status | DRAFT |", "| **Status** | DRAFT |", 7, "markup in a header row's name"),
        ("| Status | DRAFT |", "| Highest **effect** and overlays | none |", 7, "markup in a header row's name"),
        ("| Status | DRAFT |", "| Status | DRAFT |\n| Status | FINAL |", 8, "a header row's name a second time, `Status`"),
        ("| Revision | 4 |", "| Revision | 4 |\n| revision | 5 |", 7, "a header row's name a second time, `revision`"),
        ("| Evidence | The record", "| Highest effect and overlays | none |\n| Evidence | The record", 11, "a header row's name a second time, `Highest effect and overlays`"),
        ("| Status | DRAFT |", "| Status | [open |", 7, BRACKET),
        ("| Status | DRAFT |", "| Status |  |", 7, "a table line that is no `| cell | cell |`"),
        ("| Status | DRAFT |", "| Highest  effect and overlays | none |", 7, "two blanks in a row outside a code span"),
        (lead, &second("| a read | {x} | 61 |\n"), 18, "`{` outside a code span"),
        (lead, &second("| a read | `x|y` | 61 |\n"), 18, "a table line that is no `| cell | cell |`"),
        (lead, &format!("{lead}\n| **Row** | **Content** |\n| --- | --- |\n| Revision | 5 |\n"), 16, "markup in a table's head"),
        (lead, &format!("{lead}\n| `Row` | `Content` |\n| --- | --- |\n| Revision | 5 |\n"), 16, "markup in a table's head"),
        (lead, &format!("{lead}\n| Row | **Content** |\n| --- | --- |\n| Revision | 5 |\n"), 16, "markup in a table's head"),
        (lead, &format!("{lead}\n| R[ow](README.md) | Con[tent](README.md) |\n| --- | --- |\n| Revision | 5 |\n"), 16, "markup in a table's head"),
        (lead, &format!("{lead}\n| What | Step |\n| --- | :-- |\n| a read | Step 7 |\n"), 17, "a table's head with no delimiter line"),
        ("| Row | Content |\n| --- | --- |\n", "| Row | Content |\n| --- |\n", 4, &cells(1, 2)),
    ]);
    // The table extension's reference renderer opens no table of more than 65535 columns, so
    // a head of that count reads and a head of one cell more is refused.
    let wide = |columns: usize| {
        let line = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(columns));
        let table = [line("a"), line("---"), line("b")].concat();
        read(&changed(lead, &format!("{lead}\n{table}"))).map(|runbook| runbook.marked)
    };
    assert_eq!(wide(65_535), Ok(9));
    let wider = "line 16: a table's head of more than 65535 cells";
    assert_eq!(wide(65_536), Err(wider.to_owned()));
}

/// A link's text may run over a line end of its paragraph, as a page joins a paragraph's
/// lines; its destination is one word of one line, and a paragraph's end closes no link.
#[test]
fn a_links_text_runs_over_a_line_end_of_its_paragraph_and_its_destination_does_not() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let action = " after a backoff\n  (`Incarnation::next`).";
    let wrapped = changed(
        action,
        " after a backoff ([the\n  guide](README.md#a-part)).",
    );
    assert_eq!(read(&wrapped).as_ref(), Ok(&plain));
    let open = "a link's text that its paragraph does not close";
    #[rustfmt::skip]
    refuses(&[
        (action, " after a backoff ([the guide](README.md\n  #a-part)).", 20, BRACKET),
        (action, " after a backoff ([the guide]\n  (README.md#a-part)).", 20, BRACKET),
        (action, " after a backoff ([the", 21, open),
        (action, " after a backoff ([the\n\n  guide](README.md#a-part)).", 21, open),
        (action, " after a backoff ([the\n  - guide](README.md#a-part)).", 21, open),
        ("- **Evidence:** the signed record.", "- **Evidence:** the signed [record", 80, open),
        ("Effect item is not marked.", "Effect item is [not marked.", 15, open),
        ("the reading.\n\n### Step 9: Decide", "the [reading.\n### Step 9: Decide", 73, open),
    ]);
}

/// The marked step's Action item of the fixture, from its first role slot's end on.
const DECIDES: &str = " decides whether the change ships; `{approver}` rechecks the\n  evidence of \
                       steps 1 to 8 and signs the record only where it holds.\n";

/// A line of an item stands at the column of an open item's text: a page shows a line four
/// blanks right of its item, behind an empty line, as code, and a code span in it as no name.
#[test]
fn a_line_behind_an_empty_line_stands_at_the_column_of_an_open_items_text() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let nested = " decides:\n  - whether the change ships, by\n    1. the record and\n       its \
                  evidence;\n    2. the gate.\n\n    Both are read.\n    - `{approver}` rechecks\n      \
                  each step\n\n  and signs the record.\n\n  - A second list.\n";
    assert_eq!(read(&changed(DECIDES, nested)).as_ref(), Ok(&plain));
    let behind = |indent: usize| {
        format!("a line behind an empty line at an indent of {indent}, where no open item's")
    };
    let further = |indent: usize, column: usize| {
        format!(
            "a further line at an indent of {indent}, where the text above it stands at {column}"
        )
    };
    let marker = "a list marker at an indent of 4, where no open item's text stands";
    #[rustfmt::skip]
    refuses(&[
        (DECIDES, " decides;\n\n      `{approver}` rechecks.\n", 80, &behind(6)),
        (DECIDES, " decides;\n\n    `{approver}` rechecks.\n", 80, &behind(4)),
        (DECIDES, " decides;\n  - `{approver}` rechecks\n\n      each step.\n", 81, &behind(6)),
        (DECIDES, " decides;\n  - `{approver}` rechecks\n\n   each step.\n", 81, &behind(3)),
        (DECIDES, " decides;\n  - `{approver}` rechecks\n  each step.\n", 80, &further(2, 4)),
        (DECIDES, " decides;\n  1. `{approver}` rechecks\n    each step.\n", 80, &further(4, 5)),
        (DECIDES, " decides;\n  1. `{approver}` rechecks\n    - each step.\n", 80, marker),
        (DECIDES, " decides;\n    - `{approver}` rechecks.\n", 79, marker),
        (DECIDES, " decides;\n  - a reading\n    - a part\n\n  and signs.\n\n      `{approver}` rechecks.\n", 84, &behind(6)),
        ("- **Evidence:** the signed record.", "  - a reading\n    - a part\n- **Evidence:** the signed record.\n\n      `{approver}` rechecks.", 84, &behind(6)),
    ]);
}

/// A nested item under a number of two digits holds its text one column further right, and
/// its further lines stand there, at an indent of 6.
#[test]
fn a_nested_item_of_two_digits_takes_its_further_lines_at_an_indent_of_six() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let nine: String = (1..=9)
        .map(|number| format!("  {number}. a reading\n"))
        .collect();
    let tenth = |indent: &str| {
        format!(" decides by:\n{nine}  10. `{{approver}}` rechecks\n{indent}each step.\n")
    };
    assert_eq!(
        read(&changed(DECIDES, &tenth("      "))).as_ref(),
        Ok(&plain)
    );
    let short = changed(DECIDES, &tenth("     "));
    let line = "line 89: a further line at an indent of 5, where the text above it stands at 6";
    assert_eq!(read(&short), Err(line.to_owned()));
}

/// The places the reader reads, each as the fixture's line that holds it and that line's
/// number: the header table's row of the highest effect, a step's heading, the marked step's
/// Action item, an Effect item and the text between two steps.
const PLACES: [(&str, usize); 5] = [
    ("(step 9, the decision to open the gate) |", 9),
    ("### Step 3: Every host has its storage", 31),
    (
        "  evidence of steps 1 to 8 and signs the record only where it holds.",
        79,
    ),
    ("- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED", 76),
    ("- **Evidence:** the policy's source and one run.", 22),
];

const ROW: &str = "markup in a header row the reader reads";
const TITLE: &str = "markup in a heading";
const TABLED: &str = "a line behind a table that is neither empty nor a line of it";
const CELLS: &str = "a table line that is no `| cell | cell |`";
const EARLY: &str = "a line of a step ahead of its first item";
const ONE_LINE: &str = "a further line of an Effect item, which is one line";
const STAR: &str = "a `*` that is no part of strong text `**text**`";
const RULE: &str = "a line of `-`, `=`, `*` or `_` alone";
const HASH: &str = "a line that opens with `#` and is neither line 1 nor `### Step";
const SPAN: &str = "a code span in a link's text, or one whose text opens or ends with a blank";
const OUTSIDE: &str = "a `|` outside a table ahead of the first step";
const INDENTED: &str = "an indented line outside a step's item";
const CODED: &str = "a short code `:name:` outside a code span";
const FOOTNOTE: &str = "a `^` directly behind a `[`, which opens a footnote";

/// `everywhere` is one verdict at each of the five places.
const fn everywhere(verdict: &'static str) -> [&'static str; 5] {
    [verdict; 5]
}

/// `spanless` is the verdict of a mark that a code span alone holds: the Effect item refuses
/// it by its own characters, and each other place by the mark.
const fn spanless(verdict: &'static str) -> [&'static str; 5] {
    [verdict, verdict, verdict, EFFECT_FORM, verdict]
}

/// `marked_up` is the verdict of markup that the form reads in an item's text, where `text`
/// is the verdict there, an empty one for a text that reads: the three texts the reader reads
/// take none.
const fn marked_up(text: &'static str) -> [&'static str; 5] {
    [ROW, TITLE, text, EFFECT_FORM, text]
}

/// `lined` is the verdict of a line of its own behind each place, where `step` is the verdict
/// of a line at a step's margin or of a nested one: a line behind a table's row is refused as
/// neither empty nor a line of it, a line behind a heading stands ahead of the items, and an
/// Effect item is one line.
const fn lined(margin: bool, step: &'static str) -> [&'static str; 5] {
    match margin {
        true => [TABLED, step, step, step, step],
        false => [TABLED, EARLY, step, ONE_LINE, step],
    }
}

/// The form's table by its constructs: a text, whether it stands on a line of its own behind
/// the place's line or at that line's end, and its verdict at each of [`PLACES`], an empty one
/// for a text that reads.
#[rustfmt::skip]
const TABLE: [(&str, bool, [&str; 5]); 111] = [
    ("a\tb", false, everywhere("a tab")),
    ("caf\u{e9}", false, everywhere("a byte outside printable ASCII")),
    ("a\u{1f}b", false, everywhere("a byte outside printable ASCII")),
    ("a\u{7f}b", false, everywhere("a byte outside printable ASCII")),
    ("a\\b", false, spanless("the mark `\\`")),
    ("&amp;", false, spanless("the mark `&`")),
    ("<b>", false, spanless("the mark `<`")),
    ("a > b", false, spanless("the mark `>`")),
    ("~~a~~", false, spanless("the mark `~`")),
    ("![a](b)", false, marked_up("the mark `!`")),
    ("a?", false, spanless("the mark `?`")),
    ("a@b.c", false, spanless("`@` outside a code span")),
    ("`kestrike-owner@.service`", false, marked_up("")),
    ("[^1]", false, marked_up(FOOTNOTE)),
    ("[^1]: text", false, marked_up(FOOTNOTE)),
    ("[^a](b)", false, marked_up(FOOTNOTE)),
    ("[a^b](c)", false, marked_up("")),
    ("2^30", false, ["", "", "", EFFECT_FORM, ""]),
    ("`a<b`", false, marked_up("")),
    ("`a\\b &c <d> ~e !f g? ^h`", false, marked_up("")),
    ("`a\\`", false, marked_up("")),
    ("a\\`b`", false, marked_up("the mark `\\`")),
    ("`t=$(stat -c '%F' -- \"$name\") && printf '%s\\n' \"$t\" && [ \"$t\" = 'regular file' ]`", false, marked_up("")),
    ("`printf '%s\\n' \"$r\" | awk '$2 ~ /^[0-9]+$/ && $2 != \"3\"'`", false, ["a table line of another count of cells than its head's", TITLE, "", EFFECT_FORM, ""]),
    ("", false, [CELLS, "a blank at the line's end", "a blank at the line's end", "a blank at the line's end", "a blank at the line's end"]),
    ("`a|b`", false, [CELLS, TITLE, "", EFFECT_FORM, ""]),
    ("a = b", false, spanless("`=` outside a code span")),
    ("a_b", false, spanless("`_` outside a code span")),
    ("{a}", false, spanless("`{` outside a code span")),
    ("$a", false, spanless("`$` outside a code span")),
    ("5%", false, spanless("`%` outside a code span")),
    ("x://y", false, spanless("`://` outside a code span")),
    ("www.x", false, spanless("`www.` outside a code span")),
    (":warning:", false, spanless(CODED)),
    ("at 10:20:30", false, spanless(CODED)),
    ("a::b::c", false, spanless(CODED)),
    ("a::b", false, ["", "", "", EFFECT_FORM, ""]),
    (":Name:", false, ["", "", "", EFFECT_FORM, ""]),
    (":+1:", false, spanless(CODED)),
    (":e-mail:", false, spanless(CODED)),
    (":a_b:", false, spanless(CODED)),
    ("`:warning:`", false, marked_up("")),
    ("a: b: c", false, ["", "", "", EFFECT_FORM, ""]),
    ("a  b", false, spanless("two blanks in a row outside a code span")),
    ("\"quoted\"", false, ["", "", "", EFFECT_FORM, ""]),
    ("**bold**", false, marked_up("")),
    ("`code`", false, marked_up("")),
    ("`$HOME  5% \"x\" a=b_c [e] *f* www.g h://i`", false, marked_up("")),
    ("[a link](README.md)", false, marked_up("")),
    ("[a](www.x)", false, marked_up("`www.` outside a code span")),
    ("[a](b.www.x)", false, marked_up("`www.` outside a code span")),
    ("[a](b)~", false, marked_up("the mark `~`")),
    ("a*b", false, marked_up(STAR)),
    ("*a*", false, marked_up(STAR)),
    ("***a***", false, marked_up(STAR)),
    ("** a**", false, marked_up(STAR)),
    ("a**b**", false, marked_up(STAR)),
    ("**a**b", false, marked_up(STAR)),
    ("**a **", false, marked_up(STAR)),
    ("**a", false, marked_up("a `**` that no second one on its line closes")),
    ("1**b**", false, marked_up(STAR)),
    ("**a**1", false, marked_up(STAR)),
    ("``code``", false, marked_up("two backticks in a row")),
    ("`a``b`", false, marked_up("two backticks in a row")),
    ("[a](`b`)", false, marked_up(BRACKET)),
    ("`odd", false, marked_up("a backtick that no second one on its line closes")),
    ("` padded `", false, marked_up(SPAN)),
    ("` padded`", false, marked_up(SPAN)),
    ("`padded `", false, marked_up(SPAN)),
    ("[a](b \"t\")", false, marked_up(BRACKET)),
    ("[a](b c)", false, marked_up(BRACKET)),
    ("[a](b(c)", false, marked_up(BRACKET)),
    ("[a](b(c)`{x}`)", false, marked_up(BRACKET)),
    ("[a](b%20c)", false, marked_up(BRACKET)),
    ("[a](x://y)", false, marked_up(BRACKET)),
    ("[a]({b})", false, marked_up(BRACKET)),
    ("[a]()", false, marked_up(BRACKET)),
    ("[a [b](c)", false, marked_up(BRACKET)),
    ("[a][b]", false, marked_up(BRACKET)),
    ("[a]", false, marked_up(BRACKET)),
    ("[a]: /u", false, marked_up(BRACKET)),
    ("a]", false, marked_up(BRACKET)),
    ("[`a`](b)", false, marked_up(SPAN)),
    ("[**a**](b)", false, marked_up(STAR)),
    ("===", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("---", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("- - -", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("***", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("___", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("> quote", true, lined(true, ITEMLESS)),
    ("| a | b |", true, ["", OUTSIDE, OUTSIDE, OUTSIDE, OUTSIDE]),
    ("* an item", true, lined(true, "the list marker `+` or `*`")),
    ("+ an item", true, lined(true, "the list marker `+` or `*`")),
    ("1) an item", true, lined(true, "the list marker `N)`")),
    ("1. an item", true, lined(true, UNOWNED)),
    ("- an item", true, lined(true, UNOWNED)),
    ("## Other", true, lined(true, HASH)),
    ("a paragraph", true, lined(true, ITEMLESS)),
    ("    code", true, lined(false, "a further line at an indent of 4, where the text above it stands at 2")),
    ("  ```", true, lined(false, "two backticks in a row")),
    ("  [x]: /u", true, lined(false, BRACKET)),
    ("  - {a}", true, lined(false, "`{` outside a code span")),
    ("  1. ---", true, lined(false, RULE)),
    ("  :-:", true, [TABLED, RULE, RULE, RULE, RULE]),
    (":--", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("--:", true, [TABLED, RULE, RULE, RULE, RULE]),
    ("  - nested", true, lined(false, "")),
    ("  1. first", true, lined(false, "")),
    ("  more text", true, lined(false, "")),
    ("\n  a paragraph", true, [INDENTED, EARLY, "", ONE_LINE, ""]),
    ("\n      code", true, [INDENTED, EARLY, "a line behind an empty line at an indent of 6", ONE_LINE, "a line behind an empty line at an indent of 6"]),
];

/// Each construct of the form's table gets its verdict at each place the reader reads: a
/// refusal by the line it stands on and by its construct, or the fixture's whole reading, with
/// the text in step 3's title where it stands at the end of that step's heading.
#[test]
fn each_construct_of_the_table_gets_its_verdict_at_each_place_the_reader_reads() {
    let plain = read(FIXTURE).expect("the fixture reads");
    let mut wrong = Vec::new();
    for (text, own, verdicts) in TABLE {
        for ((line, number), verdict) in PLACES.iter().zip(verdicts) {
            let to = match (own, line.strip_suffix(" |")) {
                (true, _) => format!("{line}\n{text}"),
                (false, Some(cell)) => format!("{cell} {text} |"),
                (false, None) => format!("{line} {text}"),
            };
            // A refused line of its own is the last line of its text.
            let at = number + text.matches('\n').count() + usize::from(own);
            let changed = changed(line, &to);
            let found = read(&changed);
            let mut reading = plain.clone();
            if let (false, Some(title)) = (own, to.strip_prefix("### Step 3: ")) {
                reading.steps[2].title = title;
            }
            let fits = match &found {
                Ok(runbook) => verdict.is_empty() && *runbook == reading,
                Err(reason) => {
                    !verdict.is_empty() && reason.starts_with(&format!("line {at}: {verdict}"))
                }
            };
            if !fits {
                wrong.push(format!(
                    "{text:?} at line {number} reads {found:?}, for {verdict:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
