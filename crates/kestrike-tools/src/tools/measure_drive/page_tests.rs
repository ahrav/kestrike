//! The driver's asks of the volume's statistics page. A client that answers writes its two
//! groups around the saturation's two lines, each line as given; neither ask stands inside the
//! span and no other phase asks; a client that answers none writes the bytes the driver wrote
//! ahead of the call; and a group outside the interface's form stops the run. The groups are
//! written here in the raw volume case's forms.

use std::collections::BTreeMap;

use super::span_tests::{from_begin, tape};
use super::support_tests::{Case, Rig};
use super::{Admission, Bound, Client, Counters, Decided, Phase, StandIn, Stop, drive};
use crate::measure::sha256;

/// A reading that returned a page, as its three lines, and one that gave none, as its one.
const OPEN: [&str; 3] = [
    r#"{"page":"open","asked_us":7000100,"returned_us":7000180,"sequence":3,"read":{"ops":100,"bytes":409600,"time_us":5000},"write":{"ops":10,"bytes":40960,"time_us":700},"exceeded":{"volume_iops_us":1,"volume_throughput_us":2,"instance_iops_us":3,"instance_throughput_us":4}}"#,
    r#"{"page_read_latency":[[0,100,7],[100,200,93]]}"#,
    r#"{"page_write_latency":[[0,100,10]]}"#,
];
const CLOSE: [&str; 1] = [
    r#"{"page":"close","state":"failed","failed":"the page command completed with the status word 0x0002"}"#,
];

/// A call of the driver that stands at a bound: for the client's counters, or for the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Counters(Phase, Bound),
    Page(Bound),
}

/// The stand-in with a volume: it answers an ask of the page with the group it holds for that
/// bound, each ask takes `page_us` of its clock, and it records each ask and each read of its
/// counters with its clock as the call began.
#[derive(Default)]
struct Paged {
    inner: StandIn,
    groups: [Option<Vec<String>>; 2],
    page_us: u64,
    asked_us: u64,
    calls: Vec<(Asked, u64)>,
}

impl Paged {
    fn answering(open: &[&str], close: &[&str]) -> Paged {
        let group = |lines: &[&str]| Some(lines.iter().map(|line| (*line).to_owned()).collect());
        Paged {
            groups: [group(open), group(close)],
            ..Paged::default()
        }
    }

    /// Runs the driver and returns how it ended with the lines of the file it wrote.
    fn driven(&mut self) -> (Result<(), Stop>, Vec<String>) {
        let mut out = Vec::new();
        let ended = drive(self, &tape(), false, None, &mut out);
        let text = String::from_utf8(out).expect("the samples file is UTF-8");
        (ended, text.lines().map(str::to_owned).collect())
    }
}

impl Client for Paged {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.inner.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us() + self.asked_us
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        self.calls
            .push((Asked::Counters(phase, bound), self.now_us()));
        self.inner.bound(phase, bound)
    }

    fn page(&mut self, bound: Bound) -> Option<Vec<String>> {
        self.calls.push((Asked::Page(bound), self.now_us()));
        self.asked_us += self.page_us;
        self.groups[usize::from(bound == Bound::End)].clone()
    }
}

/// The index of the saturation's line that states `stamp` among `lines`.
fn saturation(lines: &[String], stamp: &str) -> usize {
    let opening = format!("{{\"phase\":\"saturation\",\"{stamp}\":");
    let found = lines.iter().position(|line| line.starts_with(&opening));
    found.expect("the saturation's line stands")
}

/// The file of a client that answers both sides is the stand-in's own with the open's lines
/// directly ahead of the saturation's opening line and the close's directly behind its closing
/// line, each line as the client gave it, and no other byte.
#[test]
fn a_client_that_answers_both_sides_writes_both_groups_at_their_places() {
    let (ended, lines) = Paged::answering(&OPEN, &CLOSE).driven();
    assert!(ended.is_ok(), "{ended:?}");
    let (ended, mut expected) = Paged::default().driven();
    assert!(ended.is_ok(), "{ended:?}");
    let closing = saturation(&expected, "end_us") + 1;
    expected.splice(closing..closing, CLOSE.map(str::to_owned));
    let opening = saturation(&expected, "begin_us");
    expected.splice(opening..opening, OPEN.map(str::to_owned));
    assert_eq!(lines, expected);
    assert!(
        lines
            .last()
            .is_some_and(|last| last.starts_with("{\"closed\":"))
    );
}

/// The stamp of the saturation's line that states `stamp`.
fn stamped(lines: &[String], stamp: &str) -> u64 {
    let line = &lines[saturation(lines, stamp)];
    let (_, behind) = line.split_once("_us\":").expect("a phase line");
    let (stamp, _) = behind.split_once(',').expect("the line's counters");
    stamp.parse().expect("a stamp")
}

