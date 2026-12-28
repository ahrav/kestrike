//! On the stand-in, the file of a run holds the header, the three phases and the
//! closing line in the form of the samples file, one row for each request and fill with its stamps
//! in order on a clock that reads 0 as the driver starts, the outcome the client decided, its
//! place among the run's admitted calls, the client's count of requests in flight behind its
//! admission and the engine's admission as the client reported it. A
//! closed loop holds at most `concurrency` requests in flight, and that many while the client
//! admits each request the loop has to start. The saturation sends until its span has passed and
//! closes behind the requests it had admitted by then: a saturation GET the
//! client answers `busy` keeps its place, and one it answers `busy` in the span's last turn is
//! not offered again. A row the samples file does
//! not take ends the run at that row.

use std::io::{self, Write};

use super::samples::{Pair, Patches};
use super::support_tests::{
    Asked, CONCURRENCY, Call, Case, Change, File, MEMBER, ORIGIN_US, POPULATION, RATE, Rig, Sample,
    Span, UNIX_US, WORKLOAD, content, drive, due_us, engine, owner,
};
use super::{Decision, Stop, TURN_US};
use crate::measure::sha256;

/// The header's last member is its caller's word on its build, as `drive` is given it: the run
/// stated as built with debug assertions writes `true`, the other `false`, and the two files
/// differ in that member alone, so the member moves no row.
#[test]
fn the_header_states_the_build_the_caller_of_the_driver_states_and_no_other_byte_moves_with_it() {
    let case = Case::new();
    let run = |debug_assertions: bool| {
        let (mut rig, mut out) = (Rig::default(), Vec::new());
        let ended = super::drive(&mut rig, &case.tape, debug_assertions, None, &mut out);
        assert!(ended.is_ok(), "{ended:?}");
        String::from_utf8(out).expect("the samples file is UTF-8")
    };
    let (stated, other) = (run(true), run(false));
    let header = stated.lines().next().expect("a header");
    assert!(header.ends_with(",\"debug_assertions\":true}"), "{header}");
    let member = (
        "\"debug_assertions\":true}\n",
        "\"debug_assertions\":false}\n",
    );
    assert_eq!(stated.replacen(member.0, member.1, 1), other);
}

/// The header's `patches` is its caller's word on the patch set, as `drive` is given it: a
/// caller that states none writes `null`, a caller that states the client's pair and the
/// owner's writes both pairs as stated, and one whose order names no owner's pair writes
/// `null` in the owner's place. The driver compares no digest: it writes a client's pair whose
/// digests differ and an owner's pair that is another than the client's. The files differ in
/// that member alone, so the member moves no row.
#[test]
fn the_header_states_the_patch_set_the_caller_of_the_driver_states_and_no_other_byte_moves_with_it()
{
    let case = Case::new();
    let run = |patches: Option<&Patches>| {
        let (mut rig, mut out) = (Rig::default(), Vec::new());
        let ended = super::drive(&mut rig, &case.tape, false, patches, &mut out);
        assert!(ended.is_ok(), "{ended:?}");
        String::from_utf8(out).expect("the samples file is UTF-8")
    };
    let (install, commit, other) = ("5c".repeat(32), "6d".repeat(32), "7e".repeat(32));
    let client = Pair::new(Some(&install), &commit).expect("two digests");
    let owner = Pair::new(None, &other).expect("a commit's digest");
    let client_text = format!("{{\"install\":\"{install}\",\"commit\":\"{commit}\"}}");
    let owner_text = format!("{{\"install\":null,\"commit\":\"{other}\"}}");
    let none = run(None);
    let null = ",\"patches\":null,\"caller\":\"polling\",\"debug_assertions\":false}\n";
    assert_eq!(none.matches(null).count(), 1, "the header states null once");
    for (owner, owner_text) in [(Some(owner), owner_text.as_str()), (None, "null")] {
        let patches = Patches {
            client: client.clone(),
            owner,
        };
        let member = format!(
            ",\"patches\":{{\"client\":{client_text},\"owner\":{owner_text}}},\"caller\":\"polling\",\"debug_assertions\":false}}\n"
        );
        assert_eq!(run(Some(&patches)), none.replacen(null, &member, 1));
    }
}

/// A row of a closed loop: its intended time and its first attempt are its start.
fn closed_loop(row: &Sample) -> bool {
    row.intended_us == row.start_us && row.attempted_us == row.start_us
}

/// What a row holds of its tape row: the key, the body size and, for a hit, every byte compared.
fn holds(row: &Sample, asked: &Asked, op: &str, outcome: &str) {
    let compared = (outcome == "hit").then_some((asked.metadata + asked.body) as u64);
    let found = (row.op.as_str(), row.outcome.as_str(), row.key);
    assert_eq!(found, (op, outcome, asked.key), "{}", row.line);
    let sizes = (row.bytes, row.compared);
    assert_eq!(sizes, (asked.body as u64, compared), "{}", row.line);
}

/// The counts the rows of `file` give for the closing line's `hits`, `compared_bytes` and `fills`.
fn counted(file: &File) -> [u64; 3] {
    let rows = || file.spans.iter().flat_map(|span| &span.rows);
    let hits = rows().filter(|row| row.outcome == "hit").count() as u64;
    let compared = rows().filter_map(|row| row.compared).sum();
    let fills = rows().filter(|row| row.op == "fill" && row.outcome == "acked");
    [hits, compared, fills.count() as u64]
}

