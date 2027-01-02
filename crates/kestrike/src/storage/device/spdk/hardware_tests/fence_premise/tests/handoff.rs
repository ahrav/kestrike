//! The issuer's word to the holder, without hardware: a run of both sides over one rig, in which the holder
//! starts a trial behind its first only behind the issuer's word on the trial before it, and what a holder
//! makes of a word of another run, seed or trial and of a file that holds no whole word.
//!
//! Both sides run in one thread. The holder's clock lets the issuer play between two of the holder's turns: once
//! the holder holds, has said `READY` and has writes at the device, the issuer keeps those writes at the device,
//! runs its whole trial over the rig's own clock, and the script then ends the kept writes with the preempt's
//! abort status, as the fence would. The two sides' record directory is one, so the issuer's word file stands
//! where the holder looks for it.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::hex;
use super::super::handoff::{Handoff, look};
use super::super::issue::{close, fence, recorded};
use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::record::{Handed, Record};
use super::super::reserve::Steps;
use super::super::session::{Inputs, Side, admitted, holding, limits, pair, take};
use super::super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::fencing::{change_between_two_scans, fenced};
use super::{MS, PLAN, Rig, Stepped, beside, identity, record_in, remove_made, status};
use crate::bind::HeldDirectory;
use crate::bind::record_step::{RecordStep, Scripted, scripted_run};
use crate::failover::evidence::{PREEMPT_ABORTED, Registrant};
use crate::host::fencer::Release;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::gate_fixture::Reserving;

/// The holder's clock in a run of both sides: each turn lets the issuer play and then turns the rig's clock, so
/// the issuer finds the writes the holder's last round handed the device before the device runs them.
struct Paired<'a> {
    clock: &'a Stepped,
    play: RefCell<Box<dyn FnMut() + 'a>>,
}

impl Pace for Paired<'_> {
    fn now(&self) -> u64 {
        self.clock.now()
    }

    fn turn(&self) {
        (self.play.borrow_mut())();
        self.clock.turn();
    }
}

/// What a run of both sides over one rig left.
struct Ran {
    /// The lines of the holder's record, and of the issuer's.
    holder: Vec<Value>,
    issuer: Vec<Value>,
    /// Whether the holder's side and the issuer's ended at status 0.
    clean: [bool; 2],
    /// The reservation commands the holder sent, each as whether it is a Report.
    sent: Vec<bool>,
    /// Each word file of the record directory by its name, with its bytes.
    words: Vec<(String, Vec<u8>)>,
    /// The holder's nonce and the issuer's.
    nonces: [u64; 2],
    said: String,
}

/// The word files of the rig's record directory, in the order of their names.
fn words(rig: &Rig) -> Vec<(String, Vec<u8>)> {
    let named = |entry: std::io::Result<std::fs::DirEntry>| {
        let name = entry.ok()?.file_name().into_string().ok()?;
        let bytes = std::fs::read(rig.dir.join(&name)).ok()?;
        name.contains(".word-").then_some((name, bytes))
    };
    let listed = std::fs::read_dir(&rig.dir).unwrap();
    let mut words: Vec<(String, Vec<u8>)> = listed.filter_map(named).collect();
    words.sort();
    words
}

