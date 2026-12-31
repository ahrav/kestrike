//! What a phase's opening and closing line state of the client: the answer the client gave at
//! that bound, the count of turns of the thread that turns its poll, and the read-back's two
//! lines, which stand next to each other with or without a read-back between them.

use std::collections::BTreeMap;

use super::support_tests::{CPU_STEP_US, Case, Change, File, POPULATION, Rig, listed};
use super::{Admission, Bound, Client, Decided, Decision, Phase, Poll, StandIn, TURN_US, drive};

/// Each of the eight opening and closing lines of a run states what the client answered when
/// the driver asked it at that bound, in the file's order: the load's two lines, the steady
/// phase's, the read-back's and the saturation's. The rig answers each call from its own
/// records, so no two answers are the same and a driver that wrote one answer on two lines, or
/// asked once for a phase, fails: the port's six counts in the answer's order, the third
/// missing by itself on every line and written as `null`; the client's own counters under
/// their names, one of which the rig does not have at its first answer and which that line
/// leaves out and does not state as 0.
///
/// The driver's thread turns the rig's poll, so each line states the driver's count of the
/// turns it has taken, which is the rig's own count of them at that call. Where the client
/// names a thread of its runtime, each line states the count the runtime gave at that call and
/// the driver's own count stands on no line; where the runtime gives no count, no line holds
/// the member.
#[test]
fn each_opening_and_closing_line_states_what_the_client_answered_at_its_bound() {
    let case = Case::new();
    let mut rig = Rig::default();
    let file = case.closes(&mut rig);
    assert_eq!((rig.bounds.len(), file.edges.len()), (8, 8));
    for ((phase, bound, _, answered), edge) in rig.bounds.iter().zip(&file.edges) {
        let stated = (edge.phase.as_str(), edge.closes);
        assert_eq!(stated, (phase.word(), *bound == Bound::End));
        assert_eq!(edge.port, listed(&answered.port), "{edge:?}");
        assert_eq!(edge.handle, answered.handle, "{edge:?}");
        // The rig answers the turns it has taken as its port's first count.
        assert_eq!(
            edge.poll_turns, answered.port.bw_in_allowance_exceeded,
            "{edge:?}"
        );
    }
    let turns: Vec<u64> = file
        .edges
        .iter()
        .filter_map(|edge| edge.poll_turns)
        .collect();
    assert!(turns.windows(2).all(|pair| pair[0] <= pair[1]), "{turns:?}");
    assert!(
        turns[0] == 0 && turns[1] > 0 && turns[7] > turns[6],
        "{turns:?}"
    );
    assert!(file.edges.iter().all(|edge| edge.port[2].is_none()));
    assert!(!file.edges[0].handle.contains_key("turns"));
    assert!(file.edges[1].handle["turns"] > 0);
    let opening = "{\"phase\":\"load\",\"begin_us\":0,\"counters\":[0,0,null,1000,0,0],\
                   \"handle_counters\":{\"fetch.get_retries\":0},\"poll_turns\":0}";
    assert_eq!(file.lines[1], opening);

    let mut rig = Rig::default();
    rig.runtime = Some(Some(500));
    let turned = case.closes(&mut rig);
    let turns: Vec<Option<u64>> = turned.edges.iter().map(|edge| edge.poll_turns).collect();
    assert_eq!(turns, (500..508).map(Some).collect::<Vec<_>>());

    let mut rig = Rig::default();
    rig.runtime = Some(None);
    let uncounted = case.closes(&mut rig);
    assert!(uncounted.edges.iter().all(|edge| edge.poll_turns.is_none()));
    assert!(
        uncounted
            .lines
            .iter()
            .all(|line| !line.contains("poll_turns"))
    );
    // The thread the client names moves no other byte of the file.
    let bare = |line: &String| match line.split_once(",\"poll_turns\":") {
        Some((ahead, _)) => format!("{ahead}}}"),
        None => line.clone(),
    };
    let stripped: Vec<String> = file.lines.iter().map(bare).collect();
    assert_eq!(stripped, uncounted.lines);
}