#[test]
fn the_file_of_a_run_holds_the_three_phases_one_row_for_each_request_and_fill_and_its_counts() {
    let case = Case::new();
    let mut rig = Rig::default();
    let file = case.closes(&mut rig);
    // The header holds the client's member and its wall clock, read as the driver starts.
    let digest = sha256::hex(WORKLOAD.as_bytes());
    let (member, number) = MEMBER;
    let header = format!(
        "{{\"form\":2,\"kind\":\"io2-served\",\"seed\":1,\"workload_sha256\":\"{digest}\",\"run\":\"case\",\"members\":{{\"{member}\":{number}}},\"zero_unix_us\":{UNIX_US},\"patches\":null,\"caller\":\"polling\",\"debug_assertions\":false}}"
    );
    assert_eq!(file.lines[0], header);
    let names: Vec<&str> = file.spans.iter().map(|span| span.name.as_str()).collect();
    assert_eq!(names, ["load", "steady", "saturation"]);
    // The sample clock reads 0 as the driver starts, whatever the client's clock reads there.
    assert_eq!(file.span("load").begin_us, 0);
    let mut clock_us = 0;
    for span in &file.spans {
        let end_us = span.end_us.expect("each phase closes");
        assert!(clock_us <= span.begin_us && span.begin_us <= end_us);
        clock_us = end_us;
        for row in &span.rows {
            let stamps = [row.intended_us, row.attempted_us, row.start_us, row.end_us];
            assert!(stamps.is_sorted(), "{}", row.line);
            assert!(span.begin_us <= row.intended_us && row.end_us <= end_us);
            assert_eq!(row.owner, owner(row.key), "{}", row.line);
        }
    }
    let load = &file.span("load").rows;
    assert_eq!(load.len(), case.load.len());
    for (row, asked) in load.iter().zip(&case.load) {
        holds(row, asked, "fill", "acked");
        assert!(closed_loop(row), "{}", row.line);
    }
    // A steady request of a loaded key hits, and one of a key above them misses and is filled.
    let mut steady = file.span("steady").rows.iter();
    for asked in &case.steady {
        let get = steady.next().expect("a GET row for each request");
        if asked.key < POPULATION {
            holds(get, asked, "get", "hit");
        } else {
            holds(get, asked, "get", "miss");
            let fill = steady.next().expect("a fill directly behind its miss");
            holds(fill, asked, "fill", "acked");
            let fill_stamps = (fill.intended_us, fill.attempted_us, fill.start_us);
            assert_eq!(fill_stamps, (get.intended_us, get.end_us, get.end_us));
        }
    }
    assert_eq!(steady.next(), None, "no row beside the requests and fills");
    let saturation = file.span("saturation");
    let asked = case.saturation.iter().cycle();
    assert!(saturation.rows.len() > case.saturation.len());
    for (row, asked) in saturation.rows.iter().zip(asked) {
        holds(row, asked, "get", "hit");
        assert!(closed_loop(row), "{}", row.line);
        let sent_us = row.start_us - saturation.begin_us;
        assert!(sent_us < case.saturation_us, "{}", row.line);
    }
    // The stand-in decides the last requests in the turn that ends the span, and the phase
    // closes there.
    let span_us = saturation.end_us.unwrap() - saturation.begin_us;
    assert_eq!(span_us, case.saturation_us);
    // The closing line holds the counts the rows give, and every miss is filled and read back.
    let rows = || file.spans.iter().flat_map(|span| &span.rows);
    let misses = rows().filter(|row| row.outcome == "miss").count() as u64;
    let [hits, compared, fills] = counted(&file);
    assert_eq!(file.closed(), [hits, compared, fills, misses]);
    // Every object the driver put is its key's content, by the second copy of the rule.
    assert_eq!(rig.puts.len() as u64, fills);
    let sizes = case.load.iter().chain(&case.steady);
    for (key, metadata, body) in &rig.puts {
        let asked = sizes.clone().find(|asked| asked.key == *key).unwrap();
        assert_eq!((metadata.len(), body.len()), (asked.metadata, asked.body));
        let expected = content(*key, asked.metadata + asked.body);
        assert_eq!([&metadata[..], &body[..]].concat(), expected, "key {key}");
    }
}

