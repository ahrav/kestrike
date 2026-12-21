//! The reader of form 2 on the form's own fixture lines and on lines outside the form.

use super::super::fixtures::{Desk, driver, number, rows, with};
use super::*;

/// The fixture lines of form 2, with `H` in the place of the workload file's digest. The run's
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
#[test]
fn the_reader_takes_the_form_s_fixture_lines_each_as_the_form_states_it() {
    let span = |line, begin_us, end_us, entries| Span {
        line,
        begin_us,
        end_us,
        entries,
    };
    let steady = vec![
        row([100, 100, 100, 160], false, 0, Outcome::Hit, 1),
        row([1766, 1768, 1770, 1800], false, 1, Outcome::Miss, 2),
        row([1766, 1800, 1800, 1900], true, 1, Outcome::Acked, 3),
    ];
    let expected = Driven {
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
        closing: Closing {
            hits: 2,
            compared_bytes: 16480,
            fills: 2,
            read_back: 1,
        },
    };
    assert_eq!(read(fixture().as_bytes()), Ok(expected));
    let unreported = fixture().replace(",1,1,130]", ",1,1,null]");
    assert_eq!(fixture().matches(",1,1,130]").count(), 1);
    assert_eq!(read(unreported.as_bytes()), read(fixture().as_bytes()));
    let flown = fixture().replace(",2,1,null]", ",2,7,null]");
    let flown = read(flown.as_bytes()).expect("a row beside six others in flight reads");
    assert_eq!(flown.spans[1].entries[1].in_flight, 7);
    let named = fixture().replace("\"members\":{}", "\"members\":{\"b\":2,\"a\":1}");
    let named = read(named.as_bytes()).expect("a header with members reads");
    assert_eq!(named.members, [("b".to_owned(), 2), ("a".to_owned(), 1)]);
    let long = "m".repeat(LINE_MAX_BYTES);
    let wide = fixture().replace("\"members\":{}", &format!("\"members\":{{\"{long}\":7}}"));
    let wide = read(wide.as_bytes()).expect("a header past a row's bound and inside its own reads");
    assert_eq!(wide.members, [(long, 7)]);
    let debug = fixture().replace("\"debug_assertions\":false}", "\"debug_assertions\":true}");
    let debug = read(debug.as_bytes()).expect("a header of a driver with debug assertions reads");
    assert!(debug.debug_assertions);
    // The fixture's header holds no member `caller`; a header that states one reads with its
    // word, whatever the word.
    for word in ["polling", "waiting"] {
        let stated = format!("\"caller\":\"{word}\",\"debug_assertions\":false}}");
        let stated = fixture().replace("\"debug_assertions\":false}", &stated);
        let stated = read(stated.as_bytes()).expect("a header that states its caller reads");
        assert_eq!(stated.caller.as_deref(), Some(word));
    }
    let unowned = fixture().replace(",1800,0,3,", ",1800,null,3,");
    let unowned = read(unowned.as_bytes()).expect("a row with no owner reads");
    assert_eq!(unowned.spans[1].entries[2].owner, None);
    let waited = LOAD_ROW
        .replace("[0,0,40,", "[1,1,40,")
        .replace("null,0,0,", "null,1,0,");
    let waited = fixture().replace(LOAD_ROW, &waited);
    let waited = read(waited.as_bytes()).expect("a load row intended at its start reads");
    assert_eq!(waited.spans[0].entries[0].start_us, 1);
    let spaced = fixture()
        .replace(
            LOAD_ROW,
            "[0 , 0,\t40, \"fill\",0,8192,\"acked\",null,0,0,0,1,null ]",
        )
        .replace("\"seed\":", "\"seed\" : ");
    assert_eq!(read(spaced.as_bytes()), read(fixture().as_bytes()));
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
/// its phase's end, a line behind the closing line, a line longer than its bound, a line with a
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
    let early = |line: u64, phase: &str| {
        format!(
            "line {line}: is a row of the closed phase {phase} whose intended send is earlier \
             than its start"
        )
    };
    for (from, to, refusal) in [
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
