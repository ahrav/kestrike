//! The reader's cases: records as bytes the cases state, read for their newest start with its phase and its
//! kept lines, for their newest end with what stands ahead of it and behind it, and for their children in
//! the record's order.

use std::fs;

use super::reader::{walked, within};
use super::record::Record;
use super::{
    EndLabel, Finished, Kept, RECORD_NAME, Reading, Run, Started, Waited, alone, newest, read, runs,
};
use crate::bind::fixture::temp_base;
use crate::failover::records::{NamedCheckpoint, VolumeId};
use crate::failover::report::{Ended, Phase, Withdrawal};
use crate::host::duties::NamedVersion;
use crate::host::link::Incarnation;

fn volume() -> VolumeId {
    VolumeId::new("vol-0a").unwrap()
}

/// A start of a line that states no digest: each record of these cases holds its `start` lines in the form
/// before the digest's field, which reads as a start whose digest is not stated.
fn start(incarnation: u64, at_us: u64, pid: u32) -> Started {
    Started {
        volume: volume(),
        incarnation: Incarnation::new(incarnation).unwrap(),
        at_us,
        pid,
        image: None,
    }
}

fn end(incarnation: u64, at_us: u64, waited: Waited, label: Option<Ended>) -> Finished {
    Finished {
        volume: volume(),
        incarnation: Incarnation::new(incarnation).unwrap(),
        at_us,
        waited,
        label: EndLabel::Known(label),
    }
}

/// The reading of a record whose newest start is `start` and whose newest end is `end`, with no status line
/// and no kept line of that start, no tenure that withdrew and no start that served.
fn reading(start: Option<Started>, end: Option<Finished>) -> Reading {
    Reading {
        start,
        phase: None,
        custody: false,
        lines: Vec::new(),
        end,
        withdrawal: None,
        served: false,
    }
}

/// Over a record with an end and a later start, the reader returns that start and that end with its exit
/// label: the newest of each by their order in the bytes. The record opens with the start and the end of an
/// earlier boot, whose incarnation and time are greater than those of every line behind them: the record
/// holds no mark between two boots' lines, so a reader that took the line with the greatest time or the
/// greatest incarnation would return that boot's lines. A line of another kind whose text holds the words of
/// an end, and the part of an end behind the last line feed, are no end. The `line` stands behind the newest
/// end, where no whole end follows it, so a reader that read the text of a `line` would return the stop that
/// text holds, and one that took the part behind the last line feed would return the end of incarnation
/// 1120. The `line` names the newest start, so it is that start's one kept line, with its text whole.
#[test]
fn the_reader_returns_the_newest_start_and_the_newest_end_with_its_exit_label() {
    let record = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=/bin/owner run\n",
        "end volume=vol-0a incarnation=9000 at_us=910000 exit=6 label=fault\n",
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=/bin/owner run --config c\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n",
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 started=none command=/bin/owner run\n",
        "line volume=vol-0a incarnation=1120 at_us=1140 text=end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=1120 at_us=2000 exit=0 label=stopped",
    );
    let found = read(record.as_bytes());
    let held = end(7, 120, Waited::Exit(4), Some(Ended::Held));
    let kept = Kept {
        at_us: 1140,
        text: b"end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped".to_vec(),
    };
    let newest = Reading {
        lines: vec![kept],
        ..reading(Some(start(1120, 1130, 43)), Some(held))
    };
    assert_eq!(found, newest);
    let printed = concat!(
        "start volume=vol-0a incarnation=1120 at_us=1130 pid=43 phase=none\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held withdrawal=none\n",
        "line volume=vol-0a incarnation=1120 at_us=1140 text=end volume=vol-0a incarnation=1120 at_us=1 exit=0 label=stopped\n",
    );
    assert_eq!(found.to_string(), printed);
}

/// Over a record with an end and a later start that reached `Serving`, the reader returns that end with its
/// label and says that a start behind it served, with the phase that start's last status states. A start
/// behind the end that published `Starting` alone did not serve, and neither did one whose `Serving` status
/// stands ahead of the end. A reader that counted every `Serving` line of the record would say that the
/// ended child's successor served.
#[test]
fn over_an_end_and_a_later_start_that_reached_serving_the_reader_says_that_start_served() {
    let ended = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=101 phase=Starting\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n",
    );
    let rerun = Some(end(7, 120, Waited::Exit(3), Some(Ended::Rerun)));
    let alone = read(ended.as_bytes());
    assert_eq!((alone.end, alone.served), (rerun.clone(), false));
    assert_eq!(alone.phase, Some(Phase::Serving));

    let restarted = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Starting\n",
    );
    let starting = read(format!("{ended}{restarted}").as_bytes());
    assert_eq!((starting.end, starting.served), (rerun.clone(), false));
    assert_eq!(starting.phase, Some(Phase::Starting));

    let serving = "status volume=vol-0a incarnation=1130 at_us=1190 phase=Serving\n";
    let served = read(format!("{ended}{restarted}{serving}").as_bytes());
    let whole = Reading {
        phase: Some(Phase::Serving),
        served: true,
        ..reading(Some(start(1130, 1131, 43)), rerun.clone())
    };
    assert_eq!(served, whole);
    let printed = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 phase=Serving\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun withdrawal=none\n",
    );
    assert_eq!(served.to_string(), printed);
    // A status behind the end that names the ended child is no status of a start behind the end.
    let stray = "status volume=vol-0a incarnation=7 at_us=125 phase=Serving\n";
    let strayed = read(format!("{ended}{stray}").as_bytes());
    assert_eq!((strayed.end, strayed.served), (rerun, false));
}