/// The driver asks the page outside the saturation's span, and of no other phase. On a client
/// whose every ask takes 7 microseconds of its clock no stamp moves against its phase's begin:
/// the file holds the spans and the rows of a run whose asks take no time. The open is asked
/// behind the read-back's end and ends where the read of the counters ahead of the begin
/// starts; the close is asked behind the read of the counters that stands behind the end; and
/// the calls at the bounds of the other phases are for the counters alone.
#[test]
fn no_span_of_a_phase_holds_an_ask_of_the_volume_s_page() {
    let run = |page_us: u64| {
        let mut client = Paged::answering(&OPEN, &CLOSE);
        client.page_us = page_us;
        let (ended, lines) = client.driven();
        assert!(ended.is_ok(), "{ended:?}");
        (client, lines)
    };
    let ((_, still), (client, slow)) = (run(0), run(7));
    assert_ne!(still, slow, "the asks moved the clock");
    assert_eq!(from_begin(&slow.join("\n")), from_begin(&still.join("\n")));
    let asked: Vec<Asked> = client.calls.iter().map(|(asked, _)| *asked).collect();
    let counters = |phase| [Bound::Begin, Bound::End].map(|bound| Asked::Counters(phase, bound));
    let ahead = [Phase::Load, Phase::Steady, Phase::ReadBack];
    let mut expected: Vec<Asked> = ahead.into_iter().flat_map(counters).collect();
    expected.push(Asked::Page(Bound::Begin));
    expected.extend(counters(Phase::Saturation));
    expected.push(Asked::Page(Bound::End));
    assert_eq!(asked, expected);
    // The stand-in's clock reads 0 as the driver starts, so a call's clock is the sample clock.
    let [.., (_, open_us), (_, begin_us), (_, end_us), (_, close_us)] = client.calls[..] else {
        panic!("the saturation's four calls");
    };
    assert_eq!(
        (open_us + 7, begin_us),
        (begin_us, stamped(&slow, "begin_us"))
    );
    assert_eq!((end_us, close_us), (close_us, stamped(&slow, "end_us")));
}

/// The SHA-256 of the samples file that a driver with no ask of the page writes on the cases'
/// tape for the stand-in, and for the cases' rig without a fault.
const STAND_IN_SHA256: &str = "d2ac14f2278c31887a042d3dda7f2884910d41f46d4a53d52e6617463ab66964";
const RIG_SHA256: &str = "059106e3d5b0af3e21d85ab98f662b21acfa93520a6412a29c969824b116a570";

/// A client that answers no group writes no byte for the ask: the stand-in and the cases' rig,
/// which keeps the interface's provided answer, each write the file whose digest stands above.
#[test]
fn a_client_that_answers_none_writes_the_bytes_of_a_run_with_no_ask() {
    let mut out = Vec::new();
    let ended = drive(&mut StandIn::default(), &tape(), false, None, &mut out);
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(sha256::hex(&out), STAND_IN_SHA256);
    let file = Case::new().closes(&mut Rig::default());
    let text: String = file.lines.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(sha256::hex(text.as_bytes()), RIG_SHA256);
}

/// A group of no line, one of four lines and one with a line feed inside a line each break the
/// interface. At the open the run stops at the ask, ahead of the saturation's begin, and the
/// file ends with the read-back's closing line; at the close it stops at the ask behind the
/// phase's end, and the file ends with the phase's last row. The file holds no line of the
/// group and no last line.
#[test]
fn a_group_outside_the_interface_s_form_stops_the_run() {
    let four = [OPEN[0], OPEN[1], OPEN[2], OPEN[2]];
    let fed = ["{\"page\":\"open\",\n\"state\":\"failed\",\"failed\":\"a reason\"}"];
    let outside: [&[&str]; 3] = [&[], &four, &fed];
    for (group, at_close) in outside
        .into_iter()
        .flat_map(|group| [(group, false), (group, true)])
    {
        let mut client = match at_close {
            false => Paged::answering(group, &CLOSE),
            true => Paged::answering(&OPEN, group),
        };
        let (ended, lines) = client.driven();
        let broken = matches!(ended, Err(Stop::Client(what)) if what.contains("page"));
        assert!(broken, "{ended:?}");
        let (last, ask, paged) = match at_close {
            false => ("{\"phase\":\"read_back\",\"end_us\":", Bound::Begin, 0),
            true => ("[", Bound::End, OPEN.len()),
        };
        assert!(lines.last().is_some_and(|line| line.starts_with(last)));
        let asked = client.calls.last().map(|(asked, _)| *asked);
        assert_eq!(asked, Some(Asked::Page(ask)));
        let of_a_group = lines.iter().filter(|line| line.contains("page"));
        assert_eq!(of_a_group.count(), paged, "{group:?}");
    }
}
