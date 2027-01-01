//! The reader of form 2 on the form's own fixture lines and on lines outside the form.

use super::super::fixtures::{Desk, driver, number, rows, with};
use super::*;

/// The fixture lines of the earlier form of a driver's file, whose phase lines state no
/// counters, with `H` in the place of the workload file's digest. The run's
/// fifth admitted call is the read-back of the steady fill, which writes no row, so the rows'
/// `order` passes over 4.
const FIXTURE: &str = r#"{"form":2,"kind":"io2-served","seed":1,"workload_sha256":"H","run":"fixture","members":{},"zero_unix_us":0,"patches":null,"debug_assertions":false}
{"phase":"load","begin_us":0}
[0,0,40,"fill",0,8192,"acked",null,0,0,0,1,null]
{"phase":"load","end_us":50}
{"phase":"steady","begin_us":100}
[100,100,160,"get",0,8192,"hit",8240,100,0,1,1,130]
[1766,1770,1800,"get",1,8192,"miss",null,1768,0,2,1,null]
[1766,1800,1900,"fill",1,8192,"acked",null,1800,0,3,1,1850]
{"phase":"steady","end_us":2000}
{"phase":"saturation","begin_us":2000}
[2000,2000,2050,"get",0,8192,"hit",8240,2000,0,5,1,null]
{"phase":"saturation","end_us":2100}
{"closed":{"hits":2,"compared_bytes":16480,"fills":2,"read_back":1}}
"#;

fn fixture() -> String {
    FIXTURE.replace("\"H\"", &format!("\"{}\"", "ab".repeat(32)))
}

/// What the two lines of the load of [`counted`] state of the client's counters: a client that
/// reads no port and keeps no counter. Behind it each of the two lines states its count of the
/// poll's turns, as [`LOAD`] gives it.
const NONE: &str = r#""counters":[null,null,null,null,null,null],"handle_counters":{}"#;

/// The counts of the poll's turns on the load's opening and on its closing line of
/// [`counted`]: no turn ahead of the load, and five behind it, under the steady phase's seven.
const LOAD: [u64; 2] = [0, 5];

/// The load's opening line of [`counted`], with its line feed.
fn load_opening() -> String {
    let turns = LOAD[0];
    format!("{{\"phase\":\"load\",\"begin_us\":0,{NONE},\"poll_turns\":{turns}}}\n")
}

/// What each later phase line of [`counted`] states, in the file's order: the opening and the
/// closing line of the steady phase, of the read-back and of the saturation. The port's third
/// count is missing by itself, its fourth falls over the steady phase, the client names
/// two counters of its own, and each line states the count of the poll's turns, which does not
/// fall from a phase's opening line to its closing line.
const COUNTED: [&str; 6] = [
    r#""counters":[0,10,null,3,0,0],"handle_counters":{"fetch.get_retries":1,"fetch.outcomes.complete":1},"poll_turns":7"#,
    r#""counters":[0,25,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":3},"poll_turns":26"#,
    r#""counters":[0,25,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":3},"poll_turns":26"#,
    r#""counters":[0,26,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":4},"poll_turns":27"#,
    r#""counters":[0,26,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":4},"poll_turns":27"#,
    r#""counters":[0,27,null,2,0,1],"handle_counters":{"fetch.get_retries":4,"fetch.outcomes.complete":5},"poll_turns":29"#,
];

/// The lines of [`fixture`] in the form whose phase lines state the client's counters, the
/// lines the driver's writer gives the same values: each phase line with its two members and
/// its count of the poll's turns
/// behind its stamp, and the read-back's two lines between the steady phase and the
/// saturation.
fn counted() -> String {
    let [steady, closed, opens, closes, saturation, last] = COUNTED;
    let pair = format!(
        "{{\"phase\":\"read_back\",\"begin_us\":2000,{opens}}}\n\
         {{\"phase\":\"read_back\",\"end_us\":2000,{closes}}}\n\
         {{\"phase\":\"saturation\",\"begin_us\":2000,{saturation}}}\n"
    );
    let [ahead, behind] = LOAD;
    let stated = [
        (
            "\"begin_us\":0}",
            format!("\"begin_us\":0,{NONE},\"poll_turns\":{ahead}}}"),
        ),
        (
            "\"end_us\":50}",
            format!("\"end_us\":50,{NONE},\"poll_turns\":{behind}}}"),
        ),
        ("\"begin_us\":100}", format!("\"begin_us\":100,{steady}}}")),
        ("\"end_us\":2000}", format!("\"end_us\":2000,{closed}}}")),
        ("{\"phase\":\"saturation\",\"begin_us\":2000}\n", pair),
        ("\"end_us\":2100}", format!("\"end_us\":2100,{last}}}")),
    ];
    let mut text = fixture();
    for (from, to) in stated {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replace(from, &to);
    }
    text
}

/// The counters a phase line states, from the port's six counts and the client's two counters
/// of [`COUNTED`].
fn snapshot(port: [Option<u64>; 6], [retries, complete]: [u64; 2]) -> Snapshot {
    Snapshot {
        port,
        handle: vec![
            ("fetch.get_retries".to_owned(), retries),
            ("fetch.outcomes.complete".to_owned(), complete),
        ],
    }
}