/// Over a record with no end the reader returns none, with what the record's starts reached, and over no
/// bytes neither a start nor an end.
#[test]
fn the_reader_returns_no_end_for_a_record_that_holds_none() {
    let record = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=101 phase=Starting\n",
    );
    let started = read(record.as_bytes());
    let starting = Reading {
        phase: Some(Phase::Starting),
        ..reading(Some(start(7, 100, 41)), None)
    };
    assert_eq!(started, starting);
    let printed = "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=Starting\nno end\n";
    assert_eq!(started.to_string(), printed);
    let serving = "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n";
    let served = read(format!("{record}{serving}").as_bytes());
    assert_eq!((served.end, served.served), (None, true));
    let empty = read(b"");
    assert_eq!(empty, reading(None, None));
    assert_eq!(empty.to_string(), "no start\nno end\n");
}

/// A tenure that withdrew on a deposing command status leaves that label in its `status` line, and the
/// reader returns it beside the newest end: the label of the last tenure that withdrew ahead of that end.
/// It stands beside a later end too, of a start that held no tenure, and a status of the phase `Withdrawn`
/// behind the newest end is none ahead of it. A reader that took the label from the newest start's lines
/// alone would return none beside the later end.
#[test]
fn a_tenure_that_withdrew_on_a_deposing_status_leaves_its_label_beside_the_newest_end() {
    let deposed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Withdrawn withdrawal=Conflict\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed\n",
    );
    let found = read(deposed.as_bytes());
    let whole = Reading {
        phase: Some(Phase::Withdrawn),
        withdrawal: Some(Withdrawal::Conflict),
        ..reading(
            Some(start(7, 100, 41)),
            Some(end(7, 120, Waited::Exit(5), Some(Ended::Deposed))),
        )
    };
    assert_eq!(found, whole);
    let printed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=Withdrawn\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed withdrawal=Conflict\n",
    );
    assert_eq!(found.to_string(), printed);

    let waited = concat!(
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Starting\n",
        "end volume=vol-0a incarnation=1130 at_us=1150 exit=7 label=none\n",
    );
    let later = read(format!("{deposed}{waited}").as_bytes());
    assert_eq!(later.end, Some(end(1130, 1150, Waited::Exit(7), None)));
    assert_eq!(later.withdrawal, Some(Withdrawal::Conflict));

    let behind = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=3 label=rerun\n",
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
        "status volume=vol-0a incarnation=1130 at_us=1140 phase=Withdrawn withdrawal=Conflict\n",
    );
    assert_eq!(read(behind.as_bytes()).withdrawal, None);
}

/// A status of the phase `Withdrawn` that carried no entry leaves a `status` line with no label, and the
/// reader returns none beside the newest end, also where an earlier tenure withdrew under a label: the last
/// tenure that withdrew is the one the reader speaks of. A reader that kept the last label it read would
/// return the earlier tenure's.
#[test]
fn a_withdrawn_status_that_carried_no_entry_leaves_no_label_beside_the_newest_end() {
    let unlabelled = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Withdrawn\n",
        "end volume=vol-0a incarnation=7 at_us=120 exit=5 label=deposed\n",
    );
    let found = read(unlabelled.as_bytes());
    let deposed = Some(end(7, 120, Waited::Exit(5), Some(Ended::Deposed)));
    assert_eq!((found.end, found.withdrawal), (deposed.clone(), None));
    assert_eq!(found.phase, Some(Phase::Withdrawn));

    let labelled = concat!(
        "start volume=vol-0a incarnation=3 at_us=50 pid=39 started=7 command=run\n",
        "status volume=vol-0a incarnation=3 at_us=60 phase=Withdrawn withdrawal=PreemptAborted\n",
        "end volume=vol-0a incarnation=3 at_us=70 exit=5 label=deposed\n",
    );
    let earlier = read(labelled.as_bytes());
    assert_eq!(earlier.withdrawal, Some(Withdrawal::PreemptAborted));
    let both = read(format!("{labelled}{unlabelled}").as_bytes());
    assert_eq!((both.end, both.withdrawal), (deposed, None));
}

/// The reader returns the kept lines of the newest start alone, oldest first: a line of an earlier start is
/// not returned behind a later start, nor is a line that names another volume or another incarnation than
/// the newest start's, and of more than sixteen kept lines the reader returns the newest sixteen. A kept
/// line's text is the line to its end, with its spaces. A reader that returned every kept line of the
/// record would show a parked restart's request behind the start that superseded it.
#[test]
fn the_reader_returns_the_newest_start_s_kept_lines_alone_and_sixteen_at_the_most() {
    let earlier = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "line volume=vol-0a incarnation=7 at_us=110 text=retirement volume=vol-0a request=flip\n",
    );
    let kept = |at_us: u64, text: &str| Kept {
        at_us,
        text: text.as_bytes().to_vec(),
    };
    let parked = read(earlier.as_bytes());
    let request = kept(110, "retirement volume=vol-0a request=flip");
    assert_eq!(parked.lines, [request]);
    let printed = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 phase=none\n",
        "no end\n",
        "line volume=vol-0a incarnation=7 at_us=110 text=retirement volume=vol-0a request=flip\n",
    );
    assert_eq!(parked.to_string(), printed);

    let later = concat!(
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
        "start volume=vol-0a incarnation=1130 at_us=1131 pid=43 started=11 command=run\n",
    );
    let superseded = read(format!("{earlier}{later}").as_bytes());
    assert!(superseded.lines.is_empty(), "{superseded:?}");
    assert_eq!(superseded.start, Some(start(1130, 1131, 43)));

    let others = concat!(
        "line volume=vol-0b incarnation=1130 at_us=1140 text=of another volume\n",
        "line volume=vol-0a incarnation=7 at_us=1141 text=of the earlier start\n",
        "line volume=vol-0a incarnation=1130 at_us=1142 text=\n",
        "line volume=vol-0a incarnation=1130 at_us=1143 message=no text\n",
    );
    let own = read(format!("{earlier}{later}{others}").as_bytes());
    assert_eq!(own.lines, [kept(1142, "")]);

    // Seventeen kept lines, numbered 0 to 16, of which the newest sixteen are returned.
    let many: String = (0..=16_u64)
        .map(|at| {
            format!(
                "line volume=vol-0a incarnation=1130 at_us={} text=line {at}\n",
                2000 + at
            )
        })
        .collect();
    let bounded = read(format!("{earlier}{later}{many}").as_bytes());
    let newest: Vec<Kept> = (1..=16_u64)
        .map(|at| kept(2000 + at, &format!("line {at}")))
        .collect();
    assert_eq!(bounded.lines.len(), 16);
    assert_eq!(bounded.lines, newest);
}

