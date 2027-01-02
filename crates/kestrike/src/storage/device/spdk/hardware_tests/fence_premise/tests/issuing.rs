//! The issuer's loop over its trials, without hardware: which trial it starts behind which word, and which
//! closing scans it takes. Each case runs the loop of the hardware case over the issuer's host double, with the
//! holder's steps between two trials scripted as the table they leave.

use std::rc::Rc;

use serde_json::{Value, json};

use super::super::issue::issuing;
use super::super::reading::Trial;
use super::super::session::{pair, take};
use super::super::stamp::BLOCK;
use super::fencing::change_between_two_scans;
use super::handoff::stamped;
use super::{MS, PLAN, Rig};
use crate::failover::evidence::Registrant;
use crate::host::fencer::Release;
use crate::storage::gate_fixture::foreign;

/// What the issuer's loop over two trials left: its record's lines, whether its side ended at status 0, the
/// reservation commands the issuer sent, each as whether it is a Report, and what the sides said.
struct Looped {
    record: Vec<Value>,
    clean: bool,
    sent: Vec<bool>,
    said: String,
}

/// The issuer's loop over two trials on a table in which the holder holds, after `script` set what the trials
/// meet. Where `between` holds rows, the script puts them into the table two milliseconds ahead of the end of
/// trial 0's window, as the holder's steps between two trials would leave it: the window's scans read no table,
/// so trial 0 is as it was and trial 1's first Report shows those rows.
fn looped(between: Option<Vec<Registrant>>, script: impl FnOnce(&Rig)) -> Looped {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut holding, mut issuing_side) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    issuing_side.inputs.trials = 2;
    let mut table = rig.table(holder, 1);
    take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    script(&rig);
    if let Some(rows) = between {
        let registry = Rc::clone(&rig.registry);
        let (mut fenced_at, mut rows) = (None, Some(rows));
        let mut script = std::mem::replace(&mut *rig.pace.script.borrow_mut(), Box::new(|_| {}));
        *rig.pace.script.borrow_mut() = Box::new(move |now| {
            script(now);
            let holds = |row: &Registrant| row.holder && row.pair == pair(2);
            let fenced = registry.borrow().entries.iter().any(holds);
            if fenced
                && now >= *fenced_at.get_or_insert(now) + PLAN.0 - 2 * MS
                && let Some(rows) = rows.take()
            {
                registry.borrow_mut().entries = rows;
            }
        });
    }
    // SAFETY: as for `fenced` in the fencing cases: no read of these runs' scans fails, and behind the loop no case calls the double or the rig's controls again.
    let released = unsafe { issuing(&mut issuing_side, issuer, &rig.arenas[1], pair(1)) };
    assert!(
        matches!(released, Release::Driver(_)),
        "the loop hands its driver back"
    );
    let clean = issuing_side.end();
    let registry = rig.registry.borrow();
    let sent = registry.log.iter().zip(&registry.issuers);
    let sent = sent.filter(|(_, by)| **by == pair(2));
    Looped {
        record: rig.record("issuer").1,
        clean,
        sent: sent.map(|(command, _)| command.is_report()).collect(),
        said: rig.said(),
    }
}

/// The lines of `record` that hold the member `name`, each as that member.
pub(super) fn lines<'r>(record: &'r [Value], name: &str) -> Vec<&'r Value> {
    let held = record.iter().map(|line| &line[name]);
    held.filter(|member| !member.is_null()).collect()
}

pub(super) fn row(pair: crate::failover::evidence::Pair, holder: bool) -> Registrant {
    Registrant {
        cntlid: 9,
        pair,
        holder,
    }
}

/// One block of trial 0's region stamped for that trial by the run of nonce 0x5eed, so that the issuer's last
/// image of the region names a holder's run and the issuer hands its word on the trial.
fn stamp_trial_0(rig: &Rig) {
    let device = &rig.pace.devices[0];
    device.write_device(5 * BLOCK, &stamped(0x5eed, 0, 5));
}