/// A row of the fixture: its intended send, first attempt, start and end, with the fixture's
/// body size and owner, its `order` and the fixture's one request in flight.
fn row(times: [u64; 4], fill: bool, key: u64, outcome: Outcome, order: u64) -> Entry {
    let [intended_us, attempted_us, start_us, end_us] = times;
    Entry {
        intended_us,
        start_us,
        end_us,
        fill,
        key,
        bytes: 8192,
        outcome,
        compared: (outcome == Outcome::Hit).then_some(8240),
        attempted_us,
        owner: Some(0),
        order,
        in_flight: 1,
    }
}

/// The reader takes the form's fixture lines, each member as the form states it: the header's
/// members, each phase's stamps and line, each row's members and the closing line's counts. A
/// header whose `patches` is `null` gives the file the mark of a writer that linked no install.
/// The reader takes an instant of the engine's admission or `null` in a row's last place and
/// keeps neither, so two files that differ there alone read as one.
///
/// The lines in the form whose phase lines state counters read as the file with each
/// phase's two readings beside it: six counts of the port, a `null` as a missing count and
/// never as 0, and the client's counters under their names in the line's order. The read-back's
/// two lines are held to their form and kept for nothing, so the file reads three phases and
/// the saturation's place among the lines is two further on. A phase line's count of the
/// poll's turns is held to a whole number and to the kind's rule on a candidate's file, and
/// kept for the record: the file reads with each
/// phase's two counts as its lines state them, and the file is refused with the count taken off the steady phase's opening
/// line, and with the saturation's closing count fallen under its opening one. The same rows
/// in the earlier form, whose phase lines state a stamp alone, read as that form: no count is
/// asked of a file that states no counters.
#[test]
fn the_reader_takes_the_form_s_fixture_lines_each_as_the_form_states_it() {
    let span = |line, begin_us, end_us, entries| Span {
        line,
        begin_us,
        end_us,
        entries,
        counters: None,
        poll: Polled::default(),
    };
    let steady = vec![
        row([100, 100, 100, 160], false, 0, Outcome::Hit, 1),
        row([1766, 1768, 1770, 1800], false, 1, Outcome::Miss, 2),
        row([1766, 1800, 1800, 1900], true, 1, Outcome::Acked, 3),
    ];
    let mut expected = Driven {
        kind: "io2-served".to_owned(),
        seed: 1,
        workload_sha256: "ab".repeat(32),
        name: "fixture".to_owned(),
        members: Vec::new(),
        zero_unix_us: 0,
        caller: None,
        debug_assertions: false,
        mark: Some(NO_INSTALL),
        spans: vec![
            span(
                2,
                0,
                50,
                vec![row([0, 0, 0, 40], true, 0, Outcome::Acked, 0)],
            ),
            span(5, 100, 2000, steady),
            span(
                10,
                2000,
                2100,
                vec![row([2000, 2000, 2000, 2050], false, 0, Outcome::Hit, 5)],
            ),
        ],
        pages: [None, None],
        closing: Closing {
            hits: 2,
            compared_bytes: 16480,
            fills: 2,
            read_back: 1,
        },
    };
    assert_eq!(read(fixture().as_bytes()).as_ref(), Ok(&expected));
    let port = |second, fourth, last| {
        [
            Some(0),
            Some(second),
            None,
            Some(fourth),
            Some(0),
            Some(last),
        ]
    };
    let stated = [
        [Snapshot::default(), Snapshot::default()],
        [
            snapshot(port(10, 3, 0), [1, 1]),
            snapshot(port(25, 2, 1), [4, 3]),
        ],
        [
            snapshot(port(26, 2, 1), [4, 4]),
            snapshot(port(27, 2, 1), [4, 5]),
        ],
    ];
    for (span, counters) in expected.spans.iter_mut().zip(stated) {
        span.counters = Some(counters);
    }
    expected.spans[0].poll.turns = LOAD.map(Some);
    expected.spans[1].poll.turns = [Some(7), Some(26)];
    expected.spans[2].poll.turns = [Some(27), Some(29)];
    expected.spans[2].line = 12;
    assert_eq!(read(counted().as_bytes()).as_ref(), Ok(&expected));
    for (from, to, refusal) in [
        (
            ",\"poll_turns\":7}",
            "}",
            "line 5: is the opening line of the phase steady and states no poll_turns",
        ),
        (
            ",\"poll_turns\":29}",
            ",\"poll_turns\":1}",
            "line 14: is the closing line of the phase saturation whose poll_turns, 1, stands under \
             the 27 of its opening line",
        ),
    ] {
        assert_eq!(counted().matches(from).count(), 1, "{from}");
        let other = counted().replace(from, to);
        assert_eq!(read(other.as_bytes()), Err(refusal.to_owned()), "{to}");
    }
    // A phase line holds the names a client gives, so it is held to the bound of a line that
    // holds an object and not to a row's: a line of 300 counters, past a row's bound, reads
    // with each of them, and one past the object's bound is refused at its line.
    let many = |count: usize| {
        let named: Vec<String> = (0..count)
            .map(|at| format!("\"counter.{at}\":{at}"))
            .collect();
        let line = load_opening();
        let wide = line.replace(
            "\"handle_counters\":{}",
            &format!("\"handle_counters\":{{{}}}", named.join(",")),
        );
        assert_eq!(counted().matches(&line).count(), 1);
        (counted().replace(&line, &wide), wide.len())
    };
    let (wide, length) = many(300);
    assert!(
        length > LINE_MAX_BYTES && length < HEADER_MAX_BYTES,
        "{length}"
    );
    let wide = read(wide.as_bytes()).expect("a phase line past a row's bound reads");
    let named = &wide.spans[0]
        .counters
        .as_ref()
        .expect("the load states counters")[0]
        .handle;
    assert_eq!(
        (named.len(), &named[299]),
        (300, &("counter.299".to_owned(), 299))
    );
    let (past, length) = many(5_000);
    assert!(length > HEADER_MAX_BYTES, "{length}");
    let refusal = format!("line 2: is longer than {HEADER_MAX_BYTES} bytes");
    assert_eq!(read(past.as_bytes()), Err(refusal));
    // The bound itself: a phase line of exactly 65,536 bytes ahead of its line feed reads, and
    // one of a byte more is refused at its line.
    let edge = |bytes: usize| {
        let line = load_opening();
        let frame = line.replace("\"handle_counters\":{}", "\"handle_counters\":{\"\":0}");
        // One counter's name fills the line to its length.
        let name = "a".repeat(bytes + 1 - frame.len());
        let wide = frame.replace("{\"\":0}", &format!("{{\"{name}\":0}}"));
        assert_eq!(wide.len(), bytes + 1, "the line and its line feed");
        counted().replace(&line, &wide)
    };
    let at_bound = read(edge(65_536).as_bytes());
    assert!(at_bound.is_ok(), "a line at the bound reads: {at_bound:?}");
    let refusal = "line 2: is longer than 65536 bytes".to_owned();
    assert_eq!(read(edge(65_537).as_bytes()), Err(refusal));
    let unreported = counted().replace(",1,1,130]", ",1,1,null]");
    assert_eq!(counted().matches(",1,1,130]").count(), 1);
    assert_eq!(read(unreported.as_bytes()), read(counted().as_bytes()));
    let flown = counted().replace(",2,1,null]", ",2,7,null]");
    let flown = read(flown.as_bytes()).expect("a row beside six others in flight reads");
    assert_eq!(flown.spans[1].entries[1].in_flight, 7);
    let named = counted().replace("\"members\":{}", "\"members\":{\"b\":2,\"a\":1}");
    let named = read(named.as_bytes()).expect("a header with members reads");
    assert_eq!(named.members, [("b".to_owned(), 2), ("a".to_owned(), 1)]);
    let long = "m".repeat(LINE_MAX_BYTES);
    let wide = counted().replace("\"members\":{}", &format!("\"members\":{{\"{long}\":7}}"));
    let wide = read(wide.as_bytes()).expect("a header past a row's bound and inside its own reads");
    assert_eq!(wide.members, [(long, 7)]);
    let debug = counted().replace("\"debug_assertions\":false}", "\"debug_assertions\":true}");
    let debug = read(debug.as_bytes()).expect("a header of a driver with debug assertions reads");
    assert!(debug.debug_assertions);
    // The fixture's header holds no member `caller`; a header that states one reads with its
    // word, whatever the word.
    for word in ["polling", "waiting"] {
        let stated = format!("\"caller\":\"{word}\",\"debug_assertions\":false}}");
        let stated = counted().replace("\"debug_assertions\":false}", &stated);
        let stated = read(stated.as_bytes()).expect("a header that states its caller reads");
        assert_eq!(stated.caller.as_deref(), Some(word));
    }
    let unowned = counted().replace(",1800,0,3,", ",1800,null,3,");
    let unowned = read(unowned.as_bytes()).expect("a row with no owner reads");
    assert_eq!(unowned.spans[1].entries[2].owner, None);
    let waited = LOAD_ROW
        .replace("[0,0,40,", "[1,1,40,")
        .replace("null,0,0,", "null,1,0,");
    let waited = counted().replace(LOAD_ROW, &waited);
    let waited = read(waited.as_bytes()).expect("a load row intended at its start reads");
    assert_eq!(waited.spans[0].entries[0].start_us, 1);
    let spaced = counted()
        .replace(
            LOAD_ROW,
            "[0 , 0,\t40, \"fill\",0,8192,\"acked\",null,0,0,0,1,null ]",
        )
        .replace("\"seed\":", "\"seed\" : ");
    assert_eq!(read(spaced.as_bytes()), read(counted().as_bytes()));
}

