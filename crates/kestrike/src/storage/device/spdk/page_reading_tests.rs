//! The cases of the reading's lines and of the ask. The writer's case holds each line the module writes
//! to a literal worked by hand in the raw volume case's form. The ask's cases run it over the scripted
//! driver, one service call a step and two in a step that takes a request behind an ask that ended with no
//! answer, on a clock that reads one millisecond further at each read, and count the page commands, the
//! list reads and the admin polls the driver took beside each answer.

use std::cell::Cell;

use super::super::disk::SpdkDisk;
use super::super::disk_tests::{Call, SCRIPT, Scripted, calls, limits, script_accepted};
use super::super::statistics::{
    Reading, StatisticsError, StatisticsFailure, StatisticsHandle, parse,
};
use super::super::statistics_tests::page;
use super::{Ask, Asked, BOUND_US, Step, out_of_sequence, paged, pageless, unanswered, unread};
use crate::bind::supervise::page::{Edge, Request};
use crate::storage::Disk;

/// The first line of a reading that returned the page of [`page`] over the base 10, behind its stamps and
/// its sequence number, written out by hand: reads and writes apart, operations ahead of bytes ahead of
/// microseconds, and the four times an allowance was exceeded. No member holds the queue length's 110.
const COUNTERS: &str = concat!(
    r#""read":{"ops":10,"bytes":30,"time_us":50},"write":{"ops":20,"bytes":40,"time_us":60},"#,
    r#""exceeded":{"volume_iops_us":70,"volume_throughput_us":80,"instance_iops_us":90,"#,
    r#""instance_throughput_us":100}}"#,
);
/// The two lines of bins behind it: [`page`] writes the same two bins into both histograms.
const BINS: &str = concat!(
    r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
    "\n",
    r#"{"page_write_latency":[[0,128,5],[128,256,7]]}"#,
    "\n",
);

/// The three lines of a reading `at` an edge that returned the page of the cases under the stamps and
/// the number given, composed of the literals above.
fn page_lines(at: &str, (asked_us, returned_us, sequence): (u64, u64, u64)) -> String {
    format!(
        "{{\"page\":\"{at}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},{COUNTERS}\n{BINS}"
    )
}

/// A page is three lines and a reading with no page one, each byte for byte the raw volume case's: the
/// counters with the two stamps and the sequence number, reads and writes apart, then each histogram's
/// bins, and no member with the queue length, the page's 110; the state and the reason of each failure
/// the driver publishes, `lost` for a device that is gone and `failed` for every other; and the two
/// sentences of a reading that did not return and of one out of sequence, the first with the bound of one
/// second. A writer that put a member elsewhere, wrote the queue length, took another word for a state or
/// another bound fails at its line.
#[test]
fn a_page_is_three_lines_and_a_reading_with_no_page_one_line_of_its_state_and_reason() {
    let parsed = parse(&page(10, &[(0, 128, 5), (128, 256, 7)])).unwrap();
    let written = paged("open", (13_000, 16_000, 5), &parsed);
    let expected = concat!(
        r#"{"page":"open","asked_us":13000,"returned_us":16000,"sequence":5,"#,
        r#""read":{"ops":10,"bytes":30,"time_us":50},"write":{"ops":20,"bytes":40,"time_us":60},"#,
        r#""exceeded":{"volume_iops_us":70,"volume_throughput_us":80,"instance_iops_us":90,"#,
        r#""instance_throughput_us":100}}"#,
        "\n",
        r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
        r#"{"page_write_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
    );
    assert_eq!(written, expected);
    let rows = [
        (
            StatisticsFailure::Refused(-12),
            "failed",
            "the driver's submit of the page command was refused with the code -12",
        ),
        (
            StatisticsFailure::Status(0x0004),
            "failed",
            "the page command completed with the status word 0x0004",
        ),
        (
            StatisticsFailure::Parse(StatisticsError::Magic(0)),
            "failed",
            "the page opens with 0x00000000 and not with the statistics page's magic",
        ),
        (
            StatisticsFailure::Parse(StatisticsError::Bins(65)),
            "failed",
            "a histogram of the page names 65 bins, more than a page holds",
        ),
        (
            StatisticsFailure::DeviceGone(None),
            "lost",
            "the driver's device is gone",
        ),
        (
            StatisticsFailure::DeviceGone(Some(6)),
            "lost",
            "the driver's device is gone with the code 6",
        ),
    ];
    for (failure, state, reason) in rows {
        assert_eq!(unread(failure), (state, reason.to_owned()), "{failure:?}");
    }
    assert_eq!(
        pageless("close", "lost", "the driver's device is gone"),
        "{\"page\":\"close\",\"state\":\"lost\",\"failed\":\"the driver's device is gone\"}\n"
    );
    assert_eq!(BOUND_US, 1_000_000);
    assert_eq!(
        unanswered(7),
        "the reading asked at 7 did not return inside 1000000 microseconds"
    );
    assert_eq!(
        out_of_sequence(7, 5),
        "the reading came out of sequence, as number 7 behind number 5"
    );
}