/// A run of two trials of both sides over one rig, the holder looking for a word through the margin `margin`.
/// `spoil` is called ahead of each of the issuer's trials, with the rig, the issuer's side and the trial, and
/// sets what that trial is to meet. The issuer plays its trial `t` once the holder holds with the issuer's row
/// absent, has said `READY` for `t` and has writes at the device: those writes are kept at the device through
/// the issuer's trial and its record, and then end with the preempt's abort status. An issuer that read a
/// landing or a failure plays no further trial. Neither side takes its closing scans here.
fn ran(margin: u64, spoil: impl Fn(&Rig, &Side<'_>, u32)) -> Ran {
    const TRIALS: u32 = 2;
    let (rig, [holder, issuer]) = Rig::new();
    let mut issuing = rig.side(2, 7, PLAN);
    issuing.inputs.trials = TRIALS;
    let inputs = Inputs {
        word: margin,
        ..issuing.inputs.clone()
    };
    let nonce = issuing.nonce;
    let state = RefCell::new((issuing, Some(issuer), 0));
    let play = || {
        let mut state = state.borrow_mut();
        let (side, disk, next) = &mut *state;
        let held = {
            let registry = rig.registry.borrow();
            let holds = |role: u8| registry.entries.iter().any(|row| row.pair == pair(role));
            holds(1) && !holds(2)
        };
        let ready = rig.said().contains(&format!("READY other-keys {next}\n"));
        let device = &rig.pace.devices[0];
        let kept = device.ready(Stage::Execute);
        if *next >= TRIALS || !held || !ready || kept.is_empty() {
            return;
        }
        kept.iter().for_each(|token| device.hold(*token));
        spoil(&rig, side, *next);
        let driver = disk
            .take()
            .expect("each trial hands the issuer's driver back");
        // SAFETY: as for `fenced` in the fencing cases; no read of these runs' scans fails, so the double and the rig's controls hold no read of a failed scan.
        let (released, trial) = unsafe { fence(side, driver, &rig.arenas[1], *next, pair(1)) };
        let (word, _) = recorded(side, &trial);
        if let Release::Driver(driver) = released {
            *disk = Some(driver);
        }
        for token in kept {
            device.fault(token, Fault::Status(status(PREEMPT_ABORTED)));
            device.release(token);
        }
        *next = if word.stops() { TRIALS } else { *next + 1 };
    };
    let paired = Paired {
        clock: &rig.pace,
        play: RefCell::new(Box::new(play)),
    };
    let (steps, about) = (
        Steps::new(pair(1), limits(), &paired),
        ("boot", &[("holder", pair(1))][..]),
    );
    let lines = Box::new(rig.lines.clone());
    let mut writing = Side::open((Form::OtherKeys, "holder"), inputs, steps, about, lines);
    let mut table = rig.table(holder, 2);
    let owed = holding(&mut writing, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(
        owed.is_none(),
        "every command of the holder has its terminal"
    );
    let clean = [writing.end(), state.borrow_mut().0.end()];
    let registry = rig.registry.borrow();
    let sent = registry.log.iter().zip(&registry.issuers);
    let sent = sent.filter(|(_, by)| **by == pair(1));
    Ran {
        holder: rig.record("holder").1,
        issuer: rig.record("issuer").1,
        clean,
        sent: sent.map(|(command, _)| command.is_report()).collect(),
        words: words(&rig),
        nonces: [writing.nonce, nonce],
        said: rig.said(),
    }
}

/// The holder's `unadmitted` line of `record`, behind its first trial's line: the trial it names, why, and its
/// time behind the first trial's meeting and the window.
fn unadmitted(record: &[Value]) -> (Value, String, u64) {
    let [_, first, unadmitted, _] = record else {
        panic!("a header, one trial, an unadmitted line and an end: {record:?}");
    };
    let met = first["writes"]["fence_met"]["at"].as_u64();
    let line = &unadmitted["unadmitted"];
    let at = line["clocks"]["monotonic_ns"].as_u64();
    let behind = at.expect("the line's time") - met.expect("the meeting") - PLAN.0;
    let why = line["why"].as_str().expect("why the trial is not started");
    (line["trial"].clone(), why.to_owned(), behind)
}

/// What an `unadmitted` line says where `others` files under the trial's name held no word, through a margin of
/// `margin` milliseconds.
fn no_word(margin: u64, others: usize) -> String {
    format!(
        "no word of the issuer on trial 0 for this run stood in the record directory {margin} ms behind the \
         window's end; {others} files under that trial's name held none"
    )
}

/// An issuer that read a landing at trial 0 hands no word, and the holder starts no trial behind its first. A
/// block lands between two of the issuer's scans, so the issuer's trial reads `landing`: it saves no word file,
/// says no `WORD` and writes no `handoff` line. The holder's trial reads `counted`, since the fence aborted its
/// writes. It then looks for the word through its margin and takes no step: it has sent the four commands of
/// its one take and none behind them, its record holds one `unadmitted` line that names trial 1 and why, a
/// look's 10 ms behind the margin's end, and its side ends at a status other than 0.
#[test]
fn an_issuer_that_read_a_landing_hands_no_word_and_the_holder_starts_no_further_trial() {
    let landed = ran(60_000 * MS, |rig, _, trial| {
        if trial == 0 {
            change_between_two_scans(rig, vec![0xa5; BLOCK]);
        }
    });
    assert_eq!(
        landed.sent,
        [true, false, false, true],
        "the holder sent a command behind its first trial"
    );
    let [_, read, _] = landed.issuer.as_slice() else {
        panic!("a header, one trial and an end: {:?}", landed.issuer);
    };
    assert_eq!(read["word"], json!("landing"));
    assert!(landed.words.is_empty(), "{:?}", landed.words);
    assert_eq!(landed.holder[1]["word"], json!("counted"));
    let stopped = (json!(1), no_word(60_000, 0), 60_010 * MS);
    assert_eq!(unadmitted(&landed.holder), stopped);
    assert_eq!(landed.clean, [false, false]);
    let said = &landed.said;
    let none = !said.contains("WORD ") && !said.contains("READY other-keys 1");
    let result = "\nRESULT other-keys counted=1 apart=0 landing=0 failure=0 record-sha256=";
    assert!(none && said.contains(result), "{said}");
}

/// An issuer that read a failure at trial 0 hands no word either. Its fence completes and its window is
/// scanned whole, but a link stands at the name of the window's last image, so the image is not saved and the
/// trial reads `failure`. The holder, whose trial reads `counted`, is not admitted to trial 1: no command
/// behind its one take, one `unadmitted` line, and a status other than 0.
#[test]
fn an_issuer_that_read_a_failure_hands_no_word_and_the_holder_starts_no_further_trial() {
    let failed = ran(60_000 * MS, |rig, issuing, trial| {
        if trial == 0 {
            let name = format!(
                "fence-premise.issuer.{:016x}.trial-0.last.image",
                issuing.nonce
            );
            std::os::unix::fs::symlink(rig.dir.join("elsewhere"), rig.dir.join(name)).unwrap();
        }
    });
    assert_eq!(
        failed.sent,
        [true, false, false, true],
        "the holder sent a command behind its first trial"
    );
    let [_, read, _] = failed.issuer.as_slice() else {
        panic!("a header, one trial and an end: {:?}", failed.issuer);
    };
    let unsaved = "the window's last image was not saved: AlreadyExists";
    assert_eq!(
        (&read["word"], &read["fault"]),
        (&json!("failure"), &json!(unsaved))
    );
    assert!(failed.words.is_empty(), "{:?}", failed.words);
    assert_eq!(failed.holder[1]["word"], json!("counted"));
    let stopped = (json!(1), no_word(60_000, 0), 60_010 * MS);
    assert_eq!(unadmitted(&failed.holder), stopped);
    assert_eq!(failed.clean, [false, false]);
}

/// The control: behind the issuer's clean word the holder takes its next trial as before. Both trials read
/// `counted` on both sides. Behind each trial the issuer saves its word as a file of the word's one line and a
/// newline, says the line, and writes a `handoff` line with the file's name and both clocks. The holder finds
/// trial 0's word at its first look, the window and five seconds behind its meeting, and writes an `admitted`
/// line with the word whole, the file's name and both clocks ahead of trial 1's first Report. It then takes the
/// reservation back by the hand-back. Behind trial 1, its last, it finds that trial's word ahead of its stop and
/// writes a `word_ahead_of_stop` line with it. The time from the word's save to the holder's admission reads
/// from the two lines, which stand here on the one clock of the rig.
#[test]
fn behind_the_issuers_word_on_the_trial_before_the_holder_takes_its_next_trial() {
    let ran = ran(60_000 * MS, |_, _, _| {});
    let [holder, issuer] = ran.nonces;
    let word = |trial: u32| {
        format!(
            "WORD other-keys {trial} seed=0x0000000000000007 holder={holder:#018x} issuer={issuer:#018x} \
             read=counted"
        )
    };
    let file = |trial: u32| format!("fence-premise.issuer.{issuer:016x}.word-{trial}");
    let saved = |trial: u32| (file(trial), format!("{}\n", word(trial)).into_bytes());
    assert_eq!(ran.words, [saved(0), saved(1)]);
    let [_, first, admitted, second, found, _] = ran.holder.as_slice() else {
        panic!(
            "a header, a trial, an admitted line, a trial, the word ahead of the stop and an end: {:?}",
            ran.holder
        );
    };
    assert_eq!(
        (
            &found["word_ahead_of_stop"]["trial"],
            &found["word_ahead_of_stop"]["word"]
        ),
        (&json!(1), &json!(word(1)))
    );
    assert_eq!(
        [&first["word"], &second["word"]],
        [&json!("counted"), &json!("counted")]
    );
    let met = first["writes"]["fence_met"]["at"].as_u64();
    let (line, clocks) = (&admitted["admitted"], &admitted["admitted"]["clocks"]);
    assert_eq!(
        (&line["trial"], &line["file"], &line["word"]),
        (&json!(1), &json!(file(0)), &json!(word(0)))
    );
    let stamp = clocks["monotonic_ns"].as_u64().expect("the line's time");
    assert_eq!(Some(stamp), met.map(|met| met + PLAN.0 + 5_000 * MS));
    assert!(clocks["realtime_ns"].is_string(), "{line}");
    let started = second["reports"][0]["at"].as_u64();
    assert!(Some(stamp) <= started, "{stamp} ahead of {started:?}");
    // The take of trial 0, then the hand-back of trial 1: a Report, a Register, the preempt and a Report.
    let taken = [true, false, false, true];
    assert_eq!(ran.sent, [taken, taken].concat());
    let [_, _, handed, _, last, _] = ran.issuer.as_slice() else {
        panic!(
            "a header, two trials, each with its handoff line, and an end: {:?}",
            ran.issuer
        );
    };
    let handoff = &handed["handoff"];
    let held = (
        &handoff["trial"],
        &handoff["file"],
        &handoff["word"],
        &handoff["withheld"],
    );
    let expected = (&json!(0), &json!(file(0)), &json!(word(0)), &json!(null));
    assert_eq!(held, expected);
    let saved_at = handoff["clocks"]["monotonic_ns"].as_u64();
    assert!(handoff["clocks"]["realtime_ns"].is_string(), "{handoff}");
    assert!(
        saved_at.is_some_and(|saved| saved < stamp),
        "{handoff} ahead of {line}"
    );
    assert_eq!(last["handoff"]["word"], json!(word(1)));
    assert_eq!(ran.clean, [true, true]);
    let said = &ran.said;
    let lines = said.contains(&format!("\n{}\n", word(0))) && said.contains("READY other-keys 1\n");
    assert!(lines, "{said}");
}

/// The holder's stop follows the issuer's word on its last trial, wherever the issuer saw its fence end. In a
/// run of one trial the holder's writes end with the preempt's abort status past the twentieth millisecond, as
/// the fence met them, and the issuer takes its steps only 5.6 seconds on: it sees its fence end more than five
/// seconds behind the holder's meeting, so its window is still open where the holder's wait of the window and
/// five seconds ends. The holder does not go on to its stop there. It looks for the word until the issuer has
/// scanned its window and saved it, and its record takes a `word_ahead_of_stop` line with that word whole. The
/// loop's return, behind which the case's stop writes its controller disable, and the holder's end line come no
/// earlier than the issuer's save, and both sides end at status 0.
#[test]
fn the_holders_stop_follows_the_issuers_word_where_its_fence_ended_late() {
    const LATE: u64 = 5_600 * MS;
    let (rig, [holder, issuer]) = Rig::new();
    let issuing = rig.side(2, 7, PLAN);
    let inputs = issuing.inputs.clone();
    let state = RefCell::new((issuing, Some(issuer)));
    let (device, mut met) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if now > 20 * MS && !met && ready.len() == 2 {
            met = true;
            for write in ready {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
        }
    });
    let play = || {
        let mut state = state.borrow_mut();
        let (side, disk) = &mut *state;
        let Some(driver) = disk.take_if(|_| rig.pace.now() >= LATE) else {
            return;
        };
        // SAFETY: as for `fenced` in the fencing cases; no read of this run's scans fails, and the case calls
        // neither the double nor the rig's controls of the issuer's device again.
        let (_, trial) = unsafe { fence(side, driver, &rig.arenas[1], 0, pair(1)) };
        assert_eq!(recorded(side, &trial), (Word::Counted, true));
    };
    let paired = Paired {
        clock: &rig.pace,
        play: RefCell::new(Box::new(play)),
    };
    let (steps, about) = (
        Steps::new(pair(1), limits(), &paired),
        ("boot", &[("holder", pair(1))][..]),
    );
    let lines = Box::new(rig.lines.clone());
    let mut writing = Side::open((Form::OtherKeys, "holder"), inputs, steps, about, lines);
    let mut table = rig.table(holder, 2);
    let owed = holding(&mut writing, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(
        owed.is_none(),
        "every command of the holder has its terminal"
    );
    let returned = rig.pace.now();
    let clean = [writing.end(), state.borrow_mut().0.end()];
    let (held, issued) = (rig.record("holder").1, rig.record("issuer").1);
    let time = |line: &Value| line["clocks"]["monotonic_ns"].as_u64();
    let handed = issued.iter().find_map(|line| time(&line["handoff"]));
    let Some(handed) = handed else {
        panic!(
            "the holder went on to its stop {} ms into the run, ahead of the issuer's fence and its word",
            returned / MS
        );
    };
    let met = held[1]["writes"]["fence_met"]["at"].as_u64();
    let met = met.expect("the holder's meeting");
    let fenced = issued[1]["fence"]["end"].as_u64().expect("the fence's end");
    assert!(
        fenced > met + 5_000 * MS && met + PLAN.0 + 5_000 * MS < handed,
        "the premise: a fence that ended at {fenced}, and a word saved at {handed}, behind {met}"
    );
    let [_, _, found, end] = held.as_slice() else {
        panic!("a header, one trial, the word ahead of the stop and an end: {held:?}");
    };
    let word = &found["word_ahead_of_stop"];
    assert_eq!(
        (&word["trial"], &word["word"]),
        (&json!(0), &issued[2]["handoff"]["word"])
    );
    let (found, ended) = (time(word), time(&end["end"]));
    assert!(
        found >= Some(handed) && ended >= found && returned >= handed,
        "the word found at {found:?} and the end at {ended:?}, behind the save at {handed}"
    );
    assert_eq!(clean, [true, true]);
}

/// A word on trial 0 of the run of seed 9 that lists `nonce` beside another run's nonce, from the issuer 0x15.
fn word_for(nonce: u64) -> Handoff {
    Handoff {
        trial: 0,
        seed: 9,
        holders: vec![7, nonce],
        issuer: 0x15,
        read: Word::Counted,
    }
}

/// The file a word stands in, under its issuer's name for trial 0: the word's line and a newline.
fn filed(word: &Handoff) -> (String, Vec<u8>) {
    let name = Handoff::file_name(word.issuer, 0);
    (name, format!("{}\n", word.line()).into_bytes())
}

/// Whether a holder of seed 9 whose trial 0 met its fence at the clock's start is admitted to trial 1 with
/// `files`, made for its nonce, in its record directory, through a margin of one second; and the line its
/// record took for it. The holder sends no command while it looks.
fn asked(files: impl Fn(u64) -> Vec<(String, Vec<u8>)>) -> (bool, Value) {
    let (rig, _) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    (side.inputs.trials, side.inputs.word) = (2, 1_000 * MS);
    for (name, bytes) in files(side.nonce) {
        std::fs::write(rig.dir.join(name), bytes).unwrap();
    }
    let may = admitted(&mut side, 0, 0);
    let sent = rig.registry.borrow().log.len();
    assert_eq!(sent, 0, "a holder that looks for a word sends no command");
    let line = rig.record("holder").1.pop().expect("the look's line");
    (may, line)
}

/// A word admits only the run and the trial it names, in a file that holds it whole under its issuer's name.
/// The control is a word on trial 0 that lists the holder's nonce: it admits. Each of these, alone in the
/// record directory under the name of trial 0's word, admits nothing and is counted as a file that held no
/// word: a word that lists other runs' nonces, a word of another seed, a word that names trial 1, a word under
/// another issuer's name, a word that reads `landing`, an empty file, a file cut short of its newline, a file
/// cut short inside its line, and a file of two lines. With no file at all the holder is not admitted either.
#[test]
fn a_word_of_another_run_seed_or_trial_and_a_file_with_no_whole_word_admit_nothing() {
    let (may, line) = asked(|nonce| vec![filed(&word_for(nonce))]);
    assert!(may, "the word of this run and trial admits: {line}");
    assert_eq!(line["admitted"]["trial"], json!(1));
    type Spoil = fn(Handoff) -> (String, Vec<u8>);
    let spoiled: [(&str, Spoil); 9] = [
        ("of another run", |word| {
            filed(&Handoff {
                holders: vec![7, word.holders[1] ^ 1],
                ..word
            })
        }),
        ("of another seed", |word| {
            filed(&Handoff { seed: 10, ..word })
        }),
        ("of another trial", |word| {
            filed(&Handoff { trial: 1, ..word })
        }),
        ("under another issuer's name", |word| {
            (Handoff::file_name(0x16, 0), filed(&word).1)
        }),
        ("that reads landing", |word| {
            filed(&Handoff {
                read: Word::Landing,
                ..word
            })
        }),
        ("that is empty", |word| (filed(&word).0, Vec::new())),
        ("cut short of its newline", |word| {
            let (name, whole) = filed(&word);
            (name, whole[..whole.len() - 1].to_vec())
        }),
        ("cut short inside its line", |word| {
            (filed(&word).0, filed(&word).1[..40].to_vec())
        }),
        ("of two lines", |word| {
            (filed(&word).0, [filed(&word).1, filed(&word).1].concat())
        }),
    ];
    for (what, spoil) in spoiled {
        let (may, line) = asked(|nonce| vec![spoil(word_for(nonce))]);
        assert!(!may, "a word {what} admitted the holder: {line}");
        let (trial, why) = (&line["unadmitted"]["trial"], &line["unadmitted"]["why"]);
        assert_eq!(
            (trial, why),
            (&json!(1), &json!(no_word(1_000, 1))),
            "{what}"
        );
        // The looks end at the first one behind the window of 40 ms and the margin of one second.
        let stamp = &line["unadmitted"]["clocks"]["monotonic_ns"];
        assert_eq!(*stamp, json!(1_050 * MS), "{what}");
    }
    let (may, line) = asked(|_| Vec::new());
    assert!(!may, "a holder with no word was admitted: {line}");
    assert_eq!(line["unadmitted"]["why"], json!(no_word(1_000, 0)));
}

/// One look reads entries of the directory it listed, whatever its name comes to name during the look. The
/// listed directory holds two files under the names of trial 0's word, each with no word. Behind the look's
/// first read the case gives the directory's name to another directory, which holds a word that admits under
/// the second name. The look reads the second file where it listed it: it finds no word and counts two files
/// that held none. A look that joined the directory's name with an entry's name for its read would take the
/// other directory's word for an entry of the directory it listed. The control is the look that follows: it
/// opens the name anew and finds the word in the directory the name names now, where it follows no link
/// that stands at a word's name: a linked file with a word that admits is counted as a file that held none. A
/// look at a name that names no directory finds nothing.
#[test]
fn a_look_reads_the_entries_of_the_directory_it_listed_whatever_its_name_names_since() {
    let base = crate::bind::fixture::temp_base();
    let own = crate::scratch::own_dir(&base, "fence-premise-look", 0o700);
    let (dir, other) = (own.join("record"), own.join("other"));
    let (run, word) = ((7, 0x5eed), |issuer| Handoff {
        trial: 0,
        seed: 7,
        holders: vec![0x5eed],
        issuer,
        read: Word::Counted,
    });
    let [first, second] = [1, 2].map(|issuer| Handoff::file_name(issuer, 0));
    for made in [&dir, &other] {
        std::fs::create_dir(made).unwrap();
    }
    std::fs::write(dir.join(&first), "").unwrap();
    std::fs::write(dir.join(&second), "").unwrap();
    std::fs::write(other.join(&second), format!("{}\n", word(2).line())).unwrap();
    // The other directory also holds a link under a third word's name, to a file with a word that admits.
    let third = Handoff::file_name(3, 0);
    std::fs::write(own.join("elsewhere"), format!("{}\n", word(3).line())).unwrap();
    std::os::unix::fs::symlink("../elsewhere", other.join(&third)).unwrap();
    let (listed, stands_in) = (dir.clone(), other.clone());
    crate::bind::PINNED.set(Some(Box::new(move || {
        std::fs::rename(&listed, beside(&listed, "-listed")).unwrap();
        std::fs::rename(&stands_in, &listed).unwrap();
    })));
    let looked = look(&dir, run, 0);
    let exchanged = crate::bind::PINNED.take().is_none();
    let again = look(&dir, run, 0);
    let absent = look(&own.join("absent"), run, 0);
    std::fs::remove_dir_all(&own).unwrap();
    assert!(
        exchanged,
        "the premise: the name was given away behind a read of the look"
    );
    assert_eq!(
        (looked.word, looked.others),
        (None, 2),
        "the look read the files of the directory it listed"
    );
    assert_eq!(
        (again.word, again.others),
        (Some((second, word(2))), 1),
        "the next look opens the name anew, and follows no link at a word's name"
    );
    assert_eq!(
        (absent.word, absent.others),
        (None, 0),
        "a name that names no directory holds no word"
    );
}

/// A file that holds no whole word is no word, and it is read again at each look: an empty file stands under
/// the word's name from the start, and 300 ms later the whole word is renamed into its place, as the cell puts
/// a copied file. The holder is admitted at the look that follows, with the word whole.
#[test]
fn a_file_with_no_whole_word_is_read_again_at_each_look_until_the_word_stands() {
    let (rig, _) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    (side.inputs.trials, side.inputs.word) = (2, 1_000 * MS);
    let word = word_for(side.nonce);
    let (name, bytes) = filed(&word);
    let (standing, staged) = (rig.dir.join(name), rig.dir.join("staged"));
    std::fs::write(&standing, b"").unwrap();
    std::fs::write(&staged, bytes).unwrap();
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        if now == 300 * MS {
            std::fs::rename(&staged, &standing).unwrap();
        }
    });
    assert!(admitted(&mut side, 0, 0), "the whole word admits");
    let line = rig.record("holder").1.pop().expect("the look's line");
    let admitted = &line["admitted"];
    assert_eq!(
        (&admitted["clocks"]["monotonic_ns"], &admitted["word"]),
        (&json!(300 * MS), &json!(word.line()))
    );
}

