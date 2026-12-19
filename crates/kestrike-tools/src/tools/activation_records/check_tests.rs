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

/// `persons` is the fixture runbook with its two role slots written as the persons `ada` and
/// `grace`. That Action item names no role slot, so a record that passes is handed to none.
fn persons() -> String {
    RUNBOOK
        .replace("`{escalation_owner}` decides", "`ada` decides")
        .replace("`{approver}` rechecks", "`grace` rechecks")
}

/// `signed` is the full record handed to `handed` and signed by `signers`, held to the runbook
/// of [`persons`].
fn signed(handed: &[&str], signers: &[&str], mode: Mode) -> Result<Pass, String> {
    judged(&persons(), mode, |record| {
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
/// either end, a part of the name, and the name in braces. An agent's name is refused by that
/// name at each place among the signers.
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
    let none: [&str; 0] = [];
    assert_eq!(
        signed(&none, &["ada", "grace"], Mode::Strict),
        Ok(Pass::TwoPerson)
    );
    assert_eq!(signed(&none, &both, Mode::Strict), Ok(Pass::TwoPerson));
    assert_eq!(signed(&none, &[], Mode::Strict), Ok(Pass::HandedOver));
    let all: Vec<u64> = (1..=8).collect();
    assert_eq!(
        signed(&none, &both, Mode::Partial),
        Ok(partial(&all, &[], &[]))
    );
    let near = [["Ada", "grace "], ["ad", "{grace}"], [" ada", "race"]];
    for (pair, mode) in near.iter().flat_map(|pair| MODES.map(|mode| (pair, mode))) {
        let refusals = signed(&none, pair, mode).expect_err("no person's own name");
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
    for (signers, mode) in [&["ada"][..], &["ada", "ada"], &["ada", "grace", "ada"]]
        .iter()
        .flat_map(|signers| MODES.map(|mode| (signers, mode)))
    {
        let counted = signed(&none, signers, mode).expect_err("no two different persons");
        let by = signers.join(", ");
        assert_eq!(
            counted,
            format!("step 9 is signed by [{by}], and two different persons sign it or none does")
        );
    }
    // An agent's name at each place among the signers is refused by that name: ahead of a
    // person, behind one, and third behind both persons, where a second line counts the signers.
    let agent =
        "step 9: the signer `relay-agent` is no person the step's Action item names outside braces";
    let three = "step 9 is signed by [ada, grace, relay-agent], and two different persons sign it or none does";
    let placed: [(&[&str], String); 3] = [
        (&["relay-agent", "ada"], agent.to_owned()),
        (&["ada", "relay-agent"], agent.to_owned()),
        (
            &["ada", "grace", "relay-agent"],
            format!("{agent}\n{three}"),
        ),
    ];
    for (signers, lines) in placed {
        for mode in MODES {
            assert_eq!(signed(&none, signers, mode), Err(lines.clone()));
        }
    }
    // An Action item that names a role slot beside two persons: the record is handed to the
    // slot alone and signed by the two persons alone.
    let mixed = persons().replace("`grace` rechecks", "`{approver}`, here `grace`, rechecks");
    let held = |handed: &[&str], signers: &[&str]| {
        judged(&mixed, Mode::Strict, |record| {
            marked(record).handed_to = named(handed);
            marked(record).signed_by = named(signers);
        })
    };
    assert_eq!(held(&["approver"], &["ada", "grace"]), Ok(Pass::TwoPerson));
    assert_eq!(held(&["approver"], &[]), Ok(Pass::HandedOver));
    let both_handed = held(&["approver", "ada"], &[]).expect_err("a person is no role slot");
    let slots = "is handed to [ada, approver], and its Action item names the role slots [approver]";
    assert!(both_handed.contains(slots), "{both_handed}");
    let slot_signed = held(&["approver"], &["ada", "approver"]).expect_err("a slot signs nothing");
    assert!(
        slot_signed.contains("the signer `approver` is no person"),
        "{slot_signed}"
    );
    // `handed_to` holds the role slots, and a person the Action item names is none of them:
    // a record handed to the persons is refused, by their names as written.
    for handed in [&["{ada}", "grace"][..], &both] {
        let listed = handed.iter().rev().copied().collect::<Vec<_>>().join(", ");
        assert_eq!(
            signed(handed, &[], Mode::Strict).expect_err("a person is no role slot"),
            format!("step 9 is handed to [{listed}], and its Action item names the role slots []")
        );
    }
    // Past eight signers that are no persons, one line counts the rest, and one counts them all.
    let agents = |count: usize| -> Vec<String> {
        (0..count).map(|index| format!("agent-{index}")).collect()
    };
    let crowd = judged(RUNBOOK, Mode::Partial, |record| {
        marked(record).signed_by = agents(11)
    });
    let crowd = crowd.expect_err("no agent signs");
    let lines: Vec<&str> = crowd.lines().collect();
    assert_eq!(lines.len(), 10, "{crowd}");
    assert_eq!(
        lines[8..],
        [
            "step 9: 3 more signers are no persons the step's Action item names outside braces",
            "step 9 is signed by 11 names, and two different persons sign it or none does",
        ]
    );
    // Eight such signers are each named, and the line on their count lists them; of nine the
    // ninth is counted, and the line on their count gives the count.
    let crowd = |count: usize| {
        let sign = |record: &mut Record| marked(record).signed_by = agents(count);
        judged(RUNBOOK, Mode::Strict, sign).expect_err("no agent signs")
    };
    let (eight, nine) = (crowd(8), crowd(9));
    let lines: Vec<&str> = eight.lines().collect();
    let listed = format!(
        "step 9 is signed by [{}], and two different persons sign it or none does",
        agents(8).join(", ")
    );
    assert_eq!((lines.len(), lines[8]), (9, listed.as_str()), "{eight}");
    let lines: Vec<&str> = nine.lines().collect();
    assert_eq!(lines.len(), 10, "{nine}");
    assert_eq!(
        lines[7],
        "step 9: the signer `agent-7` is no person the step's Action item names outside braces"
    );
    assert!(lines[8].starts_with("step 9: 1 more signer"), "{nine}");
    assert_eq!(
        lines[9],
        "step 9 is signed by 9 names, and two different persons sign it or none does"
    );
    let slots =
        |record: &mut Record| marked(record).handed_to = named(&["{approver}", "escalation_owner"]);
    assert_eq!(judged(RUNBOOK, Mode::Strict, slots), Ok(Pass::HandedOver));
}

/// The two persons sign behind the steps ahead. A member that both persons of the Action item
/// signed is refused by the marked step while a step ahead is absent, in part or open, under the
/// strict check and under `--partial`; the same record unsigned earns the partial line.
#[test]
fn the_marked_step_is_signed_by_no_one_while_a_step_ahead_is_not_closed() {
    let early = |mode, signers: &[&str]| {
        judged(&persons(), mode, |record| {
            marked(record).handed_to.clear();
            marked(record).signed_by = named(signers);
            record.steps[1].result = "part".into();
            record.steps[2].result = "open".into();
            record.steps.truncate(7);
        })
    };
    let line = "step 9 is signed while steps ahead of it are not closed: 2, 3, 8";
    assert_eq!(
        early(Mode::Partial, &["ada", "grace"]),
        Err(line.to_owned())
    );
    let strict = early(Mode::Strict, &["grace", "ada"]).expect_err("three steps are not closed");
    let lines: Vec<&str> = strict.lines().collect();
    assert_eq!((lines.len(), lines[3]), (4, line), "{strict}");
    // One signer is refused by the count of signers and by the steps that are not closed.
    let one = early(Mode::Partial, &["ada"]).expect_err("one signer, and early");
    let single = "step 9 is signed by [ada], and two different persons sign it or none does";
    assert_eq!(one, format!("{single}\n{line}"));
    // An agent's name beside steps that are not closed is refused by that name as well.
    let agent = early(Mode::Partial, &["ada", "relay-agent"]).expect_err("an agent, and early");
    let by_name =
        "step 9: the signer `relay-agent` is no person the step's Action item names outside braces";
    assert_eq!(agent, format!("{by_name}\n{line}"));
    assert_eq!(
        early(Mode::Partial, &[]),
        Ok(partial(&[1, 4, 5, 6, 7], &[2], &[3, 8]))
    );
    // The steps that are not closed are listed in the runbook's order, an open one ahead of one
    // in part where it stands ahead of it.
    let mixed = judged(&persons(), Mode::Partial, |record| {
        marked(record).handed_to.clear();
        marked(record).signed_by = named(&["ada", "grace"]);
        record.steps[2].result = "open".into();
        record.steps[4].result = "part".into();
    });
    let ordered = "step 9 is signed while steps ahead of it are not closed: 3, 5";
    assert_eq!(mixed, Err(ordered.to_owned()));
    // Each kind of step that is not closed refuses the signature by itself.
    type Change = fn(&mut Record);
    let kinds: [(Change, &str); 3] = [
        (|record| record.steps[1].result = "part".into(), "2"),
        (|record| record.steps[2].result = "open".into(), "3"),
        (|record| record.steps.truncate(7), "8"),
    ];
    for (change, step) in kinds {
        let alone = judged(&persons(), Mode::Partial, |record| {
            marked(record).handed_to.clear();
            marked(record).signed_by = named(&["ada", "grace"]);
            change(record);
        });
        let line = format!("step 9 is signed while steps ahead of it are not closed: {step}");
        assert_eq!(alone, Err(line));
    }
}

/// A `blocked` step counts as closed for handover. Both modes
/// reject a two-person signature on step 9 if an earlier step reads `blocked`.
#[test]
fn the_marked_step_is_signed_by_no_one_while_a_step_ahead_reads_blocked() {
    let beside = |mode, signers: &[&str], change: fn(&mut Record)| {
        judged(&persons(), mode, |record| {
            marked(record).handed_to.clear();
            marked(record).signed_by = named(signers);
            change(record);
        })
    };
    let fifth: fn(&mut Record) = |record| record.steps[4].result = "blocked".into();
    let all: Vec<u64> = (1..=8).collect();
    assert_eq!(beside(Mode::Strict, &[], fifth), Ok(Pass::HandedOver));
    assert_eq!(
        beside(Mode::Partial, &[], fifth),
        Ok(partial(&all, &[], &[]))
    );
    let line = "step 9 is signed while steps ahead of it read `blocked`: 5";
    for mode in MODES {
        assert_eq!(beside(mode, &["ada", "grace"], fifth), Err(line.to_owned()));
    }
    assert_eq!(
        beside(Mode::Strict, &["ada", "grace"], |_| {}),
        Ok(Pass::TwoPerson)
    );
    let two = beside(Mode::Strict, &["grace", "ada"], |record| {
        record.steps[6].result = "blocked".into();
        record.steps[1].result = "blocked".into();
    });
    let listed = "step 9 is signed while steps ahead of it read `blocked`: 2, 7";
    assert_eq!(two, Err(listed.to_owned()));
    let mixed = beside(Mode::Partial, &["ada", "grace"], |record| {
        record.steps[4].result = "blocked".into();
        record.steps[2].result = "open".into();
    });
    let open = "step 9 is signed while steps ahead of it are not closed: 3";
    assert_eq!(mixed, Err(format!("{open}\n{line}")));
    let single = "step 9 is signed by [ada], and two different persons sign it or none does";
    assert_eq!(
        beside(Mode::Strict, &["ada"], fifth),
        Err(format!("{single}\n{line}"))
    );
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
    // Each step ahead absent in turn, the first and the last among them: the strict check
    // refuses the record by that step alone, and `--partial` lists it as the one open step.
    for number in 1..=8u64 {
        let gap = |record: &mut Record| record.steps.retain(|member| member.step != number);
        let line = format!(
            "step {number} is absent, and the strict check takes each step ahead of step 9 closed"
        );
        assert_eq!(judged(RUNBOOK, Mode::Strict, gap), Err(line));
        let closed: Vec<u64> = (1..=8).filter(|step| *step != number).collect();
        assert_eq!(
            judged(RUNBOOK, Mode::Partial, gap),
            Ok(partial(&closed, &[], &[number]))
        );
    }
    // A record that holds no step is refused by each step ahead, and `--partial` lists each
    // as open.
    let none = judged(RUNBOOK, Mode::Strict, |record| record.steps.clear());
    let absent = |number: u64| {
        format!(
            "step {number} is absent, and the strict check takes each step ahead of step 9 closed"
        )
    };
    let lines: Vec<String> = (1..=8).map(absent).collect();
    assert_eq!(none, Err(lines.join("\n")));
    let all: Vec<u64> = (1..=8).collect();
    assert_eq!(
        judged(RUNBOOK, Mode::Partial, |record| record.steps.clear()),
        Ok(partial(&[], &[], &all))
    );
    for mode in MODES {
        let signed = refused(mode, |record| record.steps[0].signed = true);
        assert_eq!(
            signed,
            "step 1 carries a signature member, and no step ahead of the marked step is signed"
        );
        let unshown = refused(mode, |record| {
            record.steps[4].result = "blocked".into();
            record.steps[4].evidence.clear();
        });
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
        // One line a step, however many of its entries have no form.
        let others = refused(mode, |record| {
            record.steps[2].evidence = vec![true, false, false]
        });
        assert_eq!(
            others,
            "step 3 holds 2 evidence entries that are neither a counted exercise run nor a ruled \
             decision, the first of them entry 2"
        );
        let unknown = refused(mode, |record| record.steps[6].result.push('s'));
        assert_eq!(
            unknown,
            "step 7 reads the result `holdss`, none of holds, precondition-false, blocked, part and open"
        );
        let twice = refused(mode, |record| record.steps.push(record.steps[1].clone()));
        assert_eq!(twice, "step 2 stands 2 times in `steps`");
        // The marked step's member stands under its key in both modes: a partial pass shows it.
        let unmarked = refused(mode, |record| record.marked = None);
        assert_eq!(
            unmarked,
            "the record holds no member `step11` for the marked step 9"
        );
    }
    let first = judged(RUNBOOK, Mode::Partial, |record| record.steps.truncate(1));
    assert_eq!(first, Ok(partial(&[1], &[], &[2, 3, 4, 5, 6, 7, 8])));
    // A step in part or open is held to its evidence entries' form as a closed one is, and
    // stands with no entry: the partial line lists it as in part or open, with nothing closed.
    let unformed = refused(Mode::Partial, |record| {
        record.steps[1].result = "part".into();
        record.steps[1].evidence = vec![false];
    });
    assert_eq!(
        unformed,
        "step 2 holds evidence entry 1, neither a counted exercise run nor a ruled decision"
    );
    let unformed = refused(Mode::Partial, |record| {
        record.steps[2].result = "open".into();
        record.steps[2].evidence = vec![false];
    });
    assert_eq!(
        unformed,
        "step 3 holds evidence entry 1, neither a counted exercise run nor a ruled decision"
    );
    let bare = judged(RUNBOOK, Mode::Partial, |record| {
        record.steps[1].result = "part".into();
        record.steps[1].evidence.clear();
        record.steps[2].result = "open".into();
        record.steps[2].evidence.clear();
    });
    assert_eq!(bare, Ok(partial(&[1, 4, 5, 6, 7, 8], &[2], &[3])));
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
        for mode in MODES {
            // Under the strict check a member moved off its step leaves that step absent too.
            if mode == Mode::Strict && refusal.contains("is no step ahead") {
                continue;
            }
            let found = judged(RUNBOOK, mode, change).expect_err(refusal);
            let one = found.lines().count() == 1;
            assert!(found.starts_with(refusal) && one, "{mode:?}: {found}");
        }
    }
}