/// A row's `order` is the count of the run's calls that the client admitted ahead of the row's,
/// and its `in_flight` the count of requests the client held admitted directly behind that
/// admission. The rig keeps its own record of each call it admits, in the order of admission,
/// with its own count of the requests it then holds; each row names one of those calls by its
/// `order` and states that call's operation, key and count. The client answers every call
/// `busy` for the run's first two turns, holds the first load
/// fill for five turns and the GET of the first steady miss for a hundred, so the load offers
/// its first fill three times and counts a
/// held fill beside the two it starts each turn, and the steady phase admits the GETs that come
/// due meanwhile ahead of the fill of that miss, whose row stands ahead of theirs: a driver
/// that numbered its rows in the file's order, counted its offers and not the calls the client
/// admitted, or counted the requests it had started and not
/// the ones in flight, states other values. The calls that no row names are the read-backs.
#[test]
fn a_row_states_its_place_among_the_admitted_calls_and_the_client_s_count_in_flight_behind_it() {
    let case = Case::new();
    let missed = case.steady.iter().position(|asked| asked.key >= POPULATION);
    let missed = missed.expect("a steady request misses");
    let held = (case.steady[missed].key, case.steady_place(missed));
    let mut rig =
        Rig::put(case.load[0].key, 0, Change::Hold(5)).and_get(held.0, held.1, Change::Hold(100));
    rig.busy_us = 0..2 * TURN_US;
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 2, "both holds reached the driver");
    assert_eq!(rig.busy.len(), 2, "the client answered two offers busy");
    let rows: Vec<&Sample> = file.spans.iter().flat_map(|span| &span.rows).collect();
    for row in &rows {
        let call = match row.op.as_str() {
            "get" => Call::Get,
            _ => Call::Put,
        };
        let admitted = rig.admissions.get(row.order as usize).copied();
        let stated = (call, row.key, row.in_flight as usize);
        assert_eq!(admitted, Some(stated), "{}", row.line);
    }
    let mut orders: Vec<u64> = rows.iter().map(|row| row.order).collect();
    orders.sort_unstable();
    orders.dedup();
    assert_eq!(orders.len(), rows.len(), "no two rows hold one order");
    // The calls no row names are the read-backs, one GET for each acknowledged steady fill.
    let unnamed = (0..rig.admissions.len() as u64).filter(|order| !orders.contains(order));
    let unnamed: Vec<(Call, u64, usize)> = unnamed
        .map(|order| rig.admissions[order as usize])
        .collect();
    assert_eq!(unnamed.len() as u64, file.closed()[3]);
    assert!(unnamed.iter().all(|(call, ..)| *call == Call::Get));
    // The loops held what the case plants: a full load beside the held fill, more than one
    // steady request at once, and steady admissions out of the file's order.
    let flown = |phase: &str| file.span(phase).rows.iter().map(|row| row.in_flight);
    assert_eq!(flown("load").max(), Some(CONCURRENCY as u64));
    assert!(
        flown("steady").max() > Some(1),
        "the held GET flies beside others"
    );
    let steady: Vec<u64> = file
        .span("steady")
        .rows
        .iter()
        .map(|row| row.order)
        .collect();
    assert!(
        !steady.is_sorted(),
        "the fill of the held miss is admitted late"
    );
    for phase in ["load", "saturation"] {
        let orders: Vec<u64> = file.span(phase).rows.iter().map(|row| row.order).collect();
        assert!(
            orders.is_sorted(),
            "a closed loop admits in the file's order"
        );
    }
}

/// A row states the instant of the engine's admission as the client reported it, on the sample
/// clock, and `null` where the client reported none. The rig's clock starts far above 0 and its
/// engine admits a request behind the call's admission, at which the
/// driver read the row's `start_us`: a few microseconds behind it for the requests of two keys
/// in four, two turns behind it, past the request's end, for another, and it reports no
/// instant for the fourth. A driver that wrote the client's reading as it came, the
/// row's own start, or an instant held inside the row's span, states another value. An
/// instant ahead of the run's start is of no request of the run: the client that reports one
/// broke its interface, and the run stops there with no row of that request. The reading that
/// is the run's start is the first instant of the run: a client that reports it for its first
/// request, admitted in the microsecond of that reading, is taken, and the row states 0.
#[test]
fn a_row_states_the_engine_s_admission_on_the_sample_clock_where_the_client_reported_one() {
    let case = Case::new();
    let file = case.closes(&mut Rig::default());
    let rows = || file.spans.iter().flat_map(|span| &span.rows);
    for row in rows() {
        let reported = engine(row.key).map(|behind| row.start_us + behind);
        assert_eq!(row.engine_us, reported, "{}", row.line);
    }
    for span in &file.spans {
        let (some, none): (Vec<&Sample>, Vec<&Sample>) =
            span.rows.iter().partition(|row| row.engine_us.is_some());
        assert!(!some.is_empty() && !none.is_empty(), "phase {}", span.name);
        let past = |row: &&Sample| row.engine_us > Some(row.end_us);
        assert!(some.iter().any(past), "phase {}", span.name);
    }
    let first = case.load[0].key;
    let mut rig = Rig::put(first, 0, Change::Engine(ORIGIN_US - 1));
    let (file, ended) = case.run(&mut rig, drive);
    let ahead = "an engine's admission stands ahead of the run's start";
    assert!(
        matches!(ended, Err(Stop::Client(what)) if what == ahead),
        "{ended:?}"
    );
    assert!(file.span("load").rows.iter().all(|row| row.key != first));
    let mut rig = Rig::put(first, 0, Change::Engine(ORIGIN_US));
    let file = case.closes(&mut rig);
    let rows = &file.span("load").rows;
    let row = rows.iter().find(|row| row.key == first);
    let row = row.expect("the first fill ends in a row");
    assert_eq!(row.engine_us, Some(0), "{}", row.line);
}

/// The first two words of the content of key 0, computed apart from this crate: `splitmix(0)` is
/// 0xE220A8397B1DCDAF, and the words are the first SplitMix64 outputs of that state and of the
/// state one above it.
const CONTENT_OF_KEY_0: [u64; 2] = [0xA706_DD2F_4D19_7E6F, 0x2A98_F501_AF37_E97F];

/// The second copy of the rule, which the cases hold the driver's PUTs and hits to, gives those
/// words.
#[test]
fn the_content_of_key_0_opens_with_the_words_of_its_stream() {
    let words = CONTENT_OF_KEY_0.iter();
    let expected: Vec<u8> = words.flat_map(|word| word.to_le_bytes()).collect();
    assert_eq!(content(0, 16), expected);
}