const LOAD_ROW: &str = "[0,0,40,\"fill\",0,8192,\"acked\",null,0,0,0,1,null]";

/// The saturation's row of the fixture.
const SATURATION_ROW: &str = "[2000,2000,2050,\"get\",0,8192,\"hit\",8240,2000,0,5,1,null]";

/// The reader refuses, at its line, a row whose four times are out of order, a row intended
/// before its phase begins, a closed-loop row started behind its first attempt, a row of the
/// load or of the saturation whose intended send is earlier than its start, with the phase's
/// name, where the fixture's steady miss, intended ahead of its start, reads, a GET that
/// ended as `acked` and a fill that ended as a miss, an owner or a
/// `zero_unix_us` that is no whole number, a `compared` beside another outcome than a hit, a GET
/// in `load`, a fill in `saturation`, a phase out of order or closed before it begins, a row past
/// its phase's end, a row between two phases, a row behind the third phase's end, a second
/// opening line over an open phase, a line behind the closing line, a line longer than its bound, a line with a
/// blank ahead of its value or a carriage return behind it, line 1 among them, a member over
/// the form's in the header, in a phase line and in the closing line, a closing line ahead of
/// the third phase's end, inside an open phase and behind two closed ones, a `failed` line
/// whose phase or cause is outside the form's words or whose key or offset is no whole number,
/// a header whose digest is no SHA-256 or whose `run` is no text, a header that holds no member
/// `debug_assertions`, under that name, or holds it as another value than a boolean, a header
/// whose `caller` is no text or that holds a tenth member beside it, a header
/// that holds no member `patches` or holds it as a number, a row with one member fewer or one
/// more than the form's thirteen, a row whose `order` is no whole number, whose `in_flight` is
/// 0 or whose `engine_us` is neither a whole number nor `null`, and a file
/// with
/// no final line feed. A file that ends ahead of its closing line is refused with no line
/// number.
#[test]
fn the_reader_refuses_a_line_outside_the_form_at_its_number() {
    let steady = "is no row of the phase steady in form 2";
    let load = "line 3: is no row of the phase load in form 2";
    let long = LOAD_ROW.replace(",null]", &format!(",{}null]", " ".repeat(LINE_MAX_BYTES)));
    let indented = format!(" {LOAD_ROW}");
    let saturation_end = "{\"phase\":\"saturation\",\"end_us\":2100}";
    let last_phase_row = format!("{SATURATION_ROW}\n{saturation_end}");
    let last_phase = format!("{{\"phase\":\"saturation\",\"begin_us\":2000}}\n{last_phase_row}\n");
    let (digest, unhexed) = ("ab".repeat(32), "zz".repeat(32));
    let closing = "{\"closed\":{\"hits\":2,\"compared_bytes\":16480,\"fills\":2,\"read_back\":1}}";
    let unfailed = "line 13: is no failed line of form 2";
    let unheaded = "line 1: is no header of form 2";
    let load_begin = "{\"phase\":\"load\",\"begin_us\":0}\n";
    let load_end = "{\"phase\":\"load\",\"end_us\":50}\n";
    let between = format!("{load_end}{LOAD_ROW}\n");
    let behind = format!("{saturation_end}\n{SATURATION_ROW}\n");
    let reopened = load_begin.repeat(2);
    let outside = "holds a row outside a phase";
    let early = |line: u64, phase: &str| {
        format!(
            "line {line}: is a row of the closed phase {phase} whose intended send is earlier \
             than its start"
        )
    };
    for (from, to, refusal) in [
        (load_end, between.as_str(), format!("line 5: {outside}")),
        (
            "{\"phase\":\"saturation\",\"end_us\":2100}\n",
            behind.as_str(),
            format!("line 13: {outside}"),
        ),
        (
            load_begin,
            reopened.as_str(),
            "line 3: is no phase line the file's order admits".to_owned(),
        ),
        (
            LOAD_ROW,
            "[0,1,40,\"fill\",0,8192,\"acked\",null,1,0,0,1,null]",
            early(3, "load"),
        ),
        (
            SATURATION_ROW,
            "[2000,2001,2050,\"get\",0,8192,\"hit\",8240,2001,0,5,1,null]",
            early(11, "saturation"),
        ),
        (
            LOAD_ROW,
            long.as_str(),
            format!("line 3: is longer than {LINE_MAX_BYTES} bytes"),
        ),
        (
            LOAD_ROW,
            indented.as_str(),
            "line 3: holds white space around its value".to_owned(),
        ),
        (",0,1,null]", ",0,1]", load.to_owned()),
        (",0,1,null]", ",0,1,null,null]", load.to_owned()),
        (",0,1,null]", ",null,1,null]", load.to_owned()),
        (",0,1,null]", ",0,0,null]", load.to_owned()),
        (",0,1,null]", ",0,1,\"x\"]", load.to_owned()),
        (",0,1,null]", ",0,1,-1]", load.to_owned()),
        (
            "\"patches\":null,",
            "",
            "line 1: is a header that holds no member patches".to_owned(),
        ),
        ("\"patches\":null,", "\"patches\":7,", unheaded.to_owned()),
        (
            "{\"phase\":\"load\",\"end_us\":50}\n",
            "{\"phase\":\"load\",\"end_us\":50}\r\n",
            "line 4: holds white space around its value".to_owned(),
        ),
        (
            "}\n{\"phase\":\"load\",\"begin_us\"",
            "}\r\n{\"phase\":\"load\",\"begin_us\"",
            "line 1: holds white space around its value".to_owned(),
        ),
        ("[100,100,160,", "[99,100,160,", format!("line 6: {steady}")),
        (
            last_phase_row.as_str(),
            "{\"phase\":\"saturation\",\"end_us\":1999}",
            "line 11: closes its phase before its begin_us".to_owned(),
        ),
        ("8240,100,0,1,", "8240,99,0,1,", format!("line 6: {steady}")),
        ("null,1768,0,", "null,1771,0,", format!("line 7: {steady}")),
        ("[100,100,160,", "[100,100,99,", format!("line 6: {steady}")),
        (",1768,0,2,", ",1768,-1,2,", format!("line 7: {steady}")),
        (",1768,0,2,", ",1768,\"a\",2,", format!("line 7: {steady}")),
        (
            "\"miss\",null,",
            "\"miss\",8240,",
            format!("line 7: {steady}"),
        ),
        (
            "\"hit\",8240,100,",
            "\"hit\",null,100,",
            format!("line 6: {steady}"),
        ),
        ("[0,0,40,\"fill\"", "[0,1,40,\"fill\"", load.to_owned()),
        (
            "[0,0,40,\"fill\",0,8192,\"acked\"",
            "[0,0,40,\"get\",0,8192,\"miss\"",
            load.to_owned(),
        ),
        (
            "[2000,2000,2050,\"get\",0,8192,\"hit\",8240,",
            "[2000,2000,2050,\"fill\",0,8192,\"acked\",null,",
            "line 11: is no row of the phase saturation in form 2".to_owned(),
        ),
        (
            "\"zero_unix_us\":0,",
            "\"zero_unix_us\":0.5,",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "\"zero_unix_us\":0,",
            "\"zero_unix_us\":null,",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "\"members\":{}",
            "\"members\":{\"a\":-1}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "[100,100,160,\"get\",0,8192,\"hit\",8240,",
            "[100,100,160,\"get\",0,8192,\"acked\",null,",
            format!("line 6: {steady}"),
        ),
        (
            "[100,100,160,\"get\",0,8192,\"hit\",8240,",
            "[100,100,160,\"get\",0,8192,\"mismatched\",null,",
            format!("line 6: {steady}"),
        ),
        (
            "\"fill\",1,8192,\"acked\",",
            "\"fill\",1,8192,\"miss\",",
            format!("line 8: {steady}"),
        ),
        (
            "\"debug_assertions\":false}",
            "\"debug_assertions\":false,\"spare\":0}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            ",\"debug_assertions\":false}",
            "}",
            "line 1: is a header that holds no member debug_assertions".to_owned(),
        ),
        (
            "\"debug_assertions\":false}",
            "\"debug_assertion\":false}",
            "line 1: is a header that holds no member debug_assertions".to_owned(),
        ),
        (
            "\"debug_assertions\":false}",
            "\"debug_assertions\":0}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "\"debug_assertions\":false}",
            "\"debug_assertions\":\"false\"}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "\"debug_assertions\":false}",
            "\"caller\":7,\"debug_assertions\":false}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "\"debug_assertions\":false}",
            "\"caller\":\"polling\",\"debug_assertions\":false,\"spare\":0}",
            "line 1: is no header of form 2".to_owned(),
        ),
        (
            "{\"phase\":\"load\",\"end_us\":50}",
            "{\"phase\":\"load\",\"end_us\":50,\"spare\":0}",
            "line 4: is no phase line the file's order admits".to_owned(),
        ),
        (
            "\"read_back\":1}}",
            "\"read_back\":1,\"spare\":0}}",
            "line 13: is no closing line of form 2".to_owned(),
        ),
        (
            "{\"phase\":\"saturation\",\"end_us\":2100}\n",
            "",
            "line 12: closes a file ahead of its third phase's end".to_owned(),
        ),
        (
            last_phase.as_str(),
            "",
            "line 10: closes a file ahead of its third phase's end".to_owned(),
        ),
        (
            closing,
            "{\"failed\":{\"phase\":\"warm\",\"key\":1,\"why\":\"differs\",\"offset\":0}}",
            unfailed.to_owned(),
        ),
        (
            closing,
            "{\"failed\":{\"phase\":\"steady\",\"key\":1,\"why\":\"lost\",\"offset\":0}}",
            unfailed.to_owned(),
        ),
        (
            closing,
            "{\"failed\":{\"phase\":\"steady\",\"key\":\"k\",\"why\":\"differs\",\"offset\":0}}",
            unfailed.to_owned(),
        ),
        (
            closing,
            "{\"failed\":{\"phase\":\"steady\",\"key\":1,\"why\":\"differs\",\"offset\":\"x\"}}",
            unfailed.to_owned(),
        ),
        (digest.as_str(), unhexed.as_str(), unheaded.to_owned()),
        ("\"run\":\"fixture\"", "\"run\":7", unheaded.to_owned()),
        (
            "{\"phase\":\"steady\",\"begin_us\":100}",
            "{\"phase\":\"saturation\",\"begin_us\":100}",
            "line 5: is no phase line the file's order admits".to_owned(),
        ),
        (
            "\"begin_us\":100}",
            "\"begin_us\":49}",
            "line 5: begins before the end of the phase before it".to_owned(),
        ),
        (
            "\"end_us\":50}",
            "\"end_us\":39}",
            "line 3: ends after its phase's end_us".to_owned(),
        ),
        (
            "\"read_back\":1}}\n",
            "\"read_back\":1}}\n[]\n",
            "line 14: stands behind the closing line".to_owned(),
        ),
        (
            "{\"closed\"",
            "{\"shut\"",
            "line 13: is no phase line the file's order admits".to_owned(),
        ),
        (
            "\"read_back\":1}}\n",
            "\"read_back\":1}}",
            "line 13: ends with no line feed".to_owned(),
        ),
        (
            "{\"closed\":{\"hits\":2,\"compared_bytes\":16480,\"fills\":2,\"read_back\":1}}\n",
            "",
            "the file holds no closing line".to_owned(),
        ),
    ] {
        let fixture = fixture();
        assert_eq!(fixture.matches(from).count(), 1, "{from} stands once");
        let changed = fixture.replace(from, to);
        assert_eq!(read(changed.as_bytes()), Err(refusal), "{from} to {to}");
    }
}

/// The first phase line of a file states its form, and the reader holds every later phase line
/// to that form whole, so no file reads that is half of one form and half of the other.
///
/// In a file whose phase lines state counters it refuses, at its line: a phase line that
/// states none, or one of the two members alone; a `counters` of five or of seven counts, one
/// that is no array, and one with a count that is neither a whole number nor `null`; a
/// `handle_counters` that is no object or that holds another value than a whole number; a
/// `poll_turns` that is no whole number, `null` among them, and a member beside it; a file
/// without the read-back's two lines, or with the first of them alone; a pair one of whose
/// lines states a stamp alone, a `counters` of five counts or a counter that is no whole
/// number, since the read-back's lines are phase lines of the file's form; a second pair; a
/// row between the two lines; and a pair whose stamps stand out of the file's order. A run
/// that stopped in its read-back is refused by its failed line, which stands behind the
/// pair's opening line.
///
/// In a file of the earlier form it refuses a phase line that states counters or the count of
/// the poll's turns and the read-back's two lines, and a file that states counters on its
/// first phase line alone is refused at its second.
#[test]
fn the_reader_holds_every_phase_line_to_the_form_of_the_file_s_first_one() {
    let admits = "is no phase line the file's order admits";
    let [steady, closed, opens, closes, ..] = COUNTED;
    let line = |phase: &str, edge: &str, at: u64, counted: &str| {
        format!("{{\"phase\":\"{phase}\",\"{edge}_us\":{at},{counted}}}\n")
    };
    let bare = |phase: &str, edge: &str, at: u64| {
        format!("{{\"phase\":\"{phase}\",\"{edge}_us\":{at}}}\n")
    };
    let pair = line("read_back", "begin", 2000, opens) + &line("read_back", "end", 2000, closes);
    let row = format!("{SATURATION_ROW}\n");
    let between = line("read_back", "begin", 2000, opens) + &row;
    let failed =
        "{\"failed\":{\"phase\":\"read_back\",\"key\":1,\"why\":\"miss\",\"offset\":null}}\n";
    let stopped = format!("{}{failed}", line("read_back", "begin", 2000, opens));
    let tail = counted();
    let (_, tail) = tail.split_once(&pair).expect("the pair stands");
    let both = "\"counters\":[0,10,null,3,0,0],\"handle_counters\":";
    let table: Vec<(String, String, String)> = vec![
        (
            line("steady", "end", 2000, closed),
            bare("steady", "end", 2000),
            format!("line 9: {admits}"),
        ),
        (
            format!(",{steady}}}"),
            ",\"counters\":[0,10,null,3,0,0]}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            format!(",{steady}}}"),
            ",\"handle_counters\":{}}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            "[0,10,null,3,0,0]".to_owned(),
            "[0,10,null,3,0]".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            "[0,10,null,3,0,0]".to_owned(),
            "[0,10,null,3,0,0,0]".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            "[0,10,null,3,0,0]".to_owned(),
            "[0,10,\"x\",3,0,0]".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            "[0,10,null,3,0,0]".to_owned(),
            "[0,-10,null,3,0,0]".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            "[0,10,null,3,0,0]".to_owned(),
            "{\"0\":0}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            format!("{both}{{\"fetch.get_retries\":1,"),
            format!("{both}{{\"fetch.get_retries\":null,"),
            format!("line 5: {admits}"),
        ),
        (
            format!("{both}{{\"fetch.get_retries\":1,"),
            format!("{both}{{\"fetch.get_retries\":\"1\","),
            format!("line 5: {admits}"),
        ),
        (
            format!("{both}{{\"fetch.get_retries\":1,\"fetch.outcomes.complete\":1}}"),
            format!("{both}[]"),
            format!("line 5: {admits}"),
        ),
        (
            ",\"poll_turns\":7}".to_owned(),
            ",\"poll_turns\":null}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            ",\"poll_turns\":7}".to_owned(),
            ",\"poll_turns\":\"7\"}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            ",\"poll_turns\":7}".to_owned(),
            ",\"poll_turns\":-7}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (
            ",\"poll_turns\":7}".to_owned(),
            ",\"poll_turns\":7,\"spare\":0}".to_owned(),
            format!("line 5: {admits}"),
        ),
        // A fifth member of another name: the polling thread's three readings alone stand behind
        // the two.
        (
            ",\"poll_turns\":7}".to_owned(),
            ",\"poll_spins\":7}".to_owned(),
            format!("line 5: {admits}"),
        ),
        (pair.clone(), String::new(), format!("line 10: {admits}")),
        (
            pair.clone(),
            line("read_back", "begin", 2000, opens),
            format!("line 11: {admits}"),
        ),
        (
            pair.clone(),
            bare("read_back", "begin", 2000) + &line("read_back", "end", 2000, closes),
            format!("line 10: {admits}"),
        ),
        (
            pair.clone(),
            line("read_back", "begin", 2000, opens) + &bare("read_back", "end", 2000),
            format!("line 11: {admits}"),
        ),
        // The reader keeps nothing of the pair's two lines and holds their members as it holds
        // a phase's: a `counters` of five counts on the opening line, a counter that is no
        // whole number on the closing one.
        (
            format!("\"begin_us\":2000,{opens}"),
            format!("\"begin_us\":2000,{}", opens.replace(",0,1]", ",0]")),
            format!("line 10: {admits}"),
        ),
        (
            format!("\"read_back\",\"end_us\":2000,{closes}"),
            format!(
                "\"read_back\",\"end_us\":2000,{}",
                closes.replace("\"fetch.get_retries\":4", "\"fetch.get_retries\":null")
            ),
            format!("line 11: {admits}"),
        ),
        (
            pair.clone(),
            format!("{pair}{pair}"),
            format!("line 12: {admits}"),
        ),
        (
            pair.clone(),
            between + &line("read_back", "end", 2000, closes),
            "line 11: is a row between the read-back's two lines".to_owned(),
        ),
        (
            line("read_back", "begin", 2000, opens),
            line("read_back", "begin", 1999, opens),
            "line 10: begins before the end of the phase before it".to_owned(),
        ),
        (
            pair.clone(),
            line("read_back", "begin", 2001, opens) + &line("read_back", "end", 2000, closes),
            "line 11: closes its phase before its begin_us".to_owned(),
        ),
        (
            line("read_back", "end", 2000, closes),
            line("read_back", "end", 2001, closes),
            "line 12: begins before the end of the phase before it".to_owned(),
        ),
        (
            format!("{pair}{tail}"),
            stopped,
            "line 11: the driver stopped in the phase read_back at key 1: miss, offset null"
                .to_owned(),
        ),
    ];
    for (from, to, refusal) in table {
        let counted = counted();
        assert_eq!(counted.matches(&from).count(), 1, "{from} stands once");
        let changed = counted.replace(&from, &to);
        assert_eq!(read(changed.as_bytes()), Err(refusal), "{from} to {to}");
    }
    let earlier = [
        (
            bare("steady", "begin", 100),
            line("steady", "begin", 100, steady),
            format!("line 5: {admits}"),
        ),
        (
            bare("steady", "begin", 100),
            line("steady", "begin", 100, "\"poll_turns\":7"),
            format!("line 5: {admits}"),
        ),
        (
            bare("saturation", "begin", 2000),
            bare("read_back", "begin", 2000)
                + &bare("read_back", "end", 2000)
                + &bare("saturation", "begin", 2000),
            format!("line 10: {admits}"),
        ),
        (
            bare("load", "begin", 0),
            line("load", "begin", 0, NONE),
            format!("line 4: {admits}"),
        ),
    ];
    for (from, to, refusal) in earlier {
        let fixture = fixture();
        assert_eq!(fixture.matches(&from).count(), 1, "{from} stands once");
        let changed = fixture.replace(&from, &to);
        assert_eq!(read(changed.as_bytes()), Err(refusal), "{from} to {to}");
    }
}