/// Each opening and closing line states, behind the count of the poll's turns, the CPU time
/// that the client's runtime read of its polling thread at that bound, and each closing line
/// behind that the thread's longest turn, both as the client answered them at that line's own
/// bound. The rig answers a CPU time of 7,000 microseconds at its first read and
/// [`CPU_STEP_US`] more at each later one, and a longest turn of 90 at its first read and one
/// more at each later one, at an opening bound as well. So a writer that states the count
/// alone, one that writes a phase's opening answer on both its lines, and one that states a
/// longest turn on an opening line each fail.
///
/// A runtime that gives neither reading leaves both members out: a line never states 0 in a
/// missing reading's place, and the two readings move no other byte of the file.
#[test]
fn a_phase_line_states_the_thread_s_cpu_time_and_a_closing_line_its_longest_turn() {
    let case = Case::new();
    let mut rig = Rig::default();
    rig.runtime = Some(Some(500));
    rig.timed = Some((7_000, 90));
    let timed = case.closes(&mut rig);
    assert_eq!(timed.edges.len(), 8);
    for (read, edge) in (0..).zip(&timed.edges) {
        assert_eq!(edge.closes, read % 2 == 1, "{edge:?}");
        assert_eq!(edge.poll_turns, Some(500 + read), "{edge:?}");
        assert_eq!(
            edge.poll_cpu_us,
            Some(7_000 + CPU_STEP_US * read),
            "{edge:?}"
        );
        let longest = edge.closes.then_some(90 + read);
        assert_eq!(edge.poll_longest_us, longest, "{edge:?}");
    }
    let opening = "{\"phase\":\"load\",\"begin_us\":0,\"counters\":[0,0,null,1000,0,0],\
                   \"handle_counters\":{\"fetch.get_retries\":0},\"poll_turns\":500,\
                   \"poll_cpu_us\":7000}";
    assert_eq!(timed.lines[1], opening);
    let closes = |line: &&String| line.starts_with("{\"phase\":\"load\",\"end_us\":");
    let closing = timed.lines.iter().find(closes).expect("the load closes");
    assert!(
        closing.ends_with(",\"poll_turns\":501,\"poll_cpu_us\":7040,\"poll_longest_us\":91}"),
        "{closing}"
    );

    let mut rig = Rig::default();
    rig.runtime = Some(Some(500));
    let untimed = case.closes(&mut rig);
    let named = |line: &String| line.contains("poll_cpu_us") || line.contains("poll_longest_us");
    assert!(!untimed.lines.iter().any(named));
    // The two readings move no other byte of the file.
    let bare = |line: &String| match line.split_once(",\"poll_cpu_us\":") {
        Some((ahead, _)) => format!("{ahead}}}"),
        None => line.clone(),
    };
    let stripped: Vec<String> = timed.lines.iter().map(bare).collect();
    assert_eq!(stripped, untimed.lines);
}

/// The read-back's opening and closing line stand in every file of a run that closed, also
/// where the steady phase acknowledged no fill and nothing is read back: with each fill of a
/// steady miss failed, the two lines stand next to each other between the steady phase's
/// closing line and the saturation's opening line, with one stamp and one count of the poll's
/// turns, since the driver takes no turn between them, and the closing line of the file counts
/// no read-back.
#[test]
fn the_read_back_s_two_lines_stand_in_a_run_that_reads_nothing_back() {
    let case = Case::new();
    let missed = case.steady.iter().filter(|asked| asked.key >= POPULATION);
    let mut rig = Rig::default();
    let mut places = BTreeMap::new();
    for asked in missed {
        let place: &mut usize = places.entry(asked.key).or_default();
        rig = rig.and_put(asked.key, *place, Change::To(Decision::Failed));
        *place += 1;
    }
    assert!(!places.is_empty(), "the tape holds misses");
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, places.values().sum::<usize>());
    assert_eq!(file.closed()[3], 0, "no fill was acknowledged");
    let closing = file.line_of("read_back", 0);
    let ahead = &file.lines[closing - 2];
    assert!(
        ahead.starts_with("{\"phase\":\"steady\",\"end_us\":"),
        "{ahead}"
    );
    let behind = &file.lines[closing + 1];
    assert!(
        behind.starts_with("{\"phase\":\"saturation\",\"begin_us\":"),
        "{behind}"
    );
    let pair: Vec<_> = file
        .edges
        .iter()
        .filter(|edge| edge.phase == "read_back")
        .collect();
    let [opens, closes] = pair[..] else {
        panic!("the read-back holds {} lines", pair.len());
    };
    assert!(!opens.closes && closes.closes);
    assert_eq!(opens.stamp_us, closes.stamp_us);
    assert_eq!(opens.poll_turns, closes.poll_turns);
    assert!(opens.poll_turns.is_some());
}