#[test]
fn a_start_that_keeps_its_process_reads_a_phase_of_its_own_with_its_line_until_its_end_or_the_next_start()
 {
    let first = |record: &str| read(record.as_bytes()).to_string();
    let phase = |record: &str| {
        let text = first(record);
        let start = text.lines().next().unwrap();
        start.split("phase=").nth(1).unwrap().to_owned()
    };
    let started = "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n";
    let said = "custody kestrike-owner: run: the dataplane did not start: Port; the process keeps its custody \
                until the host is contained";
    let kept = format!("{started}line volume=vol-0a incarnation=7 at_us=110 text={said}\n");
    assert_eq!(phase(started), "none");
    assert_eq!(phase(&kept), "KeepsCustody");
    assert!(first(&kept).ends_with(&format!("text={said}\n")));
    let status = |phase| format!("status volume=vol-0a incarnation=7 at_us=111 phase={phase}\n");
    assert_eq!(
        phase(&format!("{kept}{}", status("Closing"))),
        "KeepsCustody"
    );
    let quoted = format!("{started}line volume=vol-0a incarnation=7 at_us=110 text=no {said}\n");
    assert_eq!(phase(&format!("{quoted}{}", status("Serving"))), "Serving");
    let ended = |incarnation| {
        format!("end volume=vol-0a incarnation={incarnation} at_us=120 signal=9 label=none\n")
    };
    assert_eq!(phase(&format!("{kept}{}", ended(6))), "KeepsCustody");
    assert_eq!(phase(&format!("{kept}{}", ended(7))), "none");
    let next = "start volume=vol-0a incarnation=8 at_us=130 pid=43 started=11 command=run\n";
    assert_eq!(phase(&format!("{kept}{next}")), "none");
}

/// A child holds its custody line (`Run::custody`) by the predicate that the reading of the newest start
/// asks of a line: a `line` line that names the child, whose text opens with the custody tag. The child
/// takes it behind its `start` line and ahead of its end. The line counts behind the child's `Serving`
/// status and ahead of it, and the
/// child's phase stays that status's: a reader that dropped the custody at a later status would lose the
/// line that one turn of the shell writes ahead of that turn's status. The line stays the child's behind
/// further output of that child: a reader that took the custody from the child's last `line` line would
/// drop it at the next line a parked owner prints. A line whose text holds the tag
/// behind another word, one that holds the tag and no `text=`, one that names another incarnation and one
/// of another volume are no custody line of the child: a reader that took every `line` line, or the tag
/// wherever a line holds it, or a line by its incarnation or its volume alone, would say that a child
/// which serves keeps its custody. For each of these records, whose newest child has no end, `read` says
/// the same of the newest start. A custody line ahead of the child's `end` line stays the child's behind
/// that end, beside it, where a reader that cleared it there would not show that an ended child had
/// parked; a custody line behind the `end` line is taken for no child, as every line behind an end is,
/// where `read` takes it for the newest start again.
/// Behind a whole `start` line that is no child, a custody line that names the child ahead of it is read
/// for none by `runs`. What `read` does there turns on whether `read` takes that line as a start, and
/// `read` asks less of a `start` line than `runs` does. A line that neither takes, as one whose process
/// ID does not read, leaves `read` at the start ahead, and `read` takes the custody line for that start.
/// A line that `read` takes and `runs` does not, as one whose process ID reads and whose start tick is
/// neither `none` nor a number, is the newest start for `read`: `read` passes over a custody line that
/// names the child ahead of it and takes one that names the new incarnation, while `runs` lists no child
/// for that line and gives a line behind it to none. Of two children the first's line is not the
/// second's, and a line that names the first
/// behind the second's `start` line is neither's.
#[test]
fn a_child_holds_its_custody_line_from_its_start_line_to_its_end_line_and_no_other_child_s() {
    let started = "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n";
    let serves = "status volume=vol-0a incarnation=7 at_us=110 phase=Serving\n";
    let said = "custody kestrike-owner: run: the port's stop stayed unproven; the process keeps its \
                custody: the host's IOMMU contains its devices, so end the process";
    let line = |volume: &str, incarnation: u64, text: &str| {
        format!("line volume={volume} incarnation={incarnation} at_us=120 text={text}\n")
    };
    let kept = line("vol-0a", 7, said);
    // The custody and the phase of the record's newest child, and the custody of its newest start.
    let newest = |record: &str| {
        let children = runs(record.as_bytes());
        let child = children.last().expect("a child");
        (child.custody, child.phase, read(record.as_bytes()).custody)
    };
    let serving = Some(Phase::Serving);
    let unkept = (false, serving, false);
    assert_eq!(newest(&format!("{started}{serves}")), unkept);
    let behind = format!("{started}{serves}{kept}");
    assert_eq!(newest(&behind), (true, serving, true));
    let ahead = format!("{started}{kept}{serves}");
    assert_eq!(newest(&ahead), (true, serving, true));
    let more = line("vol-0a", 7, "kestrike-owner: run: the process stays parked");
    assert_eq!(newest(&format!("{behind}{more}")), (true, serving, true));
    for other in [
        line("vol-0a", 7, &format!("no {said}")),
        format!("line volume=vol-0a incarnation=7 at_us=120 {said}\n"),
        line("vol-0a", 6, said),
        line("vol-0b", 7, said),
    ] {
        let record = format!("{started}{serves}{other}");
        assert_eq!(newest(&record), unkept, "{other}");
    }
    // Each child's custody, and whether the record holds its end.
    let children = |record: String| -> Vec<(bool, bool)> {
        let children = runs(record.as_bytes());
        let read = |child: &Run| (child.custody, child.end.is_some());
        children.iter().map(read).collect()
    };
    // The same of each child, beside the incarnation and the custody of the newest start that `read` takes.
    let both = |record: String| {
        let reading = read(record.as_bytes());
        let newest = reading.start.as_ref().map(|start| start.incarnation.get());
        (children(record), newest, reading.custody)
    };
    let ended = "end volume=vol-0a incarnation=7 at_us=130 signal=9 label=none\n";
    assert_eq!(children(format!("{started}{kept}{ended}")), [(true, true)]);
    assert_eq!(
        both(format!("{started}{ended}{kept}")),
        (vec![(false, true)], Some(7), true)
    );
    let unread = "start volume=vol-0a incarnation=8 at_us=125 pid=x started=11 command=run\n";
    assert_eq!(
        both(format!("{started}{unread}{kept}")),
        (vec![(false, false)], Some(7), true)
    );
    let unticked = "start volume=vol-0a incarnation=8 at_us=125 pid=43 started=soon command=run\n";
    assert_eq!(
        both(format!("{started}{unticked}{kept}")),
        (vec![(false, false)], Some(8), false)
    );
    let newer = line("vol-0a", 8, said);
    assert_eq!(
        both(format!("{started}{unticked}{newer}")),
        (vec![(false, false)], Some(8), true)
    );
    let next = "start volume=vol-0a incarnation=8 at_us=125 pid=43 started=11 command=run\n";
    assert_eq!(
        children(format!("{started}{kept}{next}")),
        [(true, false), (false, false)]
    );
    assert_eq!(
        children(format!("{started}{next}{kept}")),
        [(false, false), (false, false)]
    );
}