#[test]
fn a_closed_loop_holds_concurrency_requests_in_flight_and_never_more() {
    let case = Case::new();
    let mut rig = Rig::default();
    let file = case.closes(&mut rig);
    let load = file.span("load");
    let (steady, saturation) = (file.span("steady"), file.span("saturation"));
    let read_back = file.closed()[3] as usize;
    let loops = [
        (load.begin_us..load.end_us.unwrap(), load.rows.len()),
        (steady.end_us.unwrap()..saturation.begin_us, read_back),
        (
            saturation.begin_us..saturation.end_us.unwrap(),
            saturation.rows.len(),
        ),
    ];
    for (span_us, requests) in loops {
        let flying = rig.flying_in(&span_us);
        let (last, full) = flying.split_last().expect("the loop takes a turn");
        assert!(
            full.iter().all(|flying| *flying == CONCURRENCY),
            "{flying:?}"
        );
        assert!((1..=CONCURRENCY).contains(last), "{flying:?}");
        assert_eq!(flying.iter().sum::<usize>(), requests, "{flying:?}");
    }
}

#[test]
fn a_closed_loop_offers_a_busy_request_again_and_counts_a_held_request_in_flight() {
    let case = Case::new();
    // The client is busy for the first two turns and holds the first fill for five turns.
    let mut rig = Rig::put(case.load[0].key, 0, Change::Hold(5));
    rig.busy_us = 0..2 * TURN_US;
    let file = case.closes(&mut rig);
    let load = file.span("load");
    assert_eq!(load.rows.len(), case.load.len());
    for (row, asked) in load.rows.iter().zip(&case.load) {
        holds(row, asked, "fill", "acked");
        assert!(closed_loop(row), "{}", row.line);
    }
    assert_eq!(load.rows[0].start_us, 2 * TURN_US);
    assert_eq!(load.rows[0].end_us - load.rows[0].start_us, 6 * TURN_US);
    // Each busy turn offers the loop's next request once, and nothing behind it.
    let offers = [0, TURN_US].map(|turn_us| (turn_us, Call::Put, case.load[0].key));
    assert_eq!(rig.busy, offers);
    let flying = rig.flying_in(&(load.begin_us..load.end_us.unwrap()));
    // No request is in flight while the client is busy; behind that the loop is full while it
    // has a request to start, the held fill counted with the two beside it. The held fill
    // flies for six turns, and beside it the loop starts two of the tape's eleven other fills
    // a turn and the last one alone: the whole record, the last batches among them, so a loop
    // that drains ahead of its last batch states another.
    assert_eq!(case.load.len(), 12, "the load's fills");
    assert_eq!(flying, [0, 0, 3, 3, 3, 3, 3, 2]);
}

#[test]
fn a_refused_and_a_failed_steady_get_and_a_saturation_miss_are_rows_and_the_file_closes() {
    let case = Case::new();
    let mut reference = Rig::default();
    let clean = case.closes(&mut reference);
    // The first three steady requests read loaded keys, so the second and the third stand on
    // the phase's second and third row, and the tape times of both stand off a turn.
    assert!(case.steady[..3].iter().all(|asked| asked.key < POPULATION));
    let steady_get = |at: usize, to: Decision| {
        let (key, place) = (case.steady[at].key, case.steady_place(at));
        Rig::get(key, place, Change::To(to))
    };
    let (refused_get, failed_get) = (
        steady_get(1, Decision::Refused),
        steady_get(2, Decision::Failed),
    );
    let (key, place) = case.saturation_get(1);
    let missed_get = Rig::get(key, place, Change::To(Decision::Miss));
    let plants = [
        (refused_get, "steady", 1, case.steady[1], "refused"),
        (failed_get, "steady", 2, case.steady[2], "error"),
        (missed_get, "saturation", 1, case.saturation[1], "miss"),
    ];
    // The rows of a phase by operation and key, in the file's order.
    let named = |span: &Span| -> Vec<(String, u64)> {
        let rows = span.rows.iter();
        rows.map(|row| (row.op.clone(), row.key)).collect()
    };
    for (mut rig, phase, at, asked, outcome) in plants {
        let (file, ended) = case.run(&mut rig, drive);
        assert!(ended.is_ok(), "{phase}: {ended:?}");
        assert!(
            file.last().starts_with("{\"closed\":"),
            "{phase}: {}",
            file.last()
        );
        assert_eq!(rig.changed, 1, "{phase}: the decision reached the driver");
        assert_eq!(file.closed()[..3], counted(&file), "{phase}");
        // The row of the request that ended otherwise holds its tape row's key and body size,
        // as a row of a hit does, and no count of compared bytes.
        holds(&file.span(phase).rows[at], &asked, "get", outcome);
        // A steady request that ends refused or failed keeps the intended time of its tape
        // row, which stands ahead of the turn that first offers it.
        if phase == "steady" {
            let (span, row) = (file.span(phase), &file.span(phase).rows[at]);
            assert_eq!(row.intended_us, due_us(span.begin_us, at), "{}", row.line);
            assert!(row.intended_us < row.start_us, "{}", row.line);
        }
        // The fault adds no row and takes none: each phase holds the rows of a run with no
        // fault, by operation and key, in their order.
        for (span, faultless) in file.spans.iter().zip(&clean.spans) {
            assert_eq!(
                named(span),
                named(faultless),
                "{phase}: phase {}",
                span.name
            );
        }
        // The driver tries the request once and answers no such end with a fill: it asks the
        // client what a run with no fault asks, call for call.
        assert_eq!(rig.gets, reference.gets, "{phase}");
        assert_eq!(rig.puts, reference.puts, "{phase}");
    }
}