/// The scripted driver of a case with its ask, and the clock the ask reads.
struct Rig {
    disk: SpdkDisk<'static, Scripted>,
    handle: StatisticsHandle,
    ask: Ask,
    /// The clock's next reading, in microseconds: each read returns it and moves it on by one millisecond.
    now_us: Cell<u64>,
    /// The clock's reads so far.
    reads: Cell<u32>,
    /// While set, the clock gives no reading.
    blind: Cell<bool>,
    /// The clock's read, counted from 0, ahead of which a second holder of the handle publishes that many
    /// readings the ask did not request.
    strays: Cell<(u32, u32)>,
    /// Whether the driver's list read goes unstated: the control's plant, which clears the handle's reader
    /// behind each service call.
    unstated: bool,
}

impl Rig {
    /// A running scripted driver that answers each page command with the page of [`page`] over the base 10,
    /// and an ask over its handle. The clock's first reading is 1,000.
    fn new(case: &str) -> Self {
        // Each rig starts from an empty script: the calls a case counts are its rig's own.
        SCRIPT.take();
        let address = format!("scripted:page-ask-{case}");
        let disk = SpdkDisk::<Scripted>::scripted(&address, limits(2));
        script_accepted();
        let answered = page(10, &[(0, 128, 5), (128, 256, 7)]);
        SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(answered)));
        let handle = disk.statistics();
        Self {
            ask: Ask::new(handle.clone()),
            disk,
            handle,
            now_us: Cell::new(1_000),
            reads: Cell::new(0),
            blind: Cell::new(false),
            strays: Cell::new((u32::MAX, 0)),
            unstated: false,
        }
    }

    /// One step of the ask over the driver's service call and the rig's clock.
    fn step(&mut self, request: Option<&Request>) -> Step {
        let Self {
            disk,
            handle,
            ask,
            now_us,
            reads,
            blind,
            strays,
            unstated,
        } = self;
        let service = || {
            disk.service();
            if *unstated {
                handle.0.list(false);
            }
        };
        let clock = || {
            let (at, count) = strays.get();
            if reads.replace(reads.get() + 1) == at {
                for _ in 0..count {
                    // A request of the second holder, consumed as a service call would consume it, and its
                    // publication: a reading that answers no request of the ask.
                    handle.request();
                    let stray = handle.0.take_request().expect("the stray's receipt");
                    handle.0.publish(stray, Err(StatisticsFailure::Refused(-5)));
                }
            }
            (!blind.get()).then(|| now_us.replace(now_us.get() + 1_000))
        };
        ask.step(request, service, clock)
    }
}

/// A request of the run `span-1` at `edge` under `deadline_us`.
fn request(edge: Edge, deadline_us: u64) -> Request {
    Request::new("span-1", edge, deadline_us, 4242).expect("a request")
}

/// The page commands, the list reads and the admin polls the scripted driver has taken, in that order.
fn taken() -> [usize; 3] {
    let log = calls();
    let count = |kind: Call| log.iter().filter(|call| **call == kind).count();
    [Call::LogPage, Call::ChangedList, Call::Admin].map(count)
}

/// The answer of a reading that gave no page: its one line, as the raw volume case writes it.
fn stated(at: &str, state: &str, reason: &str) -> Step {
    Step::Answered(format!(
        "{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n"
    ))
}

/// Holds the scripted volume's page commands unanswered while `held`, and lets its polls answer them
/// otherwise.
fn hold(held: bool) {
    SCRIPT.with_borrow_mut(|script| script.log_page_held = held);
}