#[test]
fn a_volume_with_no_owner_shows_the_checkpoint_line_of_its_ended_start_and_none_behind_a_later_start_that_held()
 {
    let line = |published| {
        NamedVersion {
            named: NamedCheckpoint {
                slot: 1,
                session: 4_294_967_298,
                capture: 5,
                units: 9,
            },
            version: Some(3),
            published,
        }
        .to_string()
    };
    let printed = |record: &str| {
        let text = read(record.as_bytes()).to_string();
        let told = text.split("text=checkpoint: ").skip(1);
        told.map(|told| told.lines().next().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let ended = format!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n\
         line volume=vol-0a incarnation=7 at_us=110 text={}\n\
         end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
        line(true)
    );
    let slot = "slot 1 session 4294967298 capture 5 units 9 version 3";
    assert_eq!(printed(&ended), [format!("{slot} published")]);
    let started = "start volume=vol-0a incarnation=8 at_us=130 pid=43 started=11 command=run\n";
    let held = "end volume=vol-0a incarnation=8 at_us=140 exit=4 label=held\n";
    assert!(printed(&format!("{ended}{started}{held}")).is_empty());
    let again = format!(
        "line volume=vol-0a incarnation=8 at_us=140 text={}\n",
        line(false)
    );
    let opened = format!("{slot} opened, none published yet");
    assert_eq!(printed(&format!("{ended}{started}{again}")), [opened]);
}

/// Over a record that holds an end and no start, as the tail of a long record can, the reader returns that
/// end with no start, no phase and no kept line, and prints `no start` ahead of it. A reader that returned
/// an end only behind a start it had read would return none.
#[test]
fn the_reader_returns_an_end_that_no_start_stands_ahead_of() {
    let record = "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n";
    let alone = read(record.as_bytes());
    let killed = end(7, 120, Waited::Signal(9), None);
    assert_eq!(alone, reading(None, Some(killed)));
    let printed = concat!(
        "no start\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none withdrawal=none\n",
    );
    assert_eq!(alone.to_string(), printed);
}

/// A death by signal reads as its signal with no label, and a line that does not read as the record's
/// writer writes it is passed over: an end under a word that has no label's form, one with a word behind its label,
/// one whose fields stand in another order, one of no volume, one of incarnation zero, one whose wait status
/// is under another key, a line of a kind the reader does not read, the shell's `cut` line among them, a
/// start with no process ID, and a status under a name that is no phase's, with a word behind its phase that
/// is no withdrawal label, with a word behind that label, or of another incarnation than the newest
/// start's. A part of a line that a write left, which the record's next line closed with a
/// carriage return and a line feed, is passed over whatever it reads as: a start cut inside its command
/// line, an end that lacks its line feed alone, and a status that lacks it alone. Each such line stands
/// behind the whole lines here, so a reader that took it would return it; a reader that split a line at a
/// carriage return and a line feed together would take the parts.
/// `read` requires a well-formed `label=` word to accept an `end` line.
/// `read` requires LF termination and rejects CRLF, including for unknown labels.
/// A `start` line whose time does not read, in mid record, is passed over as well: the `status` behind it,
/// which names the start ahead of it, is that start's phase, where a reader that ended the newest start
/// at such a line would leave the phase as it was.
#[test]
fn the_reader_passes_over_each_line_the_record_s_writer_does_not_write() {
    let whole = concat!(
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=105 phase=Recovering\n",
        "end volume=vol-0a incarnation=7 at_us=120 signal=9 label=none\n",
    );
    let killed = Reading {
        phase: Some(Phase::Recovering),
        ..reading(
            Some(start(7, 100, 41)),
            Some(end(7, 120, Waited::Signal(9), None)),
        )
    };
    assert_eq!(read(whole.as_bytes()), killed);
    let passed = [
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=Halted\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=role_changed\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted2\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halt\u{e9}\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped again\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted again\n",
        "end incarnation=8 volume=vol-0a at_us=130 exit=0 label=stopped\n",
        "end volume=disk-1 incarnation=8 at_us=130 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=0 at_us=130 exit=0 label=stopped\n",
        "end volume=vol-0a incarnation=8 at_us=130 code=0 label=stopped\n",
        "cut volume=vol-0a incarnation=8 at_us=130 bound=1048576\n",
        "start volume=vol-0a incarnation=8 at_us=130 started=9 command=run\n",
        "start volume=vol-0a incarnation=8 at_us=130 pid=44 started=9 command=/bin/ow\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=stopped\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted\r\n",
        "end volume=vol-0a incarnation=8 at_us=130 exit=0 label=halted",
        "status volume=vol-0a incarnation=7 at_us=130 exit=0 label=stopped\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=serving\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Serving again\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Withdrawn withdrawal=conflict\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Withdrawn withdrawal=Conflict again\n",
        "status volume=vol-0a incarnation=8 at_us=130 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Serving\r\n",
    ];
    for line in passed {
        assert_eq!(
            read(format!("{whole}{line}").as_bytes()),
            killed,
            "{line:?}"
        );
    }
    let running = "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=run\n";
    let headless = concat!(
        "start volume=vol-0a incarnation=8 at_us=x pid=44 started=9 command=run\n",
        "status volume=vol-0a incarnation=7 at_us=115 phase=Serving\n",
    );
    let served = Reading {
        phase: Some(Phase::Serving),
        served: true,
        ..reading(Some(start(7, 100, 41)), None)
    };
    assert_eq!(read(format!("{running}{headless}").as_bytes()), served);
}

/// The read of a state directory takes its record by the record's name and reads its end alone. The record's
/// second line is a `line` whose text holds an end, and the bound begins at that text's first word: the cut
/// line is passed over, so the read under that bound returns the third line's start and no end, where a tail
/// read that kept its cut first line would return the end the text holds. A bound that begins at the third
/// line's first byte passes that line over as well, whole as it is, and the read returns no start and no
/// end: a tail read that told such a line from a cut one, by the byte ahead of its bound, and kept it would
/// return that start. A state directory with no record is
/// refused as such, and the read takes no lock: it reads beside a holder of the supervisor's lock.
#[test]
fn the_read_of_a_state_directory_takes_the_record_s_end_and_refuses_a_directory_with_none() {
    let state = crate::scratch::own_dir(&temp_base(), "supervise-reader", 0o700);
    let absent = newest(&state).expect_err("a state directory with no record");
    assert_eq!(absent.kind(), std::io::ErrorKind::NotFound, "{absent}");
    let text = "end volume=vol-0a incarnation=8 at_us=131 exit=3 label=rerun\n";
    let cut = format!("line volume=vol-0a incarnation=8 at_us=130 text={text}");
    let lines = [
        "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n",
        cut.as_str(),
        "start volume=vol-0a incarnation=9 at_us=140 pid=45 started=none command=run\n",
    ];
    let record = Record::open(&state, volume()).expect("the record's open");
    let record = record.expect("the supervisor's lock");
    fs::write(state.join(RECORD_NAME), lines.concat()).unwrap();
    let held = end(7, 120, Waited::Exit(4), Some(Ended::Held));
    let whole = reading(Some(start(9, 140, 45)), Some(held));
    assert_eq!(newest(&state).unwrap(), whole);
    let bound = (lines[2].len() + text.len()) as u64;
    let tail = reading(Some(start(9, 140, 45)), None);
    assert_eq!(within(&state, bound).unwrap(), tail);
    let passed = within(&state, lines[2].len() as u64).unwrap();
    assert_eq!(passed, reading(None, None));
    drop(record);
    fs::remove_dir_all(&state).unwrap();
}

/// `read` treats a well-formed `label=` word as an end marker regardless of table membership.
/// Recognizing the final `end` line marks incarnation 2 as finished.
#[test]
fn an_end_under_a_word_the_table_does_not_hold_is_the_newest_end_with_its_word_kept() {
    let earlier = concat!(
        "start volume=vol-0a incarnation=1 at_us=1000 pid=41 started=9 command=/bin/owner run\n",
        "end volume=vol-0a incarnation=1 at_us=1500 exit=0 label=rerun\n",
        "start volume=vol-0a incarnation=2 at_us=2000 pid=42 started=11 command=/bin/owner run\n",
    );
    let second = "start volume=vol-0a incarnation=2 at_us=2000 pid=42 phase=none\n";
    // The reading's text: the start's line, then the end's line as the record holds it with the withdrawal
    // label's field behind it, which reads `none` for a record with no `status` line.
    let shown = |start: &str, end: &str| format!("{start}{} withdrawal=none\n", end.trim_end());
    let listed = [
        ("none", None),
        ("stopped", Some(Ended::Stopped)),
        ("rerun", Some(Ended::Rerun)),
        ("held", Some(Ended::Held)),
        ("deposed", Some(Ended::Deposed)),
        ("retire", Some(Ended::Retire)),
        ("refused", Some(Ended::Refused)),
        ("retired", Some(Ended::Retired)),
        ("fault", Some(Ended::Fault)),
        ("role-changed", Some(Ended::RoleChanged)),
        ("takeover", Some(Ended::Takeover)),
    ];
    for (word, label) in listed {
        let last = format!("end volume=vol-0a incarnation=2 at_us=2500 exit=0 label={word}\n");
        let newest = reading(
            Some(start(2, 2000, 42)),
            Some(end(2, 2500, Waited::Exit(0), label)),
        );
        let reading = read(format!("{earlier}{last}").as_bytes());
        assert_eq!(reading, newest, "{word}");
        assert_eq!(reading.to_string(), shown(second, &last), "{word}");
    }
    let unknown = [
        ("halted", "exit=0", Waited::Exit(0)),
        ("handed-over", "exit=3", Waited::Exit(3)),
        ("x", "signal=15", Waited::Signal(15)),
    ];
    for (word, status, waited) in unknown {
        let last = format!("end volume=vol-0a incarnation=2 at_us=2500 {status} label={word}\n");
        let reading = read(format!("{earlier}{last}").as_bytes());
        assert_eq!(reading.start, Some(start(2, 2000, 42)), "{word}");
        assert_eq!(reading.to_string(), shown(second, &last), "{word}");
        let ended = reading.end.expect("the end of incarnation 2");
        let fields = (ended.volume, ended.incarnation.get(), ended.at_us);
        assert_eq!(fields, (volume(), 2, 2500), "{word}");
        assert_eq!(ended.waited, waited, "{word}");
        let EndLabel::Unknown(kept) = ended.label else {
            panic!("{word}: read as {:?}", ended.label);
        };
        assert_eq!(kept.as_str(), word);
    }
    let unknown = "end volume=vol-0a incarnation=2 at_us=2500 exit=0 label=handed-over\n";
    let third =
        "start volume=vol-0a incarnation=3 at_us=3000 pid=43 started=12 command=/bin/owner run\n";
    let started = read(format!("{earlier}{unknown}{third}").as_bytes());
    assert_eq!(started.start, Some(start(3, 3000, 43)));
    let third_shown = "start volume=vol-0a incarnation=3 at_us=3000 pid=43 phase=none\n";
    assert_eq!(started.to_string(), shown(third_shown, unknown));
    let held = "end volume=vol-0a incarnation=3 at_us=3500 exit=4 label=held\n";
    let ended = read(format!("{earlier}{unknown}{third}{held}").as_bytes());
    let later = reading(
        Some(start(3, 3000, 43)),
        Some(end(3, 3500, Waited::Exit(4), Some(Ended::Held))),
    );
    assert_eq!(ended, later);
}

/// The reader gives each child of a record its own lines, by the record's order alone. The record opens with
/// a child of an earlier boot, whose incarnation and times are greater than those of every child behind it,
/// so a reader that ordered children by either would put it last. Five lines are no line of the child they
/// stand beside, and each stands where reading it would change that child: a `status` line between the
/// second child's lines that names the first child's incarnation, which a reader that paired lines by
/// incarnation across the record would give the first child as its serving time; behind the second
/// child's last status, a `status` under a phase the table lacks and a `line` whose text holds the words
/// of a status, either of which would move its last status and its phase; a `status` behind the second
/// child's own end; and the part of a `Serving` status behind the last line feed, which would give the
/// third child a serving time. The second child's times are those of its first `status` line, of its last
/// and of its first `Serving` line, its command line keeps its two spaces, and the third child holds no
/// start tick. A `start` line whose process ID does not read is no child, and the `status` behind it,
/// which names the child ahead of it, is read for none; a `start` line whose time does not read, with
/// one of the three fields every line carries, ends the child ahead of it the same way: the `status` and
/// the `end` behind it, which name that child, leave it as it was, where a reader that passed such a line
/// over would give the child a serving time and an end. Two starts of one volume and incarnation are two
/// children: the `status` and the `end` behind the second are the second's, and the first, which has no
/// end, stays as it was, where a reader that gave a line to the first child with no end that it names
/// would end the first. Behind a `start` line that does not read, a `start` line that reads is a child
/// again and takes its own lines, where a reader that gave no line to a child behind such a line would
/// leave it with no status and no end. An `end` line that names another incarnation, behind a child with no end, ends
/// no child. A `start` line whose tick is neither `none` nor a number, one with no command field, and one
/// that its line feed does not end, are no child either. A `start` line whose command holds no byte is no
/// child and ends the child ahead of it as every whole `start` line does: the `status` behind it, which
/// names that child, is read for none, where a reader that took the line would give a second child. One
/// whose command begins with a space is a child, with that space. Between its tick and its command a
/// `start` line may hold the field of its child's image digest: with 64 lowercase hexadecimal digits
/// there the line is a child with its tick, its command and that digest in its start, the 32 bytes the
/// digits spell; with the word `unread` there, and with no such field, it is the same child with no
/// digest, where a reader of the form without the field would read the first two as no
/// child. With 63 digits there, and with a field of another name there, it is none.
#[test]
fn the_reader_gives_each_child_its_own_status_lines_and_its_end_in_the_record_s_order() {
    let record = concat!(
        "start volume=vol-0a incarnation=9000 at_us=900000 pid=31 started=5 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=9000 at_us=900100 phase=Starting\n",
        "end volume=vol-0a incarnation=9000 at_us=910000 exit=6 label=fault\n",
        "start volume=vol-0a incarnation=7 at_us=100 pid=41 started=9 command=/bin/owner run --config c  --incarnation 7\n",
        "status volume=vol-0a incarnation=7 at_us=110 phase=Starting\n",
        "status volume=vol-0a incarnation=9000 at_us=115 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=130 phase=Recovering\n",
        "status volume=vol-0a incarnation=7 at_us=150 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=165 phase=Serving\n",
        "status volume=vol-0a incarnation=7 at_us=170 phase=Later\n",
        "line volume=vol-0a incarnation=7 at_us=175 text=status volume=vol-0a incarnation=7 at_us=1 phase=Closing\n",
        "end volume=vol-0a incarnation=7 at_us=200 signal=9 label=none\n",
        "status volume=vol-0a incarnation=7 at_us=210 phase=Closing\n",
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=none command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1310 phase=Starting\n",
        "status volume=vol-0a incarnation=8 at_us=1420 phase=Serving",
    );
    let run = |start, tick, command: &str, phase, (first, last), serving_us, end| Run {
        start,
        tick,
        command: command.as_bytes().to_vec(),
        phase: Some(phase),
        first_status_us: Some(first),
        last_status_us: Some(last),
        serving_us,
        custody: false,
        end,
    };
    let earlier = run(
        start(9000, 900_000, 31),
        Some(5),
        "/bin/owner run",
        Phase::Starting,
        (900_100, 900_100),
        None,
        Some(end(9000, 910_000, Waited::Exit(6), Some(Ended::Fault))),
    );
    let killed = run(
        start(7, 100, 41),
        Some(9),
        "/bin/owner run --config c  --incarnation 7",
        Phase::Serving,
        (110, 165),
        Some(150),
        Some(end(7, 200, Waited::Signal(9), None)),
    );
    let running = run(
        start(8, 1300, 43),
        None,
        "/bin/owner run",
        Phase::Starting,
        (1310, 1310),
        None,
        None,
    );
    assert_eq!(runs(record.as_bytes()), [earlier, killed, running.clone()]);
    let third = concat!(
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=none command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1310 phase=Starting\n",
    );
    let unread = concat!(
        "start volume=vol-0a incarnation=9 at_us=1400 pid=x started=4 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1410 phase=Serving\n",
    );
    let alone = std::slice::from_ref(&running);
    assert_eq!(runs(format!("{third}{unread}").as_bytes()), alone);
    let headless = concat!(
        "start volume=vol-0a incarnation=9 at_us=x pid=44 started=4 command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1410 phase=Serving\n",
        "end volume=vol-0a incarnation=8 at_us=1420 exit=0 label=stopped\n",
    );
    assert_eq!(runs(format!("{third}{headless}").as_bytes()), alone);
    let empty = concat!(
        "start volume=vol-0a incarnation=9 at_us=1400 pid=44 started=4 command=\n",
        "status volume=vol-0a incarnation=8 at_us=1410 phase=Serving\n",
    );
    assert_eq!(runs(format!("{third}{empty}").as_bytes()), alone);
    let spaced = "start volume=vol-0a incarnation=9 at_us=1400 pid=44 started=4 command= run\n";
    let commands: Vec<Vec<u8>> = (runs(spaced.as_bytes()).into_iter())
        .map(|run| run.command)
        .collect();
    assert_eq!(commands, [b" run".to_vec()]);
    let stated = |field: &str| {
        let line = "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=6 ";
        runs(format!("{line}{field}command=/bin/owner run\n").as_bytes())
    };
    let child = Run {
        tick: Some(6),
        phase: None,
        first_status_us: None,
        last_status_us: None,
        ..running.clone()
    };
    let digits = "0123456789abcdef".repeat(4);
    let digest = format!("executable-sha256={digits} ");
    let image = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd,
        0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab,
        0xcd, 0xef,
    ];
    let stating = Run {
        start: Started {
            image: Some(image),
            ..child.start
        },
        ..child.clone()
    };
    assert_eq!(stated(&digest), [stating]);
    for field in ["executable-sha256=unread ", ""] {
        assert_eq!(stated(field), std::slice::from_ref(&child), "{field:?}");
    }
    let short = format!("executable-sha256={} ", &digits[1..]);
    for field in [short.as_str(), "executable=unread "] {
        assert_eq!(stated(field), Vec::<Run>::new(), "{field:?}");
    }
    let again = concat!(
        "start volume=vol-0a incarnation=8 at_us=1500 pid=47 started=none command=/bin/owner run\n",
        "status volume=vol-0a incarnation=8 at_us=1510 phase=Serving\n",
        "end volume=vol-0a incarnation=8 at_us=1520 exit=0 label=stopped\n",
    );
    let second = run(
        start(8, 1500, 47),
        None,
        "/bin/owner run",
        Phase::Serving,
        (1510, 1510),
        Some(1510),
        Some(end(8, 1520, Waited::Exit(0), Some(Ended::Stopped))),
    );
    assert_eq!(
        runs(format!("{third}{again}").as_bytes()),
        [running.clone(), second.clone()]
    );
    assert_eq!(
        runs(format!("{third}{unread}{again}").as_bytes()),
        [running.clone(), second]
    );
    let another = "end volume=vol-0a incarnation=9 at_us=1320 exit=0 label=stopped\n";
    assert_eq!(runs(format!("{third}{another}").as_bytes()), [running]);
    let ticked =
        "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=soon command=/bin/owner run\n";
    assert_eq!(runs(ticked.as_bytes()), []);
    let short = "start volume=vol-0a incarnation=8 at_us=1300 pid=43 started=4\n";
    assert_eq!(runs(short.as_bytes()), []);
    assert_eq!(runs(third.lines().next().unwrap().as_bytes()), []);
}