/// A closed loop sends a request as a slot frees, so a row of the load or of the saturation is
/// intended at its start. The command refuses the driver's fixture with one row of either
/// phase intended a microsecond ahead of its start, by the row's line with the phase's name,
/// at exit 1 with no line, so it prints no figure of that phase; with such a row in each
/// phase the load's, the first in the file, is named. Each changed row is still intended
/// behind its phase's begin. The fixture itself, whose rows of both phases are intended at
/// their starts, gives its seven lines.
///
/// The case rejects a reader that holds a closed phase's row to the order of its stamps alone.
#[test]
fn the_command_refuses_a_closed_phase_s_row_intended_ahead_of_its_start() {
    let desk = Desk::new();
    let driver = driver();
    let read = desk.lines(&driver, &[]);
    assert_eq!(read.code, 0, "{:?}", read.err);
    assert_eq!(read.out.lines().count(), 7, "{}", read.out);
    let early = |lines: &[String], phase: &str| {
        let at = rows(lines, phase).start + 5;
        let mut lines = lines.to_vec();
        lines[at] = with(&lines[at], 0, number(&lines[at], 1) - 1);
        let line = at + 1;
        let refusal = format!(
            "line {line}: is a row of the closed phase {phase} whose intended send is earlier \
             than its start"
        );
        (lines, refusal)
    };
    let (load, in_load) = early(&driver, "load");
    let (saturation, in_saturation) = early(&driver, "saturation");
    let (both, _) = early(&load, "saturation");
    for (lines, refusal) in [
        (&load, &in_load),
        (&saturation, &in_saturation),
        (&both, &in_load),
    ] {
        let ended = desk.lines(lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
        assert_eq!(ended.err.len(), 1, "{:?}", ended.err);
        assert!(ended.err[0].ends_with(refusal.as_str()), "{:?}", ended.err);
    }
}

/// A file whose phase lines state counters is one offered for a candidate, and the kind's rule
/// refuses a candidate's file that lacks
/// the count of the poll's turns at either bound of a phase or whose count falls from a phase's
/// opening line to its closing line. The made file states a count on every phase line and
/// reads. From it each fault is made alone, for the load, the steady phase and the saturation:
/// the count taken off the opening line, the count taken off the closing line, and the opening
/// line's count raised one above the closing line's. Each of the nine files is refused by the
/// line's number, the phase and the fault, the missing counts at their own lines and the fall
/// at the closing line, with both counts.
///
/// The rule asks no more. A closing count equal to its opening one reads, as the made file's
/// load with 0 on both lines does; so does a count that falls from the load's closing line to
/// the steady phase's opening line, since no order is held between two phases; and so does
/// the read-back's pair with no count on either line, with a count on one line alone and with
/// a count that falls, since the pair opens no
/// phase. The same rows in the earlier form, whose phase lines state a stamp alone and no
/// count, read: that form stands for no candidate, and the rule asks no count of it. Of two
/// faults the reader names the one that stands first in the file, a missing count ahead of a
/// fall and a fall ahead of a missing count alike, and a fault of
/// a line's form is named ahead of a fault of a count that stands before it.
///
/// The case rejects a reader that holds the member to a whole number alone, which takes all
/// nine files, and one that asks the count of every driver's file, which refuses the earlier
/// form at its line 2.
#[test]
fn the_reader_refuses_a_phase_line_with_no_count_of_the_poll_s_turns_and_a_count_that_falls() {
    let counted = counted();
    let whole = read(counted.as_bytes());
    assert!(
        whole.is_ok(),
        "a count on every phase line reads: {whole:?}"
    );
    let earlier = fixture();
    assert!(!earlier.contains("counters") && !earlier.contains("poll_turns"));
    let earlier = read(earlier.as_bytes());
    assert!(earlier.is_ok(), "the earlier form reads: {earlier:?}");
    let lines: Vec<&str> = counted.lines().collect();
    // The made file with its line `at`, counted from 1, replaced.
    let with = |changes: &[(usize, String)]| {
        let mut lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
        for (at, line) in changes {
            lines[at - 1].clone_from(line);
        }
        lines.join("\n") + "\n"
    };
    // The phase line `at` with `turns` as its count, or with none.
    let stating = |at: usize, turns: Option<u64>| {
        let (ahead, _) = lines[at - 1]
            .split_once(",\"poll_turns\":")
            .expect("the line states a count");
        let line = match turns {
            Some(turns) => format!("{ahead},\"poll_turns\":{turns}}}"),
            None => format!("{ahead}}}"),
        };
        (at, line)
    };
    let refused = |changes: &[(usize, String)]| read(with(changes).as_bytes());
    // The made file's reading with `turns` as the count that the closing line of its phase
    // `span` states: the reader keeps each phase's two counts for the record.
    let closing_on = |span: usize, turns: u64| {
        let mut made = read(counted.as_bytes());
        if let Ok(made) = &mut made {
            made.spans[span].poll.turns[1] = Some(turns);
        }
        made
    };
    // Each phase's opening line and its count, and its closing line and its count.
    let phases = [
        ("load", (2, 0), (4, 5)),
        ("steady", (5, 7), (9, 26)),
        ("saturation", (12, 27), (14, 29)),
    ];
    for (span, (phase, (opening, ahead), (closing, behind))) in phases.into_iter().enumerate() {
        let stated = |at: usize, edge: &str, turns: u64| {
            let line = lines[at - 1];
            let named = format!("{{\"phase\":\"{phase}\",\"{edge}_us\":");
            line.starts_with(&named) && line.ends_with(&format!(",\"poll_turns\":{turns}}}"))
        };
        assert!(stated(opening, "begin", ahead) && stated(closing, "end", behind));
        assert_eq!(
            refused(&[stating(opening, None)]),
            Err(format!(
                "line {opening}: is the opening line of the phase {phase} and states no poll_turns"
            ))
        );
        assert_eq!(
            refused(&[stating(closing, None)]),
            Err(format!(
                "line {closing}: is the closing line of the phase {phase} and states no poll_turns"
            ))
        );
        let above = behind + 1;
        assert_eq!(
            refused(&[stating(opening, Some(above))]),
            Err(format!(
                "line {closing}: is the closing line of the phase {phase} whose poll_turns, \
                 {behind}, stands under the {above} of its opening line"
            ))
        );
        let level = with(&[stating(closing, Some(ahead))]);
        assert_eq!(
            read(level.as_bytes()),
            closing_on(span, ahead),
            "equal counts of {phase}"
        );
    }
    // No order between two phases, and none on the read-back's two lines, which need no count.
    let between = with(&[stating(4, Some(100))]);
    assert_eq!(read(between.as_bytes()), closing_on(0, 100));
    let (opens, closes) = (10, 11);
    assert!(lines[opens - 1].starts_with("{\"phase\":\"read_back\",\"begin_us\":"));
    assert!(lines[closes - 1].starts_with("{\"phase\":\"read_back\",\"end_us\":"));
    for pair in [
        [stating(opens, None), stating(closes, None)],
        [stating(opens, None), stating(closes, Some(27))],
        [stating(opens, Some(26)), stating(closes, None)],
        [stating(opens, Some(27)), stating(closes, Some(1))],
    ] {
        assert_eq!(read(with(&pair).as_bytes()), whole);
    }
    // The first fault in the file's order is the one named, and a line's form ahead of a count.
    let first = "line 4: is the closing line of the phase load and states no poll_turns";
    assert_eq!(
        refused(&[stating(5, None), stating(4, None)]),
        Err(first.to_owned())
    );
    let row = (6, lines[5].replacen("[100,100,160,", "[99,100,160,", 1));
    assert_ne!(row.1, lines[5]);
    let formless = "line 6: is no row of the phase steady in form 2";
    assert_eq!(refused(&[stating(2, None), row]), Err(formless.to_owned()));
    // A fall ahead of a missing count, and a missing count ahead of a fall, each in two phases.
    let fall = "line 4: is the closing line of the phase load whose poll_turns, 5, stands under the 6 \
                of its opening line";
    assert_eq!(
        refused(&[stating(2, Some(6)), stating(5, None)]),
        Err(fall.to_owned())
    );
    let missing = "line 2: is the opening line of the phase load and states no poll_turns";
    assert_eq!(
        refused(&[stating(2, None), stating(5, Some(27))]),
        Err(missing.to_owned())
    );
}
