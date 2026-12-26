//! Cases of the checks over the fixture runbook and the full fixture record, changed in the one
//! member each case names.

use super::super::operator::Operator;
use super::super::record::{Marked, Record, read as read_record};
use super::super::runbook::read as read_runbook;
use super::{Mode, Pass, check};

const RUNBOOK: &str = include_str!("../../../tests/activation_records/fixtures/RB-activation.md");
const FULL: &str = include_str!("../../../tests/activation_records/fixtures/full.json");
const MODES: [Mode; 2] = [Mode::Strict, Mode::Partial];

fn held(
    text: &str,
    operator: Option<&Operator>,
    mode: Mode,
    change: impl FnOnce(&mut Record),
) -> Result<Pass, String> {
    let runbook = read_runbook(text).expect("the runbook reads");
    let mut record = read_record(FULL).expect("the full record reads");
    change(&mut record);
    check(&record, &runbook, operator, mode).map_err(|refusals| refusals.join("\n"))
}

/// `judged` holds the record `change` leaves of the full record to the runbook `text`, and
/// returns the pass or the refusals as one text, a line each.
fn judged(text: &str, mode: Mode, change: impl FnOnce(&mut Record)) -> Result<Pass, String> {
    held(text, None, mode, change)
}

fn marked(record: &mut Record) -> &mut Marked {
    record.marked.as_mut().expect("the marked member stands")
}