/// The judge of a page's rows, over a driver that states its list read or, for the control, one that does
/// not (`stated` false). With no request the step is idle: it calls neither the driver nor the clock. An
/// `open` takes three steps of one service call each: the first submits the page command, the second polls
/// it, which publishes the page and submits the driver's read of the Changed Namespace List, and the third
/// polls that read. The answer leaves at the third and at no earlier step, and is the page's three lines
/// under the clock's read ahead of the request and the read behind the call that published the page. The
/// step behind the answer is idle again. A `close` of the same run is answered alike under the next number,
/// and a `close` of another run is refused with no call of the driver.
fn page_rows(stated_list: bool) -> Result<(), String> {
    let mut rig = Rig::new(if stated_list { "page" } else { "unstated" });
    rig.unstated = !stated_list;
    let row = |what: &str, held: bool, read: &dyn std::fmt::Debug| match held {
        true => Ok(()),
        false => Err(format!("{what}: it read {read:?}")),
    };
    let idle = (rig.step(None), taken(), rig.now_us.get());
    row(
        "a step with no request calls neither the driver nor the clock",
        idle == (Step::Idle, [0, 0, 0], 1_000),
        &idle,
    )?;
    let asked = (rig.step(Some(&request(Edge::Open, 5_000_000))), taken());
    row(
        "the first step submits the page command",
        asked == (Step::Open, [1, 0, 0]),
        &asked,
    )?;
    let published = (
        rig.step(None),
        taken(),
        rig.handle.latest().map(|reading| reading.sequence),
    );
    row(
        "the page's answer waits for the poll that takes the list read",
        published == (Step::Open, [1, 1, 1], Some(1)),
        &published,
    )?;
    let answered = (rig.step(None), taken());
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    row(
        "the answer leaves behind the poll of the list read",
        answered == (page, [1, 1, 2]),
        &answered,
    )?;
    let idle = (rig.step(None), taken());
    row(
        "a step behind the answer calls nothing",
        idle == (Step::Idle, [1, 1, 2]),
        &idle,
    )?;
    let close = request(Edge::Close, 5_000_000);
    let steps = [rig.step(Some(&close)), rig.step(None), rig.step(None)];
    let closed = [
        Step::Open,
        Step::Open,
        Step::Answered(page_lines("close", (7_000, 9_000, 2))),
    ];
    row(
        "a close of the run is asked anew, under the next number",
        steps == closed,
        &steps,
    )?;
    let other = Request::new("span-2", Edge::Close, 5_000_000, 4242).expect("a request");
    let unopened = (rig.step(Some(&other)), taken());
    let refused = stated(
        "close",
        "unasked",
        "the request's run is not the run of the last open reading this owner answered",
    );
    row(
        "a close of a run with no answered open is refused ahead of the driver",
        unopened == (refused, [2, 2, 4]),
        &unopened,
    )
}

/// An answered page equals the raw volume case's three lines byte for byte, with the stamps of the case's
/// clock, and leaves only behind the service call that took the driver's list read ([`page_rows`]). The
/// first answer is also held to its literal whole. An ask that answered at the page would leave the list
/// read for a later turn to poll, and one that stamped the return at its last step would widen the reading.
#[test]
fn an_answered_page_is_the_raw_case_s_three_lines_and_leaves_behind_the_poll_that_took_the_list_read()
 {
    assert_eq!(page_rows(true), Ok(()));
    let whole = concat!(
        r#"{"page":"open","asked_us":2000,"returned_us":4000,"sequence":1,"#,
        r#""read":{"ops":10,"bytes":30,"time_us":50},"write":{"ops":20,"bytes":40,"time_us":60},"#,
        r#""exceeded":{"volume_iops_us":70,"volume_throughput_us":80,"instance_iops_us":90,"#,
        r#""instance_throughput_us":100}}"#,
        "\n",
        r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
        r#"{"page_write_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
    );
    assert_eq!(page_lines("open", (2_000, 4_000, 1)), whole);
}

/// Control: over a driver that never states its list read, the ask answers at the poll that published the
/// page, and the judge of the page's rows names that row.
#[test]
fn control_a_driver_that_never_states_its_list_read_fails_the_list_read_row() {
    let early = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    let refusal = format!(
        "the page's answer waits for the poll that takes the list read: it read {:?}",
        (early, [1, 1, 1], Some(1u64))
    );
    assert_eq!(page_rows(false), Err(refusal));
}