/// ADMISSION-READ: the walk that reads a record's newest end for a start gives, in pieces of every size
/// from one byte to one more than the record, the end that a read of the whole record gives, which each
/// row states by hand. The rows: a cycle's end with more lines behind it than a short piece holds; a
/// later end that stands nearer the record's end than the cycle's; a cycle's end behind which a part of
/// an end stands with no line feed; a `line` whose text holds the words of an end, behind the cycle's
/// end; a record with no end; and an empty record. Every place of a piece's front is tried, a place
/// inside the end's own line among them. A walk that answered from its last piece alone, as the read of
/// a record's last bytes does, would give no end for the first row in each piece shorter than the lines
/// behind the end; one that dropped the line that crosses a piece's front would lose the end where the
/// front falls inside it; and one that read that line from its part in one piece would take the `line`
/// row's text as an end.
#[test]
fn the_walk_for_an_admission_gives_the_newest_whole_end_in_pieces_of_every_size() {
    let state = crate::scratch::own_dir(&temp_base(), "supervise-walk", 0o700);
    let cycle = "end volume=vol-0a incarnation=7 at_us=120 exit=9 label=fault\n";
    let later = "end volume=vol-0a incarnation=8 at_us=131 exit=3 label=rerun\n";
    let said = "line volume=vol-0a incarnation=8 at_us=125 text=a line of the child\n";
    let started = "start volume=vol-0a incarnation=8 at_us=124 pid=45 started=none command=run\n";
    let quoted = format!("line volume=vol-0a incarnation=8 at_us=126 text={later}");
    let ended = end(7, 120, Waited::Exit(9), Some(Ended::Fault));
    let rerun = end(8, 131, Waited::Exit(3), Some(Ended::Rerun));
    let rows = [
        (
            "lines behind the end",
            [cycle, started, &said.repeat(12)].concat(),
            Some(ended.clone()),
        ),
        (
            "a later end",
            [cycle, started, said, later, said].concat(),
            Some(rerun),
        ),
        (
            "a part of an end",
            [cycle, started, later.trim_end()].concat(),
            Some(ended.clone()),
        ),
        (
            "an end in a line's text",
            [cycle, started, &quoted, said].concat(),
            Some(ended),
        ),
        ("no end", [started, &said.repeat(3)].concat(), None),
        ("an empty record", String::new(), None),
    ];
    let path = state.join(RECORD_NAME);
    for (row, bytes, newest_end) in rows {
        assert_eq!(
            read(bytes.as_bytes()).end,
            newest_end,
            "{row}: the whole record"
        );
        fs::write(&path, &bytes).unwrap();
        let record = fs::File::open(&path).unwrap();
        for piece in 1..=bytes.len() as u64 + 1 {
            let walk = walked(&record, piece).unwrap();
            assert_eq!(walk, newest_end, "{row}: pieces of {piece} bytes");
        }
    }
    fs::remove_dir_all(&state).unwrap();
}