/// The stand-in behind a client that names no `bound` of its own, so the interface's provided
/// body answers for it at each bound.
#[derive(Default)]
struct Provided(StandIn);

impl Client for Provided {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.0.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.0.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.0.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.0.members()
    }

    fn now_us(&self) -> u64 {
        self.0.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.0.unix_us()
    }
}

/// A phase line states the count of the poll's turns only where the client states which
/// thread turns its poll. A client that keeps the provided body of `bound` states neither
/// thread: each of the eight opening and closing lines of its run states the six counts of
/// the port as missing, no counter and no `poll_turns`. The stand-in states the driver's
/// thread in a body of its own, so its run of the same tape writes the driver's count on
/// each of the eight lines, which is the line's stamp in turns, since its clock steps by one
/// turn's length in each call of its poll and in no other; without that member its file is
/// the other's, line for line.
///
/// The case rejects a provided body that answers the driver's thread, under which the
/// driver's count of its calls stands under the member's name for a client that stated no
/// thread. By the two answers themselves it also rejects a provided body that names a
/// runtime with no count and a stand-in that names a runtime with its own count of turns,
/// under which both files read as they do here.
#[test]
fn a_client_that_keeps_the_provided_body_writes_no_count_of_the_poll_s_turns() {
    let case = Case::new();
    let mut out = Vec::new();
    let ended = drive(&mut Provided::default(), &case.tape, false, None, &mut out);
    assert!(ended.is_ok(), "the run closes: {ended:?}");
    let unstated = File::read(&String::from_utf8(out).expect("UTF-8"));
    assert_eq!(unstated.edges.len(), 8);
    for edge in &unstated.edges {
        assert_eq!(edge.poll_turns, None, "{edge:?}");
        assert_eq!((&edge.port, edge.handle.len()), (&vec![None; 6], 0));
    }
    let named = |line: &&String| line.contains("poll_turns");
    assert_eq!(unstated.lines.iter().filter(named).count(), 0);

    let mut out = Vec::new();
    let ended = drive(&mut StandIn::default(), &case.tape, false, None, &mut out);
    assert!(ended.is_ok(), "the run closes: {ended:?}");
    let stated = File::read(&String::from_utf8(out).expect("UTF-8"));
    assert_eq!(stated.edges.len(), 8);
    for edge in &stated.edges {
        assert_eq!(edge.poll_turns, Some(edge.stamp_us / TURN_US), "{edge:?}");
    }
    assert_eq!(stated.edges[0].poll_turns, Some(0));
    assert!(stated.edges[7].poll_turns > Some(0));
    let bare = |line: &String| match line.split_once(",\"poll_turns\":") {
        Some((ahead, _)) => format!("{ahead}}}"),
        None => line.clone(),
    };
    let stripped: Vec<String> = stated.lines.iter().map(bare).collect();
    assert_eq!(stripped, unstated.lines);

    let (phase, bound) = (Phase::Load, Bound::Begin);
    assert_eq!(Provided::default().bound(phase, bound).poll, Poll::Unstated);
    assert_eq!(StandIn::default().bound(phase, bound).poll, Poll::Driver);
}