/// A word whose `admitted` line the record's file refuses admits no trial. The word of this run and trial
/// stands in the record directory, and the record's file refuses the line: its write, over a file open for
/// reading alone, or its sync, over a pipe that takes the write. Either way the admission is false, the record
/// names its file's refusal, the holder has sent no command, the record's own file holds its header alone, and
/// the side ends at a status other than 0.
#[test]
fn a_word_whose_admitted_line_the_records_file_refuses_admits_no_trial() {
    let (reader, writer) = std::io::pipe().unwrap();
    let unsynced = std::fs::File::from(std::os::fd::OwnedFd::from(writer));
    let unwritten = std::fs::File::open("/dev/null").unwrap();
    for (what, refusing) in [("write", unwritten), ("sync", unsynced)] {
        let (rig, _) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        (side.inputs.trials, side.inputs.word) = (2, 1_000 * MS);
        let (name, bytes) = filed(&word_for(side.nonce));
        std::fs::write(rig.dir.join(name), bytes).unwrap();
        side.record.file = refusing;
        assert!(
            !admitted(&mut side, 0, 0),
            "a word admitted behind a refused {what} of its line"
        );
        let refused = side.record.refused().expect("the file's refusal");
        let file = refused.starts_with("the record's file refused a line of ");
        assert!(file, "{what}: {refused}");
        let sent = rig.registry.borrow().log.len();
        assert_eq!(sent, 0, "{what}: the holder sent a command");
        assert!(!side.end(), "{what}: a refused line ends the side unclean");
        let (text, _) = rig.record("holder");
        assert_eq!(text.lines().count(), 1, "{what}: {text}");
    }
    drop(reader);
}