/// An issuer whose first trial read a landing starts no further trial. A block lands between two scans of trial
/// 0 of two: the issuer has sent the four commands of that one trial, its first Report, its Register, its fence
/// and its confirming Report, and no command behind them. It hands no word, takes the closing scan of the one
/// trial's region while it still holds, and its side ends at a status other than 0.
#[test]
fn an_issuer_whose_trial_read_landing_starts_no_further_trial_and_takes_its_closing_scan() {
    let looped = looped(None, |rig| change_between_two_scans(rig, vec![0xa5; BLOCK]));
    assert_eq!(
        looped.sent,
        [true, false, false, true],
        "the issuer sent a command behind its landing"
    );
    let [_, trial, closing, end] = looped.record.as_slice() else {
        panic!(
            "a header, one trial, its closing scan and an end: {:?}",
            looped.record
        );
    };
    assert_eq!(
        (&trial["trial"], &trial["word"]),
        (&json!(0), &json!("landing"))
    );
    assert_eq!(
        (&closing["closing_scan"], &closing["word"]),
        (&json!(0), &json!("landing"))
    );
    assert_eq!(end["end"]["closing_scans"], json!(1));
    assert!(
        !looped.clean,
        "a landing ends the side at a status other than 0"
    );
    assert!(!looped.said.contains("WORD "), "{}", looped.said);
}

/// The control: behind a trial that read `counted`, with its word handed, the issuer goes on. Trial 0's region
/// holds a stamp of the trial, so the issuer hands its word on it, and the table reads the holder's pair
/// holding alone again ahead of trial 1, as the hand-back leaves it: the issuer fences a second time over a
/// table of its own, both trials read `counted`, each has its `handoff` line, the first with the word, and the
/// closing scans of both regions are taken behind the last trial, so the side ends at status 0 with no trial
/// unclosed.
#[test]
fn behind_a_counted_trial_the_issuer_fences_again_and_closes_every_trials_region() {
    let looped = looped(Some(vec![row(pair(1), true)]), stamp_trial_0);
    let trial = [true, false, false, true];
    assert_eq!(looped.sent, [trial, trial].concat());
    let record = &looped.record;
    assert_eq!(lines(record, "trial"), [&json!(0), &json!(1)]);
    assert_eq!(lines(record, "closing_scan"), [&json!(0), &json!(1)]);
    let handoffs = lines(record, "handoff");
    assert_eq!(handoffs.len(), 2);
    let word = handoffs[0]["word"].as_str().expect("trial 0's word");
    let handed = "WORD other-keys 0 seed=0x0000000000000007 holder=0x0000000000005eed issuer=0x";
    assert!(word.starts_with(handed), "{word}");
    assert!(looped.said.contains(word), "{}", looped.said);
    assert!(lines(record, "unadmitted").is_empty(), "{record:?}");
    let end = record.last().expect("the end line");
    assert_eq!(
        (&end["end"]["closing_scans"], &end["end"]["unclosed"]),
        (&json!(2), &json!([]))
    );
    assert_eq!(
        end["counts"],
        json!([
            "counted=0",
            "apart=0",
            "landing=0",
            "failure=0",
            "mixed=0",
            "counted-here=2"
        ])
    );
    assert!(looped.clean, "two counted trials end the side at status 0");
}

/// The issuer takes its closing scans only behind a last trial that took its scans. Trial 0 reads `counted`
/// and its word is handed; trial 1's first Report shows two holding pairs, so it fails with no fence and no
/// scan, and the issuer sends nothing behind that Report. No closing scan is taken, of trial 0's region either:
/// trial 0 keeps its word and its line and is counted as unclosed, under no word.
#[test]
fn behind_a_last_trial_that_took_no_scans_the_issuer_takes_no_closing_scan() {
    let two = vec![row(pair(1), true), row(foreign(), true)];
    let looped = looped(Some(two), stamp_trial_0);
    assert_eq!(looped.sent, [true, false, false, true, true]);
    let record = &looped.record;
    assert_eq!(lines(record, "trial"), [&json!(0), &json!(1)]);
    let words: Vec<&Value> = record.iter().map(|line| &line["word"]).collect();
    let words: Vec<&Value> = words.into_iter().filter(|word| !word.is_null()).collect();
    assert_eq!(words, [&json!("counted-here"), &json!("failure")]);
    assert!(lines(record, "closing_scan").is_empty(), "{record:?}");
    let end = record.last().expect("the end line");
    assert_eq!(
        (&end["end"]["closing_scans"], &end["end"]["unclosed"]),
        (&json!(0), &json!([0]))
    );
    let result = "\nRESULT other-keys counted=0 apart=0 landing=0 failure=1 mixed=0 counted-here=0 unclosed=1 record-sha256=";
    assert!(looped.said.contains(result), "{}", looped.said);
    assert!(!looped.clean);
}