/// A request is refused as `unasked`, with no call of the driver, where its deadline has passed, where it
/// stands more than five seconds ahead of the clock, where the clock gives no reading, and where it is a
/// `close` whose run is not the run of the last `open` the ask answered: a run with no answered `open`,
/// and the run of an earlier `open` behind the answered `open` of a second run, since the ask keeps one
/// run. A request at its deadline and one exactly five seconds ahead are taken. An ask that served a
/// request past its deadline would return a reading behind the span it was asked for, and one that took
/// the close of an earlier run would pair that run's `open` with a reading behind another run's.
#[test]
fn a_request_past_its_deadline_too_far_ahead_or_with_no_clock_reading_is_refused_with_no_call_of_the_driver()
 {
    let mut rig = Rig::new("refused");
    let unopened = "the request's run is not the run of the last open reading this owner answered";
    let rows = [
        (Edge::Close, 12_000_000, unopened),
        (
            Edge::Open,
            9_999_999,
            "the request's deadline had passed when the owner took it",
        ),
        (
            Edge::Open,
            15_000_001,
            "the request's deadline stands more than five seconds ahead of the owner's clock",
        ),
    ];
    for (edge, deadline_us, reason) in rows {
        rig.now_us.set(10_000_000);
        let refused = stated(edge.word(), "unasked", reason);
        assert_eq!(rig.step(Some(&request(edge, deadline_us))), refused);
    }
    rig.blind.set(true);
    let unread = "the owner's clock gave no reading for the request";
    assert_eq!(
        rig.step(Some(&request(Edge::Open, 15_000_000))),
        stated("open", "unasked", unread)
    );
    assert_eq!(calls(), [], "no refusal calls the driver");
    for (case, deadline_us) in [("at-its-deadline", 10_000_000), ("five-ahead", 15_000_000)] {
        let mut rig = Rig::new(case);
        rig.now_us.set(10_000_000);
        let asked = rig.step(Some(&request(Edge::Open, deadline_us)));
        assert_eq!((asked, taken()), (Step::Open, [1, 0, 0]), "{case}");
    }
    // The open of one run, the open of a second, and the close of the first.
    let mut rig = Rig::new("an-earlier-run");
    for run in ["span-1", "span-2"] {
        let open = Request::new(run, Edge::Open, 5_000_000, 4242).expect("a request");
        let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
        assert!(
            matches!(steps, [Step::Open, Step::Open, Step::Answered(_)]),
            "{run}: {steps:?}"
        );
    }
    let answered = taken();
    let earlier = rig.step(Some(&request(Edge::Close, 5_000_000)));
    assert_eq!(
        (earlier, taken()),
        (stated("close", "unasked", unopened), answered)
    );
    assert_eq!(answered, [2, 2, 4]);
}

/// The bound is judged at the clock's read behind each service call. A page that the driver publishes at
/// a read 999,999 microseconds behind the request is answered with both stamps. One it publishes at
/// 1,000,000 is `unanswered`, and the answer leaves only once the command has ended and its list read is
/// taken. A command that stays out gets no answer: at a read more than two seconds behind the deadline the
/// ask ends, and the step behind that end calls nothing. The next request makes one service call and is
/// refused while the command stands; once it has ended, the request behind it is asked anew. An ask that
/// answered `unanswered` at the bound would return with its page command outstanding.
#[test]
fn a_late_reading_is_unanswered_once_its_command_ended_and_a_command_that_stays_out_gets_no_answer()
{
    let open = request(Edge::Open, 5_000_000);
    let late = stated(
        "open",
        "unanswered",
        "the reading asked at 2000 did not return inside 1000000 microseconds",
    );
    let mut rig = Rig::new("inside-the-bound");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    hold(false);
    rig.now_us.set(1_001_999);
    assert_eq!(rig.step(None), Step::Open);
    let inside = Step::Answered(page_lines("open", (2_000, 1_001_999, 1)));
    assert_eq!(rig.step(None), inside);

    let mut rig = Rig::new("at-the-bound");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.now_us.set(1_002_000);
    assert_eq!(rig.step(None), Step::Open, "the command has not ended");
    hold(false);
    assert_eq!(rig.step(None), Step::Open, "its list read is outstanding");
    assert_eq!((rig.step(None), taken()), (late, [1, 1, 3]));

    let mut rig = Rig::new("stays-out");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    for (now_us, left) in [
        (1_002_000, Step::Open),
        (7_000_000, Step::Open),
        (7_000_001, Step::Unanswered),
    ] {
        rig.now_us.set(now_us);
        assert_eq!(rig.step(None), left, "at {now_us}");
    }
    assert_eq!((rig.step(None), taken()), (Step::Idle, [1, 0, 3]));
    let standing = stated(
        "open",
        "unasked",
        "the page command of an earlier request has not ended",
    );
    let behind = request(Edge::Open, 12_000_000);
    assert_eq!((rig.step(Some(&behind)), taken()), (standing, [1, 0, 4]));
    hold(false);
    // The look's call publishes the late page as number 1 and submits its list read; the step's own call
    // takes that read, and the two steps behind it submit and poll the request's own command.
    let steps = [
        rig.step(Some(&behind)),
        rig.step(None),
        rig.step(None),
        rig.step(None),
    ];
    let anew = Step::Answered(page_lines("open", (7_003_001, 7_006_001, 2)));
    assert_eq!(steps, [Step::Open, Step::Open, Step::Open, anew]);
    assert_eq!(taken(), [2, 2, 8]);
}

