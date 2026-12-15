//! Cases of the checks over the fixture runbook and the full fixture record, changed in the one
//! member each case names.

use super::super::record::{Marked, Record, read as read_record};
use super::super::runbook::read as read_runbook;
use super::{Mode, Pass, check};

const RUNBOOK: &str = include_str!("../../../tests/activation_records/fixtures/RB-activation.md");
const FULL: &str = include_str!("../../../tests/activation_records/fixtures/full.json");
const MODES: [Mode; 2] = [Mode::Strict, Mode::Partial];

/// `judged` holds the record `change` leaves of the full record to the runbook `text`, and
/// returns the pass or the refusals as one text, a line each.
fn judged(text: &str, mode: Mode, change: impl FnOnce(&mut Record)) -> Result<Pass, String> {
    let runbook = read_runbook(text).expect("the runbook reads");
    let mut record = read_record(FULL).expect("the full record reads");
    change(&mut record);
    check(&record, &runbook, mode).map_err(|refusals| refusals.join("\n"))
}

fn marked(record: &mut Record) -> &mut Marked {
    record.marked.as_mut().expect("the marked member stands")
}

fn named(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// `signed` is the full record handed to `handed` and signed by `signers`, held to the fixture
/// runbook with its two role slots written as the persons `ada` and `grace`.
fn signed(handed: &[&str], signers: &[&str], mode: Mode) -> Result<Pass, String> {
    let persons = RUNBOOK
        .replace("`{escalation_owner}` decides", "`ada` decides")
        .replace("`{approver}` rechecks", "`grace` rechecks");
    judged(&persons, mode, |record| {
        marked(record).handed_to = named(handed);
        marked(record).signed_by = named(signers);
    })
}

fn partial(closed: &[u64], part: &[u64], open: &[u64]) -> Pass {
    Pass::Partial {
        closed: closed.to_vec(),
        part: part.to_vec(),
        open: open.to_vec(),
    }
}

/// At the fixture runbook, whose Action item names role slots alone, every signer is refused by
/// its name. Where the Action item names two persons, those two pass together in either order,
/// and a name near a person's is refused: one that differs by a letter's case or a blank at
/// either end, a part of the name, and the name in braces.
#[test]
fn a_signer_passes_only_as_one_of_two_persons_the_action_names_outside_braces() {
    let slots: [&[&str]; 3] = [
        &["relay-agent"],
        &["escalation_owner", "approver"],
        &["{approver}", "ada"],
    ];
    for (signers, mode) in slots
        .iter()
        .flat_map(|signers| MODES.map(|mode| (signers, mode)))
    {
        let sign = |record: &mut Record| marked(record).signed_by = named(signers);
        let refusals = judged(RUNBOOK, mode, sign).expect_err("role slots bind no person");
        for signer in *signers {
            assert!(
                refusals.contains(&format!("the signer `{signer}` is no person")),
                "{refusals}"
            );
        }
    }
    let both = ["grace", "ada"];
    assert_eq!(
        signed(&both, &["ada", "grace"], Mode::Strict),
        Ok(Pass::TwoPerson)
    );
    assert_eq!(signed(&both, &both, Mode::Strict), Ok(Pass::TwoPerson));
    assert_eq!(signed(&both, &[], Mode::Strict), Ok(Pass::HandedOver));
    let all: Vec<u64> = (1..=8).collect();
    assert_eq!(
        signed(&both, &both, Mode::Partial),
        Ok(partial(&all, &[], &[]))
    );
    let near = [["Ada", "grace "], ["ad", "{grace}"], [" ada", "race"]];
    for (pair, mode) in near.iter().flat_map(|pair| MODES.map(|mode| (pair, mode))) {
        let refusals = signed(&both, pair, mode).expect_err("no person's own name");
        let line = |name: &&str| {
            format!(
                "step 9: the signer `{name}` is no person the step's Action item names outside braces"
            )
        };
        assert_eq!(
            refusals,
            pair.iter().map(line).collect::<Vec<_>>().join("\n")
        );
    }
    for signers in [&["ada"][..], &["ada", "ada"], &["ada", "grace", "ada"]] {
        let counted = signed(&both, signers, Mode::Partial).expect_err("no two different persons");
        let by = signers.join(", ");
        assert_eq!(
            counted,
            format!("step 9 is signed by [{by}], and two different persons sign it or none does")
        );
    }
    // A role slot's name stands in braces too; a person's name in braces is another name.
    let braced = signed(&["{ada}", "grace"], &[], Mode::Strict).expect_err("no person's name");
    assert_eq!(
        braced,
        "step 9 is handed to [grace, {ada}], and its Action item names [ada, grace]"
    );
    let slots =
        |record: &mut Record| marked(record).handed_to = named(&["{approver}", "escalation_owner"]);
    assert_eq!(judged(RUNBOOK, Mode::Strict, slots), Ok(Pass::HandedOver));
}

#[test]
fn each_step_ahead_of_the_marked_step_stands_once_closed_with_evidence_under_the_strict_check() {
    let refused = |mode, change: fn(&mut Record)| judged(RUNBOOK, mode, change).unwrap_err();
    let part = refused(Mode::Strict, |record| {
        record.steps[1].result = "part".into()
    });
    assert_eq!(
        part,
        "step 2 reads `part`, and the strict check takes each step ahead of step 9 closed"
    );
    for mode in MODES {
        let signed = refused(mode, |record| record.steps[0].signed = true);
        assert_eq!(
            signed,
            "step 1 carries a signature member, and no step ahead of the marked step is signed"
        );
        let unshown = refused(mode, |record| record.steps[4].evidence.clear());
        assert_eq!(unshown, "step 5 reads `blocked` and has no evidence entry");
        let unshown = refused(mode, |record| record.steps[3].evidence.clear());
        assert_eq!(
            unshown,
            "step 4 reads `precondition-false` and has no evidence entry"
        );
        let other = refused(mode, |record| record.steps[2].evidence[1] = false);
        assert_eq!(
            other,
            "step 3 holds evidence entry 2, neither a counted exercise run nor a ruled decision"
        );
        let unknown = refused(mode, |record| record.steps[6].result.push('s'));
        assert_eq!(
            unknown,
            "step 7 reads the result `holdss`, none of holds, precondition-false, blocked, part and open"
        );
        let twice = refused(mode, |record| record.steps.push(record.steps[1].clone()));
        assert_eq!(twice, "step 2 stands 2 times in `steps`");
    }
    let unmarked = refused(Mode::Strict, |record| record.marked = None);
    assert_eq!(
        unmarked,
        "the record holds no member `step11` for the marked step 9"
    );
    let first = judged(RUNBOOK, Mode::Partial, |record| {
        record.marked = None;
        record.steps.truncate(1);
    });
    assert_eq!(first, Ok(partial(&[1], &[], &[2, 3, 4, 5, 6, 7, 8])));
}

#[test]
fn a_member_that_differs_from_the_runbook_or_contradicts_itself_is_refused_by_its_step() {
    type Change = fn(&mut Record);
    #[rustfmt::skip]
    let cases: [(Change, &str); 12] = [
        (|record| record.path.push('x'), "the record's runbook has the path `docs/"),
        (|record| record.revision = 3, "the record's runbook has the revision `3`, and"),
        (|record| record.marked_step = 8, "the record's runbook has the marked_step `8`, and"),
        (|record| record.steps[5].title.push('s'), "step 6 is titled `Registrant rooms`, and"),
        (|record| record.steps[2].holds = false, "step 3 reads `holds` beside a precondition"),
        (|record| record.steps[3].holds = true, "step 4 reads `precondition-false` beside"),
        (|record| record.steps[7].step = 0, "step 0 is no step ahead of the marked step 9"),
        (|record| record.steps[7].step = 9, "step 9 is no step ahead of the marked step 9"),
        (|record| record.steps[7].step = 12, "step 12 is no step ahead of the marked step 9"),
        (|record| marked(record).step = 8, "`step11` names step 8, and the runbook marks step 9"),
        (|record| marked(record).handed_to.clear(), "step 9 is handed to [], and its Action"),
        (|record| marked(record).handed_to[0].push('s'), "step 9 is handed to [approver, esc"),
    ];
    for (change, refusal) in cases {
        let found = judged(RUNBOOK, Mode::Partial, change).expect_err(refusal);
        let one = found.lines().count() == 1;
        assert!(found.starts_with(refusal) && one, "{found}");
    }
}