/// The holder's loop starts no trial behind an `admitted` line its record refused. Of a run of two trials the
/// first fence is scripted, with the issuer's word on trial 0 in the record directory, and the record's file
/// refuses every line from behind trial 0's own: its descriptor is pointed at a file open for reading alone
/// once that line stands. The holder finds the word and cannot record it, so it starts no trial 1: it has sent
/// the four commands of its one take and none behind them, it says no `READY` for trial 1, its record holds
/// its header and trial 0's line, and its side ends at a status other than 0 with the file's refusal.
#[test]
fn the_holder_starts_no_trial_behind_an_admitted_line_its_record_refused() {
    use std::os::fd::AsRawFd;
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.inputs.trials = 2;
    let mut table = rig.table(holder, 2);
    let (device, registry) = (rig.pace.devices[0].clone(), Rc::clone(&rig.registry));
    let (name, bytes) = filed(&word_for(side.nonce));
    let mut word = Some((rig.dir.join(name), bytes));
    let record = format!("fence-premise.holder.{:016x}.jsonl", side.nonce);
    let (record, descriptor) = (rig.dir.join(record), side.record.file.as_raw_fd());
    let (refusing, mut repointed) = (std::fs::File::open("/dev/null").unwrap(), false);
    let mut fences = [20 * MS, 5_100 * MS].into_iter().peekable();
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if fences.peek().is_some_and(|at| now > *at) && !ready.is_empty() {
            fences.next();
            for write in ready {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            let issuer = Registrant {
                cntlid: 2,
                pair: pair(2),
                holder: true,
            };
            let mut fenced = registry.borrow_mut();
            (fenced.entries, fenced.rtype) = (vec![issuer], 2);
            if let Some((file, line)) = word.take() {
                std::fs::write(file, line).unwrap();
            }
        }
        let written = std::fs::read(&record).unwrap();
        if !repointed && written.iter().filter(|byte| **byte == b'\n').count() == 2 {
            // SAFETY: both descriptors are open, and `dup2` only repoints the record's descriptor, which the
            // side's record goes on to own.
            let placed = unsafe { libc::dup2(refusing.as_raw_fd(), descriptor) };
            assert_eq!(placed, descriptor);
            repointed = true;
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(
        owed.is_none(),
        "every command of the trial has its terminal"
    );
    let sent = rig.registry.borrow().log.len();
    assert_eq!(
        sent, 4,
        "the holder sent a command behind the line its record refused"
    );
    let refused = side.record.refused().expect("the file's refusal");
    let file = refused.starts_with("the record's file refused a line of ");
    assert!(file, "{refused}");
    assert!(!side.end(), "a refused line ends the side unclean");
    let (_, lines) = rig.record("holder");
    let [_, trial] = lines.as_slice() else {
        panic!("a header and trial 0's line: {lines:?}");
    };
    assert_eq!(
        (&trial["trial"], &trial["word"]),
        (&json!(0), &json!("counted"))
    );
    let said = rig.said();
    assert!(!said.contains("READY other-keys 1"), "{said}");
}

/// One block stamped for `trial` in the other keys' form by the run of `nonce`, as the volume's block `block`.
pub(super) fn stamped(nonce: u64, trial: u32, block: u64) -> Vec<u8> {
    let stamp = Stamp {
        form: Form::OtherKeys,
        nonce,
        trial,
        sequence: 0,
        block,
    };
    let mut bytes = vec![0; BLOCK];
    stamp.fill(&mut bytes);
    bytes
}

/// A trial whose last image holds no stamp of the trial has no word, and a word lists the runs whose stamps of
/// the trial the image holds. Over a holder that took the reservation and wrote nothing, the issuer's trial
/// reads `counted` and its `handoff` line holds the word withheld, with why: no file is saved and nothing is
/// said. With one block of the region stamped for trial 0 by another run and one stamped for trial 5, the word
/// lists that run's nonce alone.
#[test]
fn a_word_lists_the_runs_whose_stamps_of_the_trial_the_last_image_holds_and_none_leaves_no_word() {
    for listed in [None, Some(0x5eed_u64)] {
        let (rig, [holder, issuer]) = Rig::new();
        let (mut writing, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
        let mut table = rig.table(holder, 1);
        take(&mut writing, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
        if let Some(nonce) = listed {
            // Blocks 5 and 6 of the volume lie in trial 0's region, which starts at block 4.
            let device = &rig.pace.devices[0];
            device.write_device(5 * BLOCK, &stamped(nonce, 0, 5));
            device.write_device(6 * BLOCK, &stamped(0xbad, 5, 6));
        }
        let (_, trial) = fenced(&rig, &mut issuing, issuer, 0);
        let handed = (Word::Counted, listed.is_some());
        assert_eq!(recorded(&mut issuing, &trial), handed);
        let (_, lines) = rig.record("issuer");
        let [_, _, handed] = lines.as_slice() else {
            panic!("a header, a trial and its handoff line: {lines:?}");
        };
        let line = &handed["handoff"];
        let Some(nonce) = listed else {
            let none = "the trial's last image holds no stamp of this form and trial";
            let held = (&line["word"], &line["file"], &line["withheld"]);
            assert_eq!(held, (&json!(null), &json!(null), &json!(none)));
            assert!(words(&rig).is_empty() && !rig.said().contains("WORD"));
            continue;
        };
        let word = Handoff {
            trial: 0,
            seed: 7,
            holders: vec![nonce],
            issuer: issuing.nonce,
            read: Word::Counted,
        };
        assert_eq!(line["word"], json!(word.line()));
        assert_eq!(words(&rig), [filed(&word)]);
        assert!(rig.said().ends_with(&format!("{}\n", word.line())));
    }
}

/// A word is saved only where nothing stands at its name. With a file there, the issuer's `handoff` line holds
/// the word withheld and why, the file stands as it was with no other file beside it, and nothing is said.
#[test]
fn a_word_is_saved_only_where_nothing_stands_at_its_name() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut writing, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut writing, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let device = &rig.pace.devices[0];
    device.write_device(5 * BLOCK, &stamped(0x5eed, 0, 5));
    let standing = Handoff::file_name(issuing.nonce, 0);
    std::fs::write(rig.dir.join(&standing), "another file\n").unwrap();
    let (_, trial) = fenced(&rig, &mut issuing, issuer, 0);
    assert_eq!(recorded(&mut issuing, &trial), (Word::Counted, false));
    let line = &rig.record("issuer").1[2]["handoff"];
    let unsaved = "the word's file was not saved: AlreadyExists";
    assert_eq!(
        (&line["word"], &line["file"], &line["withheld"]),
        (&json!(null), &json!(null), &json!(unsaved))
    );
    assert_eq!(words(&rig), [(standing, b"another file\n".to_vec())]);
    assert!(!rig.said().contains("WORD"), "{}", rig.said());
}

/// A directory moved to a sibling name, with an empty stand-in at its own name. The guard stands from the move
/// on, ahead of the stand-in's making, so a making that fails still gives the directory its name back. The drop
/// removes the stand-in only where the name still names the directory this guard made, by its device and
/// inode, and gives the moved directory its name back only where nothing stands at the name, on an unwind
/// too: behind it a rig's drop finds the directory the rig made, and a tree that came to stand at the name
/// since is neither removed nor written over.
struct Renamed<'r> {
    dir: &'r Path,
    moved: PathBuf,
    /// The stand-in this guard made, by its device and inode: none until its making returned.
    stand_in: Option<(u64, u64)>,
}

impl<'r> Renamed<'r> {
    fn swap(dir: &'r Path) -> Self {
        Self::swap_with(dir, |dir| std::fs::create_dir(dir))
    }

    /// [`swap`](Self::swap) with `make` as the stand-in's making.
    fn swap_with(dir: &'r Path, make: impl FnOnce(&Path) -> std::io::Result<()>) -> Self {
        let moved = beside(dir, "-moved");
        std::fs::rename(dir, &moved).unwrap();
        let mut renamed = Self {
            dir,
            moved,
            stand_in: None,
        };
        make(dir).unwrap();
        renamed.stand_in = identity(dir);
        renamed
    }
}

impl Drop for Renamed<'_> {
    fn drop(&mut self) {
        if let Some(made) = self.stand_in {
            remove_made(self.dir, made);
        }
        let names = HeldDirectory::containing(self.dir).ok();
        let names = names.zip(self.moved.file_name());
        if let Some(((above, name), moved)) = names {
            let _ = above.rename_noreplace(moved, name);
        }
    }
}

/// The guard of a moved directory stands from the move on, and its drop touches nothing but what it made.
/// In the first run the stand-in's making fails: the swap unwinds, and the directory has its name back. In the
/// second the stand-in is moved away behind the swap and another tree is put at the name: the drop removes
/// neither, the other tree stands whole with its file, and the moved directory stays under its sibling name,
/// since its own name is taken. A guard made behind both acts would leave the first run's directory moved, and
/// a drop that removed whatever stands at the name would remove the second run's other tree.
#[test]
fn a_moved_directorys_guard_restores_behind_a_failed_stand_in_and_removes_only_what_it_made() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let base = crate::bind::fixture::temp_base();
    let own = crate::scratch::own_dir(&base, "fence-premise-renamed", 0o700);
    let dir = own.join("record");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("line"), "the record's line").unwrap();
    let made = identity(&dir).expect("the case's directory");
    let refused = |_: &Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let swapped = catch_unwind(AssertUnwindSafe(|| drop(Renamed::swap_with(&dir, refused))));
    assert!(
        swapped.is_err(),
        "a stand-in that is not made fails the swap"
    );
    assert_eq!(
        identity(&dir),
        Some(made),
        "the directory has its name back behind a stand-in that was not made"
    );
    let away = Renamed::swap(&dir);
    let (stand_in, moved) = (beside(&dir, "-stand-in"), away.moved.clone());
    std::fs::rename(&dir, &stand_in).unwrap();
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("kept"), "another tree").unwrap();
    let other = identity(&dir).expect("the other tree");
    drop(away);
    let kept = std::fs::read_to_string(dir.join("kept"));
    assert_eq!(
        (identity(&dir), kept.ok().as_deref()),
        (Some(other), Some("another tree")),
        "the other tree stands whole at the name"
    );
    assert_eq!(identity(&moved), Some(made), "the moved directory stands");
    assert!(
        identity(&stand_in).is_some(),
        "the stand-in stands where it was moved"
    );
    std::fs::remove_dir_all(&own).unwrap();
}