/// A publication that bears the number 0 is none, whatever the receipt reads: the judgment, handed such a
/// reading as a value below the bound, reads no answer, as it does for a reading that bears the number it
/// kept, and at the bound it reads `unanswered`. A publication that bears another number than the next is
/// `out-of-sequence`, and one that bears the next number and left the ask's receipt open answers another
/// request, so the wait goes on; either answer leaves only once the ask's own command has ended and its
/// list read is taken. An ask that took the latest reading for its own would print a page it did not ask,
/// and one that printed a page of the number 0 would hand the measuring program a reading it reads as no
/// publication.
#[test]
fn a_publication_of_the_number_0_is_none_and_one_of_another_number_than_the_next_is_out_of_sequence()
 {
    let open = request(Edge::Open, 5_000_000);
    let late = "{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 2000 did not return inside 1000000 microseconds\"}\n";
    let mut rig = Rig::new("number-0");
    assert_eq!(rig.step(Some(&open)), Step::Open);
    let numbered = |sequence: u64| Reading {
        sequence,
        outcome: Ok(parse(&page(10, &[(0, 128, 5)])).unwrap()),
    };
    for before in [0, 3] {
        let asked = Asked {
            before,
            ..rig.ask.open.take().expect("the request is open")
        };
        for (sequence, ended) in [(0, false), (0, true), (before, true)] {
            let judged = asked.judged(Some(1_001_999), ended, Some(numbered(sequence)));
            assert_eq!(judged, None, "number {sequence} behind {before}");
            let judged = asked.judged(Some(1_002_000), ended, Some(numbered(sequence)));
            assert_eq!(
                judged.as_deref(),
                Some(late),
                "number {sequence} at the bound"
            );
        }
        rig.ask.open = Some(asked);
    }

    let foreign = || {
        let reason = "the reading came out of sequence, as number 2 behind number 0";
        stated("open", "out-of-sequence", reason)
    };
    // Two readings the ask did not request stand between its read of the last number and its request.
    let mut rig = Rig::new("two-strays");
    rig.strays.set((1, 2));
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    assert_eq!(steps, [Step::Open, Step::Open, foreign()]);
    assert_eq!(taken(), [1, 1, 2]);
    // One such reading bears the next number and leaves the ask's receipt open: the ask's own page is
    // then number 2.
    let mut rig = Rig::new("one-stray");
    rig.strays.set((1, 1));
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    assert_eq!(steps, [Step::Open, Step::Open, foreign()]);
    assert_eq!(taken(), [1, 1, 2]);
}