/// A decision that its request's operation cannot end as breaks the client's interface: a GET
/// handed over as published, and a PUT handed over as a hit or as a miss. The run stops there
/// on that breach, with its sentence, and the turn that handed the decision over is the
/// driver's last call of the client: the file holds the rows of the turn's other requests,
/// which ended, no row of that request, and neither a closing line of the phase nor a last
/// line. A driver that takes such a decision as one of the operation's own ends writes a row
/// for it and closes the file, or ends it with a failed line.
#[test]
fn a_decision_its_operation_cannot_end_as_stops_the_run_with_no_row_and_neither_last_line() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    // The first steady request is alone in its turn: the file ends with the phase's opening
    // line. The load's second fill is decided between the first and the third, whose rows
    // stand in the file.
    let get = (case.steady[0].key, case.steady_place(0));
    let opened = clean.lines[..clean.line_of("steady", 0)].to_vec();
    let put = case.load[1].key;
    let at = clean.line_of("load", 1);
    let mut beside = clean.lines[..at].to_vec();
    beside.push(clean.lines[at + 1].clone());
    let hit = Decision::Hit {
        metadata: Vec::new(),
        body: Vec::new(),
    };
    let (published, unread) = ("a GET ended as published", "a PUT ended as a hit or a miss");
    let plants = [
        (
            Rig::get(get.0, get.1, Change::To(Decision::Published)),
            published,
            &opened,
        ),
        (Rig::put(put, 0, Change::To(hit)), unread, &beside),
        (
            Rig::put(put, 0, Change::To(Decision::Miss)),
            unread,
            &beside,
        ),
    ];
    for (mut rig, breach, lines) in plants {
        let (file, ended) = case.run(&mut rig, drive);
        assert_eq!(rig.changed, 1, "{breach}: the decision reached the driver");
        let sentence = format!("the client broke its interface: {breach}");
        assert_eq!(ended.expect_err("the run stops").to_string(), sentence);
        assert_eq!(rig.changed_at, Some(rig.calls), "{breach}");
        assert_eq!(&file.lines, lines, "{breach}");
    }
}

/// [`WORKLOAD`] with `seconds` as its `saturation_s`.
fn saturating_for(seconds: u64) -> String {
    let found = WORKLOAD.split_once("\"saturation_s\": 1,");
    let (ahead, behind) = found.expect("the workload saturates for one second");
    format!("{ahead}\"saturation_s\": {seconds},{behind}")
}

/// The cases' fixture holds the open section's rows to the workload's own rate. A run at 40
/// requests a second, where the cases' workload has 30, holds one GET row for each of the 80
/// requests of its two seconds, in the tape's order and 25,000 microseconds apart.
#[test]
fn a_case_of_another_rate_holds_one_get_row_for_each_request_of_its_steady_phase() {
    let found = WORKLOAD.split_once("\"requests_per_second\": 30,");
    let (ahead, behind) = found.expect("the workload sends 30 requests a second");
    let case = Case::of(&format!("{ahead}\"requests_per_second\": 40,{behind}"));
    let file = case.closes(&mut Rig::default());
    let (begin_us, gets) = (file.span("steady").begin_us, file.steady_gets());
    let rows: Vec<(u64, u64)> = gets.iter().map(|row| (row.key, row.intended_us)).collect();
    let asked = case.steady.iter().zip(0..);
    let asked: Vec<(u64, u64)> = asked
        .map(|(asked, at)| (asked.key, begin_us + at * 25_000))
        .collect();
    assert_eq!((rows.len(), rows), (80, asked));
}

#[test]
fn the_saturation_phase_sends_for_the_plan_s_span_and_closes_behind_a_request_held_past_it() {
    for seconds in [1, 2] {
        let workload = saturating_for(seconds);
        let case = Case::of(&workload);
        assert_eq!(case.saturation_us, seconds * 1_000_000);
        // The client holds the first saturation GET until one turn behind the span's end.
        let (key, place) = case.saturation_get(0);
        let turns = case.saturation_us / TURN_US;
        let mut rig = Rig::get(key, place, Change::Hold(turns));
        let file = case.closes(&mut rig);
        assert_eq!(rig.changed, 1, "the hold reached the driver");
        // The header names the digest of the run's own workload, the text its tape was made of.
        let digest = sha256::hex(workload.as_bytes());
        let named = format!(",\"workload_sha256\":\"{digest}\",");
        assert!(file.lines[0].contains(&named), "{}", file.lines[0]);
        let saturation = file.span("saturation");
        let (begin_us, end_us) = (saturation.begin_us, saturation.end_us.unwrap());
        // The phase closes with the held GET, one turn behind the span.
        let closes_us = begin_us + case.saturation_us + TURN_US;
        assert_eq!((saturation.rows[0].end_us, end_us), (closes_us, closes_us));
        // Each turn of the span sends, a full loop in the first and the slots beside the held
        // GET in each turn behind it, and no turn at or behind the span's end does.
        let sent = rig.gets.iter().filter(|(at_us, _)| *at_us >= begin_us);
        let sent: Vec<u64> = sent.map(|(at_us, _)| at_us - begin_us).collect();
        let mut spans = vec![0; CONCURRENCY];
        for turn in 1..turns {
            spans.extend([turn * TURN_US; CONCURRENCY - 1]);
        }
        assert_eq!(sent, spans, "{seconds} s");
        // One row for each GET sent, in the tape's order from its start again, and each starts
        // at the clock of the turn in which the rig admitted its GET: no row behind the held
        // GET states that GET's start, the start of the oldest request in flight.
        let starts = saturation.rows.iter().map(|row| row.start_us - begin_us);
        assert_eq!(starts.collect::<Vec<u64>>(), sent, "{seconds} s");
        let asked = case.saturation.iter().cycle();
        for (row, asked) in saturation.rows.iter().zip(asked) {
            holds(row, asked, "get", "hit");
            assert!(closed_loop(row), "{}", row.line);
        }
        // The loop is full while it sends, and the held GET alone is in flight in the last turn.
        let flying = rig.flying_in(&(begin_us..end_us));
        let (last, full) = flying.split_last().expect("the loop takes a turn");
        assert!(
            full.iter().all(|flying| *flying == CONCURRENCY),
            "{flying:?}"
        );
        assert_eq!((*last, full.len() as u64), (1, turns), "{flying:?}");
    }
}