/// A side's files stand in the directory it opened, and are synced and read back there, whatever the
/// directory's name names since. Two sides and a further opening hold a record directory, and its name is then
/// given to a stand-in directory that holds an entry at the issuer's word's name. A record is created through
/// the opening, and the issuer takes a counted trial over a block the holder's run stamped, hands its word and
/// takes its closing scan. Every directory sync of those steps is scripted to fail where it meets the
/// stand-in, and each must be reached: the record is created, the word is handed from the last image as the
/// side reads it back, with no `unsynced` line, and the closing scan is taken. The record, the image and the
/// word stand beside the sides' records in the opened directory, and the stand-in holds its one entry as it
/// was. The holder's look for a word is no part of this: each look opens the directory by its name.
#[test]
fn a_sides_files_stand_in_the_directory_it_opened_whatever_its_name_names_since() {
    let (rig, [holder, issuer]) = Rig::new();
    let names = |dir: &Path| {
        let listed = std::fs::read_dir(dir).unwrap();
        let name = |entry: std::io::Result<std::fs::DirEntry>| entry.unwrap().file_name();
        let mut names: Vec<String> = listed
            .map(|entry| name(entry).into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let opened = HeldDirectory::open(&rig.dir).unwrap();
    let (mut writing, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let away = Renamed::swap(&rig.dir);
    let (device, inode) = identity(&rig.dir).expect("the stand-in");
    let wrote = format!("fence-premise.holder.{:016x}", writing.nonce);
    let fenced_by = format!("fence-premise.issuer.{:016x}", issuing.nonce);
    let word = format!("{fenced_by}.word-0");
    std::fs::write(rig.dir.join(&word), "another's entry").unwrap();
    let by_name = Scripted::ErrnoOn {
        errno: libc::EIO,
        device,
        inode,
    };
    let syncs = [(RecordStep::DirectorySync, by_name); 3];
    let (handed, _) = scripted_run(
        &syncs,
        |_| {},
        || {
            let about = (Form::OtherKeys, "apart", 7);
            let lines = Box::new(rig.lines.clone());
            let created = Record::create((opened, &rig.dir), about, &json!({}), lines);
            drop(created.expect("the record is created and synced through the opening"));
            let mut table = rig.table(holder, 1);
            take(&mut writing, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
            let block = stamped(writing.nonce, 0, 5);
            rig.pace.devices[0].write_device(5 * BLOCK, &block);
            let (disk, mut trial) = fenced(&rig, &mut issuing, issuer, 0);
            let handed = recorded(&mut issuing, &trial);
            let (mut disk, scans) = (disk.expect("the issuer's driver"), trial.scans.take());
            // SAFETY: as for `fenced`; `close` scans nothing once a read of a scan failed.
            unsafe {
                close(
                    &mut issuing,
                    &mut disk,
                    &rig.arenas[1],
                    &[(0, scans.unwrap())],
                )
            };
            handed
        },
    );
    assert_eq!(handed, (Word::Counted, true), "the word is handed");
    let (_, lines) = record_in(&away.moved, "issuer");
    let closing = lines.last().expect("the closing line");
    let taken = (
        &closing["closing_scan"],
        &closing["word"],
        &closing["scans"]["failure"],
    );
    assert_eq!(taken, (&json!(0), &json!("counted"), &json!(null)));
    // The closing scan took one row, of no slot, over the region as the device holds it: nobody changed the
    // region behind the window's last image, so the row's digest is the digest of the device's own bytes.
    let rows = closing["scans"]["rows"].as_array();
    let [row] = rows.map_or(&[][..], Vec::as_slice) else {
        panic!("one closing row of trial 0: {closing}");
    };
    let region = rig.pace.devices[0].device(UNIT as usize, 4 * UNIT as usize);
    let unchanged = hex(&Sha256::digest(&region));
    assert_eq!(
        (&row[0], &row[3]),
        (&json!(null), &json!(unchanged)),
        "the closing row holds no slot and the digest of the region: {row}"
    );
    let unsynced = |line: &Value| line.get("unsynced").is_some();
    assert!(!lines.iter().any(unsynced), "{lines:?}");
    let made = vec![
        "fence-premise.apart.0000000000000007.jsonl".to_owned(),
        format!("{wrote}.jsonl"),
        format!("{fenced_by}.jsonl"),
        format!("{fenced_by}.trial-0.last.image"),
        word.clone(),
    ];
    assert_eq!(
        (names(&away.moved), names(&rig.dir)),
        (made, vec![word.clone()])
    );
    let kept = std::fs::read_to_string(rig.dir.join(&word));
    assert_eq!(kept.ok().as_deref(), Some("another's entry"));
}

/// An issuer's trial 0 that reads `counted` over a region that holds one block stamped for the trial by the
/// holder's run, with its line in the issuer's record and no hand-off made: the rig, the holder's side and the
/// issuer's, and the word the hand-off is to hand.
fn counted(rig: &Rig, [holder, issuer]: [Reserving; 2]) -> (Side<'_>, Side<'_>, Handoff) {
    let (mut writing, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut writing, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let device = &rig.pace.devices[0];
    device.write_device(5 * BLOCK, &stamped(writing.nonce, 0, 5));
    let (_, trial) = fenced(rig, &mut issuing, issuer, 0);
    assert_eq!(issuing.record.trial(&trial), Word::Counted);
    let word = Handoff {
        trial: 0,
        seed: 7,
        holders: vec![writing.nonce],
        issuer: issuing.nonce,
        read: Word::Counted,
    };
    (writing, issuing, word)
}

/// Whether the holder's look finds a word that admits it behind trial 0.
fn found(rig: &Rig, writing: &Side<'_>) -> bool {
    let own = (writing.inputs.seed, writing.nonce);
    look(&rig.dir, own, 0).word.is_some()
}

/// A word stands under its name only behind its `handoff` line. The record's file refuses that line, as the
/// hand-off of a trial that read `counted` writes it: the word's file is staged under a name of its own and
/// never given the word's, so the holder's look finds no word. Nothing is said, the hand-off fails the trial,
/// and the side ends at a status other than 0 with the file's refusal.
#[test]
fn a_word_whose_handoff_line_the_record_refused_stands_nowhere_and_is_not_said() {
    let (rig, doubles) = Rig::new();
    let (writing, mut issuing, word) = counted(&rig, doubles);
    issuing.record.file = std::fs::File::open("/dev/null").unwrap();
    let clocks = || json!({"monotonic_ns": 0});
    let handed = issuing.record.handoff(0, Ok(word.line()), clocks);
    assert_eq!(handed, Handed::Failed);
    let refused = issuing.record.refused().expect("the file's refusal");
    let file = refused.starts_with("the record's file refused a line of ");
    assert!(file, "{refused}");
    let staged = format!("{}.part", Handoff::file_name(issuing.nonce, 0));
    assert_eq!(words(&rig), [(staged, filed(&word).1)]);
    assert!(
        !found(&rig, &writing),
        "the holder finds a word the issuer's record does not hold"
    );
    assert!(!rig.said().contains("WORD"), "{}", rig.said());
    assert!(!issuing.end(), "a refused line ends the side unclean");
}

/// What stands at the word's name when the word is to take it is not replaced. A file, and then a link, comes
/// to stand at the name behind the hand-off's look at it and its staging, where the hand-off reads its clocks.
/// The rename that replaces nothing leaves it as it is: the record takes an `unpublished` line behind its
/// `handoff` line, with why, the trial reads `failure`, nothing is said, the holder's look finds no word, and
/// the side ends at a status other than 0.
#[test]
fn what_stands_at_the_words_name_when_the_word_takes_it_is_not_replaced() {
    for linked in [false, true] {
        let (rig, doubles) = Rig::new();
        let (writing, mut issuing, word) = counted(&rig, doubles);
        let standing = rig.dir.join(Handoff::file_name(issuing.nonce, 0));
        let planted = Cell::new(false);
        let clocks = || {
            if !planted.replace(true) {
                if linked {
                    std::os::unix::fs::symlink("elsewhere", &standing).unwrap();
                } else {
                    std::fs::write(&standing, "another file\n").unwrap();
                }
            }
            json!({"monotonic_ns": 0})
        };
        let handed = issuing.record.handoff(0, Ok(word.line()), clocks);
        assert_eq!(handed, Handed::Failed, "linked: {linked}");
        if linked {
            let target = std::fs::read_link(&standing).unwrap();
            assert_eq!(target, std::path::Path::new("elsewhere"));
        } else {
            assert_eq!(std::fs::read(&standing).unwrap(), b"another file\n");
        }
        let (_, lines) = rig.record("issuer");
        let [_, _, handoff, unpublished] = lines.as_slice() else {
            panic!("a header, a trial, its handoff line and an unpublished line: {lines:?}");
        };
        assert_eq!(handoff["handoff"]["word"], json!(word.line()));
        let line = &unpublished["unpublished"];
        let why = "the word's file was not put under its name: AlreadyExists";
        assert_eq!(
            (&line["trial"], &line["why"], &line["word"]),
            (&json!(0), &json!(why), &json!("failure"))
        );
        assert!(!found(&rig, &writing), "linked: {linked}");
        assert!(!rig.said().contains("WORD"), "{}", rig.said());
        assert!(!issuing.end(), "a failed hand-off ends the side unclean");
        let end = rig.record("issuer").1.pop().expect("the end line");
        let counts = json!(["counted=0", "apart=0", "landing=0", "failure=1"]);
        assert_eq!(end["counts"], counts, "linked: {linked}");
    }
}

/// A word that stands behind a failed directory sync is recorded as standing. The record directory loses its
/// read permission behind the word's staging, so the rename into it succeeds and the open for its sync is
/// refused: the record takes an `unsynced` line behind the `handoff` line that holds the word, the word's file
/// stands whole under its name, the word is said, the holder's look finds it, and the side ends at status 0.
/// Under credentials that read a directory of that mode the case makes no such failure and says so.
#[test]
fn a_word_that_stands_behind_a_failed_directory_sync_is_recorded_as_standing() {
    use std::os::unix::fs::PermissionsExt;
    let (rig, doubles) = Rig::new();
    let (writing, mut issuing, word) = counted(&rig, doubles);
    let mode = |bits: u32| {
        std::fs::set_permissions(&rig.dir, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    mode(0o300);
    let read = std::fs::read_dir(&rig.dir).is_ok();
    mode(0o700);
    if read {
        eprintln!("not run: these credentials read a directory of mode 0300");
        return;
    }
    let clocks = || {
        mode(0o300);
        json!({"monotonic_ns": 0})
    };
    let handed = issuing.record.handoff(0, Ok(word.line()), clocks);
    mode(0o700);
    assert_eq!(handed, Handed::Stands);
    let (_, lines) = rig.record("issuer");
    let [_, _, handoff, unsynced] = lines.as_slice() else {
        panic!("a header, a trial, its handoff line and an unsynced line: {lines:?}");
    };
    let (handoff, line) = (&handoff["handoff"], &unsynced["unsynced"]);
    let file = filed(&word).0;
    assert_eq!(
        (&handoff["word"], &handoff["file"], &handoff["withheld"]),
        (&json!(word.line()), &json!(file), &json!(null))
    );
    let why = "the word's file stands and its directory's sync failed: PermissionDenied";
    assert_eq!(
        (&line["trial"], &line["file"], &line["why"]),
        (&json!(0), &json!(file), &json!(why))
    );
    assert_eq!(words(&rig), [filed(&word)]);
    assert!(found(&rig, &writing), "the holder finds the word");
    assert!(rig.said().ends_with(&format!("{}\n", word.line())));
    assert!(
        issuing.end(),
        "a word that stands ends the side at status 0"
    );
}

/// An issuer whose record refused a line hands no word: it starts no further trial itself, so it admits the
/// holder to none. Its output refuses the trial's `TRIAL` line, and the trial, which reads `counted` over a
/// region that holds a stamp of the trial, leaves no word file and no `handoff` line.
#[test]
fn an_issuer_whose_record_refused_its_trials_line_hands_no_word() {
    let (rig, [holder, issuer]) = Rig::new();
    let (mut writing, mut issuing) = (rig.side(1, 7, PLAN), rig.side(2, 7, PLAN));
    let mut table = rig.table(holder, 1);
    take(&mut writing, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
    let device = &rig.pace.devices[0];
    device.write_device(5 * BLOCK, &stamped(0x5eed, 0, 5));
    let (_, trial) = fenced(&rig, &mut issuing, issuer, 0);
    rig.lines.1.set(Some("TRIAL"));
    assert_eq!(recorded(&mut issuing, &trial), (Word::Counted, false));
    assert!(issuing.record.refused().is_some(), "the output's refusal");
    let (text, lines) = rig.record("issuer");
    assert_eq!(lines.len(), 2, "a header and the trial's line: {text}");
    assert!(words(&rig).is_empty(), "{:?}", words(&rig));
}