/// A failure the driver publishes for the ask's command is answered in its state: a refused submit, which
/// leaves no list read, by the step that reads it; a command that completed with another status behind
/// the poll of its list read; and a lost device, at a `close` of a run whose `open` was answered, as
/// `lost`, at once, as is each such `close` behind the loss. An `open` at a lost device gets no line: the
/// ask ends in that step with no answer, and so does each `open` behind the loss. A step whose clock gives
/// no reading behind the request is `failed`. An ask that answered a lost device as `failed` would let a
/// run go on over a driver that serves nothing, and one that answered an `open` there, as `lost` or in any
/// state, would hand its caller a span that the driver's teardown, which polls the admin queue the ask's
/// command was left on, can still run that command inside.
#[test]
fn a_published_failure_is_answered_in_its_state_a_lost_device_as_lost_at_a_close_and_not_at_all_at_an_open()
 {
    let open = request(Edge::Open, 5_000_000);
    let mut rig = Rig::new("refused-submit");
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENOMEM));
    let refused = stated(
        "open",
        "failed",
        "the driver's submit of the page command was refused with the code -12",
    );
    assert_eq!((rig.step(Some(&open)), taken()), (refused, [1, 0, 0]));

    let mut rig = Rig::new("failed-status");
    SCRIPT.with_borrow_mut(|script| script.admin_status.push_back(0x0002 << 1));
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let failed = stated(
        "open",
        "failed",
        "the page command completed with the status word 0x0004",
    );
    assert_eq!(steps, [Step::Open, Step::Open, failed]);

    let mut rig = Rig::new("no-reading-behind");
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.blind.set(true);
    assert_eq!(rig.step(None), Step::Open);
    rig.blind.set(false);
    let unstamped = stated(
        "open",
        "failed",
        "the owner's clock gave no reading behind the request",
    );
    assert_eq!(rig.step(None), unstamped);

    // The poll of the open's page command finds the device lost: the open gets no line, and neither does
    // the open behind it, which the ask takes in the step that reads the earlier receipt ended.
    let mut rig = Rig::new("lost-at-an-open");
    assert_eq!(rig.step(Some(&open)), Step::Open);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    assert_eq!((rig.step(None), taken()), (Step::Unanswered, [1, 0, 1]));
    assert_eq!(
        (rig.step(Some(&open)), taken()),
        (Step::Unanswered, [1, 0, 1])
    );
    assert_eq!((rig.step(None), taken()), (Step::Idle, [1, 0, 1]));

    // The poll of a close's page command finds the device lost, behind the run's answered open.
    let mut rig = Rig::new("lost-at-a-close");
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page]);
    let close = request(Edge::Close, 5_000_000);
    assert_eq!(rig.step(Some(&close)), Step::Open);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    let lost = || {
        let reason = "the driver's device is gone with the code 6";
        stated("close", "lost", reason)
    };
    assert_eq!((rig.step(None), taken()), (lost(), [2, 1, 3]));
    assert_eq!((rig.step(Some(&close)), taken()), (lost(), [2, 1, 3]));
    assert_eq!(
        (rig.step(Some(&open)), taken()),
        (Step::Unanswered, [2, 1, 3])
    );
}

/// A page's answer waits for its list read, and behind a list read whose outcome no service call took it
/// never leaves. In the first row the scripted native layer holds the submitted list read back: each poll
/// finds it not completed, the ask stays open while the driver states the read outstanding, and the answer
/// leaves at the step whose poll took the read, under the stamps of the step that published the page. In
/// the second row the scripted layer runs the list read's callback inside the poll that it answers with
/// the device's loss: the read has completed there, and the driver, gone by that poll's answer, abandons
/// it and states it outstanding from then on. That row drives an outcome that no service call took, and no
/// read that the device still holds. The ask ends at a read more than two seconds behind the deadline;
/// behind that end a `close` of the run reads `lost` from the driver's own publication of the loss, which
/// waits for no list read, and an `open` gets no line. An ask that answered the page ahead of its list read
/// would leave that read for a later turn's poll to take.
#[test]
fn a_page_waits_for_a_list_read_the_native_layer_holds_and_gets_no_answer_behind_one_no_service_call_took()
 {
    let open = request(Edge::Open, 5_000_000);
    let mut rig = Rig::new("list-held");
    SCRIPT.with_borrow_mut(|script| script.lists_held = true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, 1]));
    for polls in [2, 3] {
        assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, polls]));
        assert!(rig.handle.listing(), "the list read is not completed");
    }
    SCRIPT.with_borrow_mut(|script| script.lists_held = false);
    let page = || Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!((rig.step(None), taken()), (page(), [1, 1, 4]));
    assert!(!rig.handle.listing(), "the poll took the list read");

    let mut rig = Rig::new("list-abandoned");
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    assert_eq!(steps, [Step::Open, Step::Open, page()]);
    let close = request(Edge::Close, 5_000_000);
    assert_eq!(rig.step(Some(&close)), Step::Open);
    assert_eq!(rig.step(None), Step::Open);
    assert!(rig.handle.listing(), "the list read is submitted");
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    assert_eq!((rig.step(None), taken()), (Step::Open, [2, 2, 4]));
    rig.now_us.set(7_000_001);
    assert_eq!((rig.step(None), taken()), (Step::Unanswered, [2, 2, 4]));
    assert!(rig.handle.listing(), "the abandoned read stays stated");
    let lost = stated(
        "close",
        "lost",
        "the driver's device is gone with the code 6",
    );
    let behind = request(Edge::Close, 9_000_000);
    assert_eq!((rig.step(Some(&behind)), taken()), (lost, [2, 2, 4]));
    let behind = request(Edge::Open, 9_000_000);
    assert_eq!(
        (rig.step(Some(&behind)), taken()),
        (Step::Unanswered, [2, 2, 4])
    );
}