#[test]
fn a_saturation_get_answered_busy_is_offered_again_in_its_place_and_moves_no_end_of_the_phase() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let begin_us = clean.span("saturation").begin_us;
    // The client admits the phase's first loop of GETs and holds the first one's decision back
    // for two turns. It is busy for those two turns, with that GET in flight, and hands the GET
    // over in the turn that ends the busy span.
    let (key, place) = case.saturation_get(0);
    let mut rig = Rig::get(key, place, Change::Hold(2));
    let busy_us = begin_us + TURN_US..begin_us + 3 * TURN_US;
    rig.busy_us = busy_us.clone();
    let file = case.closes(&mut rig);
    assert_eq!(rig.changed, 1, "the hold reached the driver");
    let saturation = file.span("saturation");
    assert_eq!(saturation.begin_us, begin_us);
    let flying = rig.flying_in(&(begin_us..busy_us.end));
    assert_eq!(flying, [CONCURRENCY, 1, 1], "the held GET flies alone");
    // Each busy turn offers the loop's next request once, the section's fourth, and nothing
    // behind it.
    let next = case.saturation[CONCURRENCY].key;
    let offers = [busy_us.start, busy_us.start + TURN_US].map(|at_us| (at_us, Call::Get, next));
    assert_eq!(rig.busy, offers);
    // The request the client answered `busy` keeps its place behind the loop admitted ahead of
    // it: it starts in the turn the client has room, and the rows follow the section from its
    // first request.
    let stamps = (
        saturation.rows[0].end_us,
        saturation.rows[CONCURRENCY].start_us,
    );
    assert_eq!(stamps, (busy_us.end, busy_us.end));
    // Each turn of the span sends a full loop but the two busy ones, which send nothing: the
    // held GET ends as the busy span does, so no later turn is short of a slot.
    let turns = (case.saturation_us / TURN_US) as usize;
    let sent = (turns - 2) * CONCURRENCY;
    let admitted = rig.gets_in(&(begin_us..u64::MAX)).len();
    assert_eq!((admitted, saturation.rows.len()), (sent, sent));
    // The two busy turns move no end of the phase: it closes where the plan's span ends,
    // behind the turn that decides the span's last loop.
    assert_eq!(saturation.end_us, Some(begin_us + case.saturation_us));
    let asked = case.saturation.iter().cycle();
    for (row, asked) in saturation.rows.iter().zip(asked) {
        holds(row, asked, "get", "hit");
        assert!(closed_loop(row), "{}", row.line);
    }
}

/// A saturation GET the client answers `busy` in the span's last sending turn is not offered
/// again, and the phase holds the rows of the turns ahead of that one. Each of them ends a turn
/// or more ahead of the phase's end, which is the end of the phase's last turn, a turn that
/// decides nothing, and not the end of its last row.
#[test]
fn a_get_answered_busy_in_the_span_s_last_turn_is_not_offered_again_and_the_phase_ends_behind_it() {
    let case = Case::new();
    let clean = case.closes(&mut Rig::default());
    let begin_us = clean.span("saturation").begin_us;
    // The client is busy in the last turn that sends, which starts a turn ahead of the span's
    // end. Each turn ahead of it sends a full loop, decided in the turn behind it.
    let last_us = begin_us + case.saturation_us - TURN_US;
    let sent = ((case.saturation_us / TURN_US) as usize - 1) * CONCURRENCY;
    let mut rig = Rig::default();
    rig.busy_us = last_us..last_us + TURN_US;
    let file = case.closes(&mut rig);
    let saturation = file.span("saturation");
    assert_eq!(saturation.begin_us, begin_us);
    // The busy turn offers the loop's next request once, and nothing is offered behind it.
    let next = case.saturation[sent % case.saturation.len()].key;
    assert_eq!(rig.busy, [(last_us, Call::Get, next)]);
    let admitted = rig.gets_in(&(begin_us..u64::MAX)).len();
    assert_eq!((admitted, saturation.rows.len()), (sent, sent));
    // The last rows end where the busy turn starts, and the phase a turn later, at the span's
    // end.
    let ended = saturation.rows.iter().map(|row| row.end_us).max();
    let ends = (ended, saturation.end_us);
    assert_eq!(ends, (Some(last_us), Some(last_us + TURN_US)));
}