fn named(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn bound(lists: &[&[&str]]) -> Operator {
    let slots = &["escalation_owner", "approver", "oncall"][..lists.len()];
    let member = |(slot, list): (&&str, &&[&str])| {
        let names: Vec<String> = list.iter().map(|name| format!("\"{name}\"")).collect();
        format!("\"{slot}\": [{}]", names.join(", "))
    };
    let members: Vec<String> = slots.iter().zip(lists).map(member).collect();
    let text = format!("{{{}}}", members.join(", "));
    Operator::read("op.json".to_owned(), &text, slots).expect("the operator file reads")
}

fn sign_with_the_blocked_step_5_holding(record: &mut Record, signers: &[&str]) {
    assert_eq!(record.steps[4].result, "blocked");
    record.steps[4].result = "holds".into();
    marked(record).signed_by = named(signers);
}

fn signed(operator: &Operator, signers: &[&str], mode: Mode) -> Result<Pass, String> {
    held(RUNBOOK, Some(operator), mode, |record| {
        sign_with_the_blocked_step_5_holding(record, signers)
    })
}

fn partial(closed: &[u64], part: &[u64], open: &[u64]) -> Pass {
    Pass::Partial {
        closed: closed.to_vec(),
        part: part.to_vec(),
        open: open.to_vec(),
    }
}

const UNBOUND: &str = "is no person: no operator file binds the step's role slots, and \
                       `--operator FILE` names one";
const UNLISTED: &str =
    "is no person the operator file op.json lists for a role slot of the step's Action item";
const COUNTED: &str = "and two different persons sign it or none does";

fn uncovered(slot: &str) -> String {
    format!(
        "step 9: no signer is a person the operator file op.json lists for the role slot `{slot}`"
    )
}

#[test]
fn a_signer_passes_only_as_a_person_the_operator_file_lists_for_a_role_slot() {
    let apart = bound(&[&["ada"], &["grace"]]);
    let unbound: [&[&str]; 4] = [
        &["relay-agent"],
        &["escalation_owner", "approver"],
        &["{approver}", "ada"],
        &["ada", "grace"],
    ];
    for (signers, mode) in unbound
        .iter()
        .flat_map(|signers| MODES.map(|mode| (signers, mode)))
    {
        let refusals = held(RUNBOOK, None, mode, |record| {
            sign_with_the_blocked_step_5_holding(record, signers)
        })
        .expect_err("no operator file binds a signer");
        for signer in *signers {
            let line = format!("step 9: the signer `{signer}` {UNBOUND}");
            assert!(refusals.contains(&line), "{refusals}");
        }
    }
    for signers in [["ada", "grace"], ["grace", "ada"]] {
        assert_eq!(signed(&apart, &signers, Mode::Strict), Ok(Pass::TwoPerson));
    }
    assert_eq!(signed(&apart, &[], Mode::Strict), Ok(Pass::HandedOver));
    let all: Vec<u64> = (1..=8).collect();
    assert_eq!(
        signed(&apart, &["grace", "ada"], Mode::Partial),
        Ok(partial(&all, &[], &[]))
    );
    let lists_that_overlap = bound(&[&["ada"], &["ada", "grace"]]);
    for signers in [["ada", "grace"], ["grace", "ada"]] {
        assert_eq!(
            signed(&lists_that_overlap, &signers, Mode::Strict),
            Ok(Pass::TwoPerson)
        );
    }
    for mode in MODES {
        let both_in_the_first_list = bound(&[&["ada", "lin"], &["grace"]]);
        assert_eq!(
            signed(&both_in_the_first_list, &["ada", "lin"], mode),
            Err(uncovered("approver"))
        );
        let both_in_the_second_list = bound(&[&["grace"], &["ada", "lin"]]);
        assert_eq!(
            signed(&both_in_the_second_list, &["lin", "ada"], mode),
            Err(uncovered("escalation_owner"))
        );
        assert_eq!(
            signed(&lists_that_overlap, &["ada", "ada"], mode),
            Err(format!("step 9 is signed by [ada, ada], {COUNTED}"))
        );
        let one_handle_in_two_spellings = bound(&[&["ada"], &["Ada", "grace"]]);
        assert_eq!(
            signed(&one_handle_in_two_spellings, &["ada", "Ada"], mode),
            Err(format!("step 9 is signed by [ada, Ada], {COUNTED}"))
        );
    }
    let near = [["Ada", "grace "], ["ad", "{grace}"], [" ada", "race"]];
    for (pair, mode) in near.iter().flat_map(|pair| MODES.map(|mode| (pair, mode))) {
        let refusals = signed(&apart, pair, mode).expect_err("no listed name");
        let line = |name: &&str| format!("step 9: the signer `{name}` {UNLISTED}");
        assert_eq!(
            refusals,
            pair.iter().map(line).collect::<Vec<_>>().join("\n")
        );
    }
    for (signers, mode) in [&["ada"][..], &["ada", "ada"], &["ada", "grace", "ada"]]
        .iter()
        .flat_map(|signers| MODES.map(|mode| (signers, mode)))
    {
        let counted = signed(&apart, signers, mode).expect_err("no two different persons");
        let by = signers.join(", ");
        assert_eq!(counted, format!("step 9 is signed by [{by}], {COUNTED}"));
    }
    a_word_of_the_runbook_and_an_agent_sign_nothing(&apart);
}

fn a_word_of_the_runbook_and_an_agent_sign_nothing(apart: &Operator) {
    let both =
        |record: &mut Record| sign_with_the_blocked_step_5_holding(record, &["ada", "grace"]);
    let with = |words: &str| {
        let text = RUNBOOK.replace(
            "`{approver}` rechecks the",
            &format!("`{{approver}}` rechecks, {words}, the"),
        );
        assert_ne!(text, RUNBOOK);
        text
    };
    let commands = with("by `Resume` or `Hold`");
    for (operator, reason) in [(Some(apart), UNLISTED), (None, UNBOUND)] {
        for mode in MODES {
            let refusals = held(&commands, operator, mode, |record| {
                sign_with_the_blocked_step_5_holding(record, &["Resume", "Hold"])
            });
            let lines =
                ["Resume", "Hold"].map(|word| format!("step 9: the signer `{word}` {reason}"));
            assert_eq!(refusals, Err(lines.join("\n")));
        }
    }
    assert_eq!(
        held(&commands, Some(apart), Mode::Strict, both),
        Ok(Pass::TwoPerson)
    );
    let phrase = with("by a command that reads `TBD - BLOCKS EXECUTION`");
    assert_eq!(
        held(&phrase, Some(apart), Mode::Strict, both),
        Ok(Pass::TwoPerson)
    );
    assert_eq!(judged(&phrase, Mode::Strict, |_| {}), Ok(Pass::HandedOver));
    let agent = format!("step 9: the signer `relay-agent` {UNLISTED}");
    let three = format!("step 9 is signed by [ada, grace, relay-agent], {COUNTED}");
    let placed: [(&[&str], String); 3] = [
        (&["relay-agent", "ada"], agent.clone()),
        (&["ada", "relay-agent"], agent.clone()),
        (
            &["ada", "grace", "relay-agent"],
            format!("{agent}\n{three}"),
        ),
    ];
    for (signers, lines) in placed {
        for mode in MODES {
            assert_eq!(signed(apart, signers, mode), Err(lines.clone()));
        }
    }
    let three_slots = with("as `{oncall}` watches");
    let wide = bound(&[&["ada"], &["grace"], &["lin"]]);
    let refused = held(&three_slots, Some(&wide), Mode::Strict, |record| {
        both(record);
        marked(record).handed_to = named(&["escalation_owner", "approver", "oncall"]);
    });
    let count = "step 9's Action item names 3 role slots, and two persons sign for two";
    assert_eq!(refused, Err(count.to_owned()));
    let one_slot = RUNBOOK.replace("`{approver}` rechecks the", "that role rechecks the");
    assert_ne!(one_slot, RUNBOOK);
    let pair = bound(&[&["ada", "grace"]]);
    let refused = held(&one_slot, Some(&pair), Mode::Strict, |record| {
        both(record);
        marked(record).handed_to = named(&["escalation_owner"]);
    });
    let count = "step 9's Action item names 1 role slots, and two persons sign for two";
    assert_eq!(refused, Err(count.to_owned()));
    let agents = |count: usize| -> Vec<String> {
        (0..count).map(|index| format!("agent-{index}")).collect()
    };
    let crowd = |count: usize, mode: Mode| {
        let sign = |record: &mut Record| {
            sign_with_the_blocked_step_5_holding(record, &[]);
            marked(record).signed_by = agents(count);
        };
        judged(RUNBOOK, mode, sign).expect_err("no agent signs")
    };
    let eleven = crowd(11, Mode::Partial);
    let lines: Vec<&str> = eleven.lines().collect();
    assert_eq!(lines.len(), 10, "{eleven}");
    assert_eq!(
        lines[8..],
        [
            "step 9: 3 more signers are no such persons",
            "step 9 is signed by 11 names, and two different persons sign it or none does",
        ]
    );
    let (eight, nine) = (crowd(8, Mode::Strict), crowd(9, Mode::Strict));
    let lines: Vec<&str> = eight.lines().collect();
    let listed = format!("step 9 is signed by [{}], {COUNTED}", agents(8).join(", "));
    assert_eq!((lines.len(), lines[8]), (9, listed.as_str()), "{eight}");
    let lines: Vec<&str> = nine.lines().collect();
    assert_eq!(lines.len(), 10, "{nine}");
    assert_eq!(lines[7], format!("step 9: the signer `agent-7` {UNBOUND}"));
    assert!(lines[8].starts_with("step 9: 1 more signer"), "{nine}");
    assert_eq!(lines[9], format!("step 9 is signed by 9 names, {COUNTED}"));
    let slots =
        |record: &mut Record| marked(record).handed_to = named(&["{approver}", "escalation_owner"]);
    assert_eq!(judged(RUNBOOK, Mode::Strict, slots), Ok(Pass::HandedOver));
}

#[test]
fn the_marked_step_is_signed_by_no_one_while_a_step_ahead_is_not_closed_or_reads_blocked() {
    let apart = bound(&[&["ada"], &["grace"]]);
    let early = |mode, signers: &[&str]| {
        held(RUNBOOK, Some(&apart), mode, |record| {
            sign_with_the_blocked_step_5_holding(record, signers);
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
    let one = early(Mode::Partial, &["ada"]).expect_err("one signer, and early");
    assert_eq!(one, format!("step 9 is signed by [ada], {COUNTED}\n{line}"));
    let agent = early(Mode::Partial, &["ada", "relay-agent"]).expect_err("an agent, and early");
    let by_name = format!("step 9: the signer `relay-agent` {UNLISTED}");
    assert_eq!(agent, format!("{by_name}\n{line}"));
    assert_eq!(
        early(Mode::Partial, &[]),
        Ok(partial(&[1, 4, 5, 6, 7], &[2], &[3, 8]))
    );
    type Change = fn(&mut Record);
    let kinds: [(Change, &str); 4] = [
        (|record| record.steps[1].result = "part".into(), "2"),
        (|record| record.steps[2].result = "open".into(), "3"),
        (|record| record.steps.truncate(7), "8"),
        (
            |record| {
                record.steps[2].result = "open".into();
                record.steps[4].result = "part".into();
            },
            "3, 5",
        ),
    ];
    for (change, steps) in kinds {
        let alone = held(RUNBOOK, Some(&apart), Mode::Partial, |record| {
            sign_with_the_blocked_step_5_holding(record, &["ada", "grace"]);
            change(record);
        });
        let line = format!("step 9 is signed while steps ahead of it are not closed: {steps}");
        assert_eq!(alone, Err(line));
    }
    let sign = |record: &mut Record| marked(record).signed_by = named(&["ada", "grace"]);
    for mode in MODES {
        let over = held(RUNBOOK, Some(&apart), mode, sign);
        let blocked = "step 9 is signed while steps ahead of it read `blocked`: 5";
        assert_eq!(over, Err(blocked.to_owned()));
        let two = held(RUNBOOK, Some(&apart), mode, |record| {
            sign(record);
            record.steps[6].result = "blocked".into();
        });
        assert_eq!(two, Err(format!("{blocked}, 7")));
    }
    assert_eq!(
        held(RUNBOOK, Some(&apart), Mode::Strict, |_| {}),
        Ok(Pass::HandedOver)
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