/// A start that no supervisor made takes the supervisor's lock and reads the record under it (`alone`).
/// Beside a holder of that lock it is given nothing, with no read: the record under that holder is one
/// that another user can write, which a read would refuse. With the lock free it reads the newest end by
/// the rule of an admission: no end for a state directory with no record, the cycle's end of a record
/// that holds one, and a refusal for a record that its group can write or that has a second name, whose
/// one line names the record, its mode and its links. While its hold lives no supervisor opens the
/// record, so no end is appended behind the read; the supervisor opens it once the hold is dropped. A
/// start that read with no lock would be given the end beside the supervisor, one that read by the
/// display's rule would take the group's record, and one that let the lock go with its read would let
/// the supervisor in.
#[test]
fn a_start_alone_reads_the_record_s_end_under_the_supervisor_s_lock_by_the_rule_of_an_admission() {
    use std::os::unix::fs::PermissionsExt;
    let state = crate::scratch::own_dir(&temp_base(), "supervise-alone", 0o700);
    let path = state.join(RECORD_NAME);
    let (_, ended) = alone(&state).unwrap().expect("a free lock");
    assert_eq!(ended, None, "a state directory with no record");
    assert!(!path.exists(), "the read makes no record");
    let supervisor = Record::open(&state, volume())
        .unwrap()
        .expect("a free lock");
    let held = "end volume=vol-0a incarnation=7 at_us=120 exit=4 label=held\n";
    fs::write(&path, held).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
    assert!(alone(&state).unwrap().is_none(), "beside a supervisor");
    drop(supervisor);
    let exposed = alone(&state).expect_err("a record its group can write");
    assert_eq!(exposed.kind(), std::io::ErrorKind::InvalidData, "{exposed}");
    let line = exposed.to_string();
    assert!(
        line.contains("/supervisor\" is user ") && line.contains("with mode 0660 and 1 links"),
        "{line}"
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let second = state.join("second-name");
    fs::hard_link(&path, &second).unwrap();
    let linked = alone(&state)
        .expect_err("a record with a second name")
        .to_string();
    assert!(linked.contains("with mode 0600 and 2 links"), "{linked}");
    fs::remove_file(&second).unwrap();
    let cycle = "end volume=vol-0a incarnation=8 at_us=131 exit=9 label=fault\n";
    fs::write(&path, [held, cycle].concat()).unwrap();
    let (hold, ended) = alone(&state).unwrap().expect("a free lock");
    assert_eq!(
        ended,
        Some(end(8, 131, Waited::Exit(9), Some(Ended::Fault)))
    );
    let shut = Record::open(&state, volume()).unwrap();
    assert!(
        shut.is_none(),
        "no supervisor opens the record under the hold"
    );
    drop(hold);
    let opened = Record::open(&state, volume()).unwrap();
    assert!(opened.is_some(), "the hold's end frees the lock");
    fs::remove_dir_all(&state).unwrap();
}