/// A saturation GET the client answers `busy` is kept by no one: with no request in flight the
/// loop asks for that GET's place once more ahead of the turn, and ends there where the span
/// has passed by then. Each offer takes the client one microsecond of its clock and the client
/// answers every saturation GET `busy`, so a pass and its turn take 1,001 microseconds: the
/// thousandth pass offers its GET one microsecond ahead of the span's end, and that offer
/// carries the clock to it. The phase ends at that reading, behind 999 turns and with no row.
/// A loop that ends only at a none it is given in its pass of offers, or that asks again with
/// the reading it took ahead of the offer, takes a thousandth turn and ends the phase a turn
/// later.
#[test]
fn a_busy_get_whose_offer_carries_the_clock_to_the_span_s_end_ends_the_phase_with_no_turn() {
    let case = Case::new();
    let costly = || {
        let mut rig = Rig::default();
        rig.offer_us = 1;
        rig
    };
    let mut reference = costly();
    let begin_us = case.closes(&mut reference).span("saturation").begin_us;
    // The stand-in's clock at the saturation's begin is a turn's length for each turn ahead of
    // it, and the client is busy from there on.
    let ahead = reference.turn_ends.iter();
    let ahead = ahead.filter(|end_us| **end_us <= begin_us).count() as u64;
    let turns = case.saturation_us / (TURN_US + 1);
    assert_eq!(turns * (TURN_US + 1) + 1, case.saturation_us);
    let mut rig = costly();
    rig.busy_us = ahead * TURN_US..u64::MAX;
    let file = case.closes(&mut rig);
    let saturation = file.span("saturation");
    assert!(saturation.rows.is_empty(), "the client admitted no GET");
    let ends = (saturation.begin_us, saturation.end_us);
    assert_eq!(ends, (begin_us, Some(begin_us + case.saturation_us)));
    // One offer of the section's first GET ahead of each turn, and one behind the last.
    let first = case.saturation[0].key;
    let offers = (0..=turns).map(|turn| ((ahead + turn) * TURN_US, Call::Get, first));
    assert_eq!(rig.busy, offers.collect::<Vec<_>>());
    assert_eq!(rig.turn_ends.len() as u64, ahead + turns);
}

/// The slow writer's record of a line is the writer's time at the line's first byte, and a line
/// takes the writer one microsecond, for a write that holds two lines and behind a write that
/// holds no byte, so the case below reads a line's time whatever writes the driver makes of it.
#[test]
fn the_slow_writer_records_its_time_at_the_first_byte_of_each_line() {
    let mut slow = Rig::default().slow_writer();
    let writes: [&[u8]; 4] = [b"a\nb\n", b"", b"c", b"\n"];
    for bytes in writes {
        assert_eq!(slow.write(bytes).ok(), Some(bytes.len()));
    }
    assert_eq!(
        (slow.out, slow.line_starts_us),
        (b"a\nb\nc\n".to_vec(), vec![0, 1, 2])
    );
}

#[test]
fn a_phase_ends_at_the_end_of_its_last_turn_whatever_time_the_writer_takes() {
    let case = Case::new();
    let mut rig = Rig::default();
    // The writer moves the client's clock at each line, so the clock reads later behind a
    // phase's rows than at the end of the phase's last turn.
    let mut slow = rig.slow_writer();
    let ended = super::drive(&mut rig, &case.tape, false, None, &mut slow);
    assert!(ended.is_ok(), "{ended:?}");
    let file = File::read(&String::from_utf8(slow.out).expect("the samples file is UTF-8"));
    assert_eq!(file.spans.len(), 3);
    // The turns of each loop, from the tape and the plan. A closed loop whose requests the
    // stand-in decides a turn behind their admission takes a turn for each `concurrency` of them.
    // The last steady request hits, so the steady phase ends in the turn behind that request's
    // first. The saturation phase takes a turn for each turn of its span.
    let closed = |requests: usize| requests.div_ceil(CONCURRENCY);
    let last = case.steady.len() - 1;
    assert!(case.steady[last].key < POPULATION, "the last request hits");
    let offered = (last as u64 * 1_000_000 / RATE).div_ceil(TURN_US) as usize;
    let missed = |asked: &&Asked| asked.key >= POPULATION;
    let read_back = closed(case.steady.iter().filter(missed).count());
    let load = closed(case.load.len());
    let steady = load + offered + 1;
    let saturation = steady + read_back + (case.saturation_us / TURN_US) as usize;
    assert_eq!(rig.turn_ends.len(), saturation, "the turns of the run");
    assert_eq!(slow.line_starts_us.len(), file.lines.len());
    let last_turns = [load, steady, saturation];
    for (span, turns) in file.spans.iter().zip(last_turns) {
        let end_us = span.end_us.expect("each phase closes");
        assert_eq!(
            end_us,
            rig.turn_ends[turns - 1],
            "phase {} ends where its last turn ends",
            span.name
        );
        // The writer takes a microsecond for each of the phase's rows, whatever writes the
        // driver makes of them, between the phase's opening line and its end line.
        let (first, rows) = (file.line_of(&span.name, 0), span.rows.len());
        let starts_us = &slow.line_starts_us;
        assert!(rows > 0, "phase {}", span.name);
        // The stand-in's clock where the phase's last turn ends is its start and a turn, and
        // what the end stamp holds beside it is the writer's time by then: the time the writer
        // had taken where it took the phase's opening line, which stands ahead of the first row,
        // so no line of the phase stands ahead of the stamp.
        let turn_end_us = rig.turns[turns - 1].0 + TURN_US;
        assert_eq!(
            starts_us[first - 1],
            end_us - turn_end_us,
            "phase {} writes no line ahead of its end stamp",
            span.name
        );
    }
}