/// Behind a word it did not hand on a trial that is not the last, the issuer fences no further trial, takes its
/// closing scans and ends at a status other than 0. Trial 0 of two reads `counted` over a region that holds no
/// stamp of the trial, so its word is withheld, and no holder takes the reservation back. The issuer has sent
/// the four commands of that one trial and none behind them: its record holds the trial, the `handoff` line
/// with why the word was withheld, an `unadmitted` line that names trial 1 and why, and the closing scan of
/// trial 0's region, and it says no `TRIAL` of trial 1. In the second run a block of trial 0's region changes
/// behind the window, once the issuer has said the trial's `TRIAL` line: the closing scan, taken while the
/// issuer still holds the reservation, reads it as a landing.
#[test]
fn behind_a_word_it_did_not_hand_the_issuer_fences_no_further_trial_and_takes_its_closing_scans() {
    for changed in [false, true] {
        let looped = looped(None, |rig| {
            if !changed {
                return;
            }
            let (said, device) = (Rc::clone(&rig.lines.0), rig.pace.devices[0].clone());
            let mut landed = false;
            *rig.pace.script.borrow_mut() = Box::new(move |_| {
                let said = String::from_utf8_lossy(&said.borrow()).contains("TRIAL other-keys 0 ");
                if said && !landed {
                    landed = true;
                    device.write_device(10 * BLOCK, &[0xa5; BLOCK]);
                }
            });
        });
        assert_eq!(
            looped.sent.len(),
            4,
            "the issuer sent a command behind the word it did not hand"
        );
        let record = &looped.record;
        let [_, trial, handoff, unadmitted, closing, end] = record.as_slice() else {
            panic!(
                "a header, a trial, its handoff line, an unadmitted line, a closing scan and an end: \
                 {record:?}"
            );
        };
        let none = "the trial's last image holds no stamp of this form and trial";
        let held = (
            &trial["word"],
            &handoff["handoff"]["word"],
            &handoff["handoff"]["withheld"],
        );
        assert_eq!(held, (&json!("counted-here"), &json!(null), &json!(none)));
        let why =
            "the issuer handed no word on trial 0, and the holder starts no trial without one";
        let stopped = &unadmitted["unadmitted"];
        assert_eq!(
            (&stopped["trial"], &stopped["why"]),
            (&json!(1), &json!(why))
        );
        let (word, counts) = match changed {
            true => (
                "landing",
                [
                    "counted=0",
                    "apart=0",
                    "landing=1",
                    "failure=0",
                    "mixed=0",
                    "counted-here=0",
                ],
            ),
            false => (
                "counted-here",
                [
                    "counted=0",
                    "apart=0",
                    "landing=0",
                    "failure=0",
                    "mixed=0",
                    "counted-here=1",
                ],
            ),
        };
        assert_eq!(
            (&closing["closing_scan"], &closing["word"]),
            (&json!(0), &json!(word)),
            "changed: {changed}"
        );
        assert_eq!(
            (&end["end"]["closing_scans"], &end["counts"]),
            (&json!(1), &json!(counts))
        );
        assert!(
            !looped.clean,
            "a word that was not handed ends the side unclean"
        );
        let said = &looped.said;
        assert!(!said.contains("TRIAL other-keys 1"), "{said}");
        assert_eq!(
            said.contains("LANDING other-keys 0 block=10 "),
            changed,
            "{said}"
        );
    }
}