/// A samples writer that refuses the first byte of one line, counted from 0 among the file's
/// lines, and takes every other byte, so a driver that went on behind the refusal would leave its
/// later lines here. It takes the bytes ahead of that line also from a write that holds more of
/// them, and refuses the next write that holds a byte: a write of no byte spends nothing.
struct Refusing {
    out: Vec<u8>,
    /// The count of line feeds the writer has taken.
    lines: usize,
    refuses: Option<usize>,
}

impl Write for Refusing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // The line feeds ahead of the refused line that the writer has yet to take.
        let ahead = self
            .refuses
            .map_or(usize::MAX, |refused| refused - self.lines);
        if ahead == 0 && !bytes.is_empty() {
            self.refuses = None;
            return Err(io::Error::other("the writer takes no byte of this line"));
        }
        // It takes the write through the last of those line feeds, or whole.
        let mut feeds = bytes.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
        let last = ahead.checked_sub(1).and_then(|nth| feeds.nth(nth));
        let taken = &bytes[..last.map_or(bytes.len(), |(at, _)| at + 1)];
        self.lines += taken.iter().filter(|byte| **byte == b'\n').count();
        self.out.extend_from_slice(taken);
        Ok(taken.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The refusing writer takes the lines ahead of its line from a write that holds that line as
/// well, spends nothing on a write of no byte, refuses the next byte, and takes every byte
/// behind the refusal, so the case below refuses its row whatever writes the driver makes.
#[test]
fn the_refusing_writer_takes_the_bytes_ahead_of_its_line_and_refuses_the_next_byte() {
    let mut out = Refusing {
        out: Vec::new(),
        lines: 0,
        refuses: Some(2),
    };
    assert_eq!(out.write(b"a\nb\nc\n").ok(), Some(4));
    assert_eq!(out.write(b"").ok(), Some(0));
    assert!(out.write(b"c").is_err(), "the third line's first byte");
    assert_eq!(out.write(b"c\nd\n").ok(), Some(4));
    assert_eq!(out.out, b"a\nb\nc\nd\n");
}

/// The rows of a phase are written between the read of its end and its end line. A row the writer
/// refuses there stops the run with the write's error: the file holds the lines ahead of that row
/// and none behind it, so no end line of its phase and no last line, and the driver takes no turn
/// and offers no request behind the phase's. The phase's end line is held the same way: where
/// the writer refuses it behind every row of the phase, the run stops with that error, the file
/// holds the phase's rows and no line behind them, and the driver makes no call of the client
/// behind the phase's.
#[test]
fn a_row_or_an_end_line_the_writer_refuses_stops_the_run_with_the_lines_ahead_of_it() {
    let case = Case::new();
    let mut rig = Rig::default();
    let whole = case.closes(&mut rig);
    let steady = whole.span("steady");
    let steady_end_us = steady.end_us.expect("the phase closes");
    let turns = rig
        .turn_ends
        .iter()
        .filter(|end_us| **end_us <= steady_end_us);
    let turns = turns.count();
    // The calls of a run through its steady phase, from the tape: a GET for each steady
    // request, and a PUT for each key of the load and for each steady request of a new key.
    let missed = |asked: &&Asked| asked.key >= POPULATION;
    let puts = case.load.len() + case.steady.iter().filter(missed).count();
    // The second row of the steady phase: the load stands closed ahead of it, and one row of its
    // own phase. And the phase's end line, behind its last row.
    let row = whole.line_of("steady", 1);
    assert_eq!(whole.lines[row], steady.rows[1].line);
    let end = whole.line_of("steady", steady.rows.len());
    let ends = "{\"phase\":\"steady\",\"end_us\":";
    assert!(whole.lines[end].starts_with(ends), "{}", whole.lines[end]);
    for refused in [row, end] {
        let mut rig = Rig::default();
        let mut out = Refusing {
            out: Vec::new(),
            lines: 0,
            refuses: Some(refused),
        };
        let ended = super::drive(&mut rig, &case.tape, false, None, &mut out);
        // The run stops with the error the writer gave, and no other of the driver's own.
        let Err(Stop::Write(error)) = ended else {
            panic!("line {refused}: {ended:?}");
        };
        let refusal = (error.kind(), error.to_string());
        let given = "the writer takes no byte of this line".to_owned();
        assert_eq!(refusal, (io::ErrorKind::Other, given));
        assert_eq!(out.refuses, None, "the writer refused line {refused}");
        let text = String::from_utf8(out.out).expect("the samples file is UTF-8");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines, whole.lines[..refused]);
        assert_eq!(
            rig.turn_ends.len(),
            turns,
            "line {refused}: no turn behind the steady phase's"
        );
        assert_eq!(
            (rig.gets.len(), rig.puts.len()),
            (case.steady.len(), puts),
            "line {refused}: no offer behind the steady phase's"
        );
    }
}
