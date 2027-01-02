//! The cases of the reading's lines and of the ask. The writer's case holds each line the module writes
//! to a literal worked by hand in the raw volume case's form. The ask's cases run it over the scripted
//! driver, one service call a step and two in a step that takes a request behind an ask that ended with no
//! answer, on a clock that reads one millisecond further at each read, and count the page commands, the
//! list reads and the admin polls the driver took beside each answer. Some cases also count each entry into
//! the service closure, which a call with no native call behind it leaves no other trace of, and
//! withhold one read of the clock by its number.

use std::cell::Cell;

use super::super::disk::SpdkDisk;
use super::super::disk_tests::{Call, SCRIPT, Scripted, calls, limits, script_accepted};
use super::super::statistics::{
    Reading, StatisticsError, StatisticsFailure, StatisticsHandle, parse,
};
use super::super::statistics_tests::page;
use super::{
    ASK_BOUND_US, Ask, Asked, BOUND_US, Step, out_of_sequence, paged, pageless, unanswered, unread,
};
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
    /// The clock's read, counted from 0, that gives no reading while every other read gives one:
    /// `u32::MAX` for none.
    missing: Cell<u32>,
    /// The entries into the service closure so far: each call the ask makes of its service, whatever
    /// native call the driver makes inside it.
    entries: Cell<u32>,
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
            missing: Cell::new(u32::MAX),
            entries: Cell::new(0),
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
            missing,
            entries,
            strays,
            unstated,
        } = self;
        let service = || {
            entries.set(entries.get() + 1);
            disk.service();
            if *unstated {
                handle.0.list(false);
            }
        };
        let clock = || {
            let (at, count) = strays.get();
            let read = reads.replace(reads.get() + 1);
            if read == at {
                for _ in 0..count {
                    // A request of the second holder, consumed as a service call would consume it, and its
                    // publication: a reading that answers no request of the ask.
                    handle.request();
                    let stray = handle.0.take_request().expect("the stray's receipt");
                    handle.0.publish(stray, Err(StatisticsFailure::Refused(-5)));
                }
            }
            (!blind.get() && read != missing.get()).then(|| now_us.replace(now_us.get() + 1_000))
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
/// the close of an earlier run would pair that run's `open` with a reading behind another run's. The case
/// runs over a driver that has published no loss, and with no ask that ended with no answer: the `open`
/// that gets no line in those two states is held by the cases of a refused `open`.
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

/// The bound is judged at the clock's read behind each service call, and it is the ask's own, three
/// seconds. A page that the driver publishes at a read 2,999,999 microseconds behind the request is
/// answered with both stamps. One it publishes at 3,000,000 is `unanswered`, with the ask's bound in its
/// line, and the answer leaves only once the command has ended and its list read is
/// taken. A page of the ask's own that stands published ahead of the poll whose clock reads 3,000,000 is
/// `unanswered` in the same sentence: a service call of the case's own, as the owner's turn makes one
/// ahead of the hook, takes the page and ends the ask's receipt, and the ask's poll behind it takes the
/// list read and reads the bound. A command that stays out gets no answer: at a read more than two
/// seconds behind the deadline the ask ends, and the step behind that end calls nothing. The next request
/// makes one service call and is refused while the command stands; once it has ended, the request behind
/// it is asked anew. The case holds that refusal of an `open` to the line of the standing command or to
/// no line, and leaves which of the two to the cases of a refused `open`; the refusal of a `close` there
/// is held to its line in the last rig. The run of an `open` that is refused with nothing standing is the
/// run the ask keeps, and the run it displaced is not: in the rig behind that one an `open` of `span-2`
/// and then of `span-1`, each past its deadline, are answered `unasked` with no call of the driver, and
/// the `close` of `span-2` is refused as the close of a run that is not the run kept. An ask of `span-1`
/// then ends with no answer over a command that the volume holds, and an `open` behind it gets no line.
/// Once the volume lets the command go, the `close` of `span-1` is taken by the step whose own look ends
/// that command, and is answered with a page of its own three calls on, so the run's pair holds one page.
/// In the last rig the run is kept by an `open` that was answered with a page, its first `close` ends
/// with no answer over a held command, a second `close` is refused as `unasked` behind the one call of
/// its look while that command stands, and the third is taken by the step whose look ends that
/// command, in two entries, and answered with the third page. An ask that answered `unanswered` at the bound would
/// return with its page command outstanding, one that preferred an ended page to the bound at that
/// reading would answer a page it did not read inside the bound, and one that held its reading to the raw
/// volume case's second would write `unanswered` for a page that the volume held back behind a page of
/// the owner's own. One that kept no run for an `open` it answered `unasked` would refuse that run's
/// `close` as the close of a run with no answered `open`, and one that refused a request whose own look
/// had ended the earlier command would answer that `close` `unasked` once more.
#[test]
fn a_late_reading_is_unanswered_once_its_command_ended_and_a_command_that_stays_out_gets_no_answer()
{
    assert_eq!(ASK_BOUND_US, 3_000_000);
    let open = request(Edge::Open, 5_000_000);
    let late = || {
        stated(
            "open",
            "unanswered",
            "the reading asked at 2000 did not return inside 3000000 microseconds",
        )
    };
    let mut rig = Rig::new("inside-the-bound");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    hold(false);
    rig.now_us.set(3_001_999);
    assert_eq!(rig.step(None), Step::Open);
    let inside = Step::Answered(page_lines("open", (2_000, 3_001_999, 1)));
    assert_eq!(rig.step(None), inside);

    let mut rig = Rig::new("at-the-bound");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.now_us.set(3_002_000);
    assert_eq!(rig.step(None), Step::Open, "the command has not ended");
    hold(false);
    assert_eq!(rig.step(None), Step::Open, "its list read is outstanding");
    assert_eq!((rig.step(None), taken()), (late(), [1, 1, 3]));

    let mut rig = Rig::new("published-at-the-bound");
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.disk.service();
    let own = rig.ask.open.as_ref().map(|asked| asked.own);
    let published = (
        rig.handle.latest().map(|reading| reading.sequence),
        own.map(|own| rig.handle.ended(own)),
        taken(),
    );
    assert_eq!(
        published,
        (Some(1), Some(true), [1, 1, 1]),
        "the ask's own page stands published ahead of its poll"
    );
    rig.now_us.set(3_002_000);
    assert_eq!((rig.step(None), taken()), (late(), [1, 1, 2]));

    let mut rig = Rig::new("stays-out");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    for (now_us, left) in [
        (3_002_000, Step::Open),
        (7_000_000, Step::Open),
        (7_000_001, Step::Unanswered),
    ] {
        rig.now_us.set(now_us);
        assert_eq!(rig.step(None), left, "at {now_us}");
    }
    assert_eq!((rig.step(None), taken()), (Step::Idle, [1, 0, 3]));
    let behind = request(Edge::Open, 12_000_000);
    // The record promises the `unasked` line for a request that is refused over a standing command, the
    // code gives an `open` no line in this state, the open row
    // `escape-a-refused-open-gets-no-unasked-line-over-an-earlier-ask-s-standing-command` of the intake
    // register says so, and which of the two comes is held outside the record, by
    // `an_open_refused_ahead_of_the_driver_over_an_earlier_ask_s_standing_command_ends_with_no_answer`: so
    // this row takes either, takes no third line, and proves neither.
    let refused =
        |step: &Step| *step == stated("open", "unasked", STANDING) || *step == Step::Unanswered;
    let looked = rig.step(Some(&behind));
    assert!(refused(&looked), "{looked:?}");
    assert_eq!(taken(), [1, 0, 4]);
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

    let mut rig = Rig::new("closes-behind-unasked");
    for run in ["span-2", "span-1"] {
        let refused = stated(
            "open",
            "unasked",
            "the request's deadline had passed when the owner took it",
        );
        let passed = rig.step(Some(&named(run, Edge::Open, 999)));
        assert_eq!((passed, taken()), (refused, [0, 0, 0]), "{run}");
    }
    let displaced = rig.step(Some(&named("span-2", Edge::Close, 5_000_000)));
    assert_eq!(
        (displaced, taken()),
        (stated("close", "unasked", UNOPENED), [0, 0, 0]),
        "the close of the run that the later open displaced"
    );
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(rig.step(None), Step::Unanswered);
    let looked = rig.step(Some(&behind));
    assert!(refused(&looked), "{looked:?}");
    assert_eq!(taken(), [1, 0, 2]);
    hold(false);
    let close = request(Edge::Close, 12_000_000);
    let steps = [
        rig.step(Some(&close)),
        rig.step(None),
        rig.step(None),
        rig.step(None),
    ];
    let closed = Step::Answered(page_lines("close", (7_003_001, 7_006_001, 2)));
    assert_eq!(steps, [Step::Open, Step::Open, Step::Open, closed]);
    assert_eq!(taken(), [2, 2, 6]);

    let mut rig = Rig::new("closes-behind-a-page");
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page]);
    hold(true);
    assert_eq!(rig.step(Some(&request(Edge::Close, 5_000_000))), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(
        (rig.step(None), entered(&rig)),
        (Step::Unanswered, (5, [2, 1, 3]))
    );
    assert_eq!(
        (rig.step(Some(&close)), entered(&rig)),
        (stated("close", "unasked", STANDING), (6, [2, 1, 4])),
        "a close is refused behind the one call of its look while the command stands"
    );
    hold(false);
    assert_eq!(
        (rig.step(Some(&close)), entered(&rig)),
        (Step::Open, (8, [2, 2, 6])),
        "the close is taken in the step whose own look ended the earlier command"
    );
    let steps = [rig.step(None), rig.step(None), rig.step(None)];
    let closed = Step::Answered(page_lines("close", (7_003_001, 7_006_001, 3)));
    assert_eq!(
        (steps, entered(&rig)),
        ([Step::Open, Step::Open, closed], (11, [3, 3, 8]))
    );
}

/// The judgment reads the driver's latest publication by the ask's own receipt, behind the bound. Handed a
/// reading as a value below the bound: one that bears the number 0, or the number the ask kept, is none,
/// whatever the receipt reads, and at the bound it is `unanswered`; one under the next number that leaves
/// the receipt open is none; one under the next number or the one behind it with the receipt ended is the
/// ask's own page, under that number; and a second one that leaves the receipt open, and one under the
/// third number whatever the receipt reads, is `out-of-sequence`. Over the driver, two readings that
/// another holder published ahead of the ask's request, which both leave its receipt open, are answered
/// `out-of-sequence` once the ask's own command has ended and its list read is taken. An ask that took the
/// latest reading for its own would print a page whose command was submitted ahead of its request, one
/// that held each reading to the next number would refuse its own page behind one page of another asker,
/// and one that printed a page of the number 0 would hand the measuring program a reading it reads as no
/// publication.
#[test]
fn a_publication_of_the_number_0_is_none_and_each_later_one_is_judged_by_the_ask_s_own_receipt() {
    let open = request(Edge::Open, 5_000_000);
    let late = "{\"page\":\"open\",\"state\":\"unanswered\",\"failed\":\"the reading asked at 2000 did not return inside 3000000 microseconds\"}\n";
    let mut rig = Rig::new("number-0");
    assert_eq!(rig.step(Some(&open)), Step::Open);
    let numbered = |sequence: u64| Reading {
        sequence,
        outcome: Ok(parse(&page(10, &[(0, 128, 5), (128, 256, 7)])).unwrap()),
    };
    let foreign = |sequence: u64, before: u64| {
        format!(
            "{{\"page\":\"open\",\"state\":\"out-of-sequence\",\"failed\":\"the reading came out of sequence, as number {sequence} behind number {before}\"}}\n"
        )
    };
    for before in [0, 3] {
        let asked = Asked {
            before,
            ..rig.ask.open.take().expect("the request is open")
        };
        for (sequence, ended) in [(0, false), (0, true), (before, true)] {
            let judged = asked.judged(Some(3_001_999), ended, Some(numbered(sequence)));
            assert_eq!(judged, None, "number {sequence} behind {before}");
            let judged = asked.judged(Some(3_002_000), ended, Some(numbered(sequence)));
            assert_eq!(
                judged.as_deref(),
                Some(late),
                "number {sequence} at the bound"
            );
        }
        let own = |sequence: u64| Some(page_lines("open", (2_000, 1_500_000, sequence)));
        let rows = [
            (before + 1, false, None),
            (before + 1, true, own(before + 1)),
            (before + 2, true, own(before + 2)),
            (before + 2, false, Some(foreign(before + 2, before))),
            (before + 3, true, Some(foreign(before + 3, before))),
            (before + 3, false, Some(foreign(before + 3, before))),
        ];
        for (sequence, ended, read) in rows {
            let judged = asked.judged(Some(1_500_000), ended, Some(numbered(sequence)));
            assert_eq!(
                judged, read,
                "number {sequence} behind {before}, ended {ended}"
            );
        }
        rig.ask.open = Some(asked);
    }

    // Two readings the ask did not request stand between its read of the last number and its request,
    // and neither ends its receipt.
    let mut rig = Rig::new("two-strays");
    rig.strays.set((1, 2));
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let refused = Step::Answered(foreign(2, 0));
    assert_eq!(steps, [Step::Open, Step::Open, refused]);
    assert_eq!(taken(), [1, 1, 2]);
}

/// The page of a command that was out at the ask's request is not the ask's, and the ask's own page
/// behind it is answered. In the first row another holder of the handle has requested a page and the
/// driver has submitted its command, which the volume holds. The ask's request stands behind it: the
/// poll that publishes that page as number 1 leaves the ask's receipt open, so the ask reads none and goes
/// on; the driver takes its list read, submits the ask's own command and publishes its page as number 2
/// with the ask's receipt, and the answer is that page's three lines under the number 2 and the stamp of
/// the step that read it, behind the poll of its list read. The two pages differ: the other holder's
/// holds the counters of the base 3 and one bin of the count 9, the ask's own the counters of the base 10
/// and the two bins of the other cases, and the answer is held to the second page's lines written out
/// here. The driver took two page commands and two list reads. In the second row the other holder's
/// reading is published ahead of the ask's request with no command of the driver's, and the ask's own
/// page is again number 2. An ask that answered the first page as its own would hand the measuring
/// program a reading that began ahead of the span's edge, one that kept the first newer page's counters
/// and stamped them with the second number would print the base 3 under the number 2, and one that held
/// its reading to the next number would answer `out-of-sequence` whenever the serving owner's own page
/// command was out at the request.
#[test]
fn a_page_of_a_command_that_was_out_at_the_request_is_none_and_the_ask_s_own_page_behind_it_is_answered()
 {
    let open = request(Edge::Open, 5_000_000);
    let mut rig = Rig::new("out-at-the-request");
    let others = page(3, &[(0, 128, 9)]);
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(others)));
    let other = rig.handle.request();
    hold(true);
    rig.disk.service();
    assert_eq!(taken(), [1, 0, 0], "the other holder's command is out");
    assert_eq!((rig.step(Some(&open)), taken()), (Step::Open, [1, 0, 1]));
    hold(false);
    let published = (
        rig.step(None),
        taken(),
        rig.handle.latest().map(|reading| reading.sequence),
        rig.handle.ended(other),
    );
    assert_eq!(
        published,
        (Step::Open, [1, 1, 2], Some(1), true),
        "the other holder's page is published as number 1 and is not the ask's"
    );
    let first = rig.handle.latest().and_then(|reading| reading.outcome.ok());
    assert_eq!(
        first.map(|page| (page.read_ops, page.read_latency.bins().len())),
        Some((3, 1)),
        "number 1 holds the other holder's counters"
    );
    let owns = page(10, &[(0, 128, 5), (128, 256, 7)]);
    SCRIPT.with_borrow_mut(|script| script.page = Some(Box::new(owns)));
    assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, 3]));
    assert_eq!((rig.step(None), taken()), (Step::Open, [2, 1, 3]));
    assert_eq!((rig.step(None), taken()), (Step::Open, [2, 2, 4]));
    let own = concat!(
        r#"{"page":"open","asked_us":2000,"returned_us":7000,"sequence":2,"#,
        r#""read":{"ops":10,"bytes":30,"time_us":50},"write":{"ops":20,"bytes":40,"time_us":60},"#,
        r#""exceeded":{"volume_iops_us":70,"volume_throughput_us":80,"instance_iops_us":90,"#,
        r#""instance_throughput_us":100}}"#,
        "\n",
        r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
        r#"{"page_write_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
    );
    let own = Step::Answered(own.to_owned());
    assert_eq!((rig.step(None), taken()), (own, [2, 2, 5]));
    assert_eq!((rig.step(None), taken()), (Step::Idle, [2, 2, 5]));

    // One reading of another holder bears the next number and leaves the ask's receipt open: the ask's
    // own page is then number 2.
    let mut rig = Rig::new("one-stray");
    rig.strays.set((1, 1));
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let own = Step::Answered(page_lines("open", (2_000, 4_000, 2)));
    assert_eq!(steps, [Step::Open, Step::Open, own]);
    assert_eq!(taken(), [1, 1, 2]);
}

/// A request of another holder that is pending at the ask's request is served by the ask's command: the
/// driver consumes both requests at once and submits one page command, its publication under the next
/// number ends both receipts, and the ask answers that page. A request that another holder makes while
/// the ask's command is out waits behind it: the ask's page is answered under the next number with that
/// request still open, and the driver's next service call submits a second page command for it. An ask
/// that took a publication for its own only where no other request stood would leave a serving owner's
/// request beside it unanswered or refuse its own page.
#[test]
fn a_request_of_another_holder_that_is_pending_at_the_ask_s_request_is_served_by_the_ask_s_command()
{
    let open = request(Edge::Open, 5_000_000);
    let mut rig = Rig::new("pending-at-the-request");
    let other = rig.handle.request();
    assert_eq!((rig.step(Some(&open)), taken()), (Step::Open, [1, 0, 0]));
    assert!(!rig.handle.ended(other), "one command is out for both");
    assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, 1]));
    assert!(
        rig.handle.ended(other),
        "the publication ends both receipts"
    );
    let page = || Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!((rig.step(None), taken()), (page(), [1, 1, 2]));

    let mut rig = Rig::new("pending-at-the-answer");
    assert_eq!((rig.step(Some(&open)), taken()), (Step::Open, [1, 0, 0]));
    let other = rig.handle.request();
    assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, 1]));
    assert_eq!((rig.step(None), taken()), (page(), [1, 1, 2]));
    assert!(!rig.handle.ended(other), "the other request stands open");
    rig.disk.service();
    assert_eq!(
        taken(),
        [2, 1, 2],
        "the next service call submits its command"
    );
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

/// The ask enters its service call as often as each kind of step states, and an `open` whose second clock
/// reading is missing asks the driver for no page. The rig counts each entry into the service closure,
/// beside the page commands the driver took, and its clock withholds one read by its number. A step with
/// no request enters the service 0 times. A request refused ahead of the driver, here one past its
/// deadline, enters it 0 times and submits no page command. The step that takes an ordinary request enters
/// it once and submits the request's one page command, and each later step of that request enters it once
/// and submits none. An ordinary `open` whose second reading of the clock, the stamp of its request, is
/// missing enters the service 0 times and submits no command; it is answered `unasked` in the clock's
/// words, behind two reads of the clock. Behind an ask that ended with no answer, whose page command has
/// ended since and whose list read is taken, the step that takes a request enters the service twice and
/// submits the request's one page command, and an `open` whose second reading is missing enters it once,
/// for the look at the earlier receipt, and submits no command. The two rows behind an ask that ended
/// with no answer hold these counts beside their steps. The request that is taken stays open. The `open`
/// whose second reading is missing is answered `unasked` in the clock's words: nothing of the earlier ask
/// stands, and no loss is published. Its run, `span-2`, is the run kept, so the `close` of `span-1` is
/// refused with no entry, and the `close` of `span-2` is taken in two entries, its look at the earlier
/// receipt among them. No row publishes the loss of the device. An ask that made a service call ahead of a refusal's
/// return would enter the service on the refused row, where the driver's call log shows no native call,
/// one that stamped a request with its first reading again would take the `open` whose second reading
/// is missing and submit its page command, and one that gave that `open` no line behind its look would
/// end the row with no answer and keep no run for it.
#[test]
fn each_kind_of_step_enters_the_service_as_often_as_it_states_and_a_missing_second_reading_asks_no_page()
 {
    // The entries into the service closure and the page commands the driver took.
    let counted = |rig: &Rig| (rig.entries.get(), taken()[0]);
    let open = request(Edge::Open, 5_000_000);
    let clockless = || {
        stated(
            "open",
            "unasked",
            "the owner's clock gave no reading for the request",
        )
    };

    let mut rig = Rig::new("entries-refused");
    assert_eq!((rig.step(None), counted(&rig)), (Step::Idle, (0, 0)));
    rig.now_us.set(10_000_000);
    let passed = stated(
        "open",
        "unasked",
        "the request's deadline had passed when the owner took it",
    );
    let refused = rig.step(Some(&request(Edge::Open, 9_999_999)));
    assert_eq!((refused, counted(&rig)), (passed, (0, 0)));

    let mut rig = Rig::new("entries-ordinary");
    assert_eq!((rig.step(Some(&open)), counted(&rig)), (Step::Open, (1, 1)));
    assert_eq!((rig.step(None), counted(&rig)), (Step::Open, (2, 1)));
    let answered = (rig.step(None), counted(&rig));
    assert!(
        matches!(answered, (Step::Answered(_), (3, 1))),
        "{answered:?}"
    );
    assert_eq!((rig.step(None), counted(&rig)), (Step::Idle, (3, 1)));

    let mut rig = Rig::new("entries-unstamped");
    rig.missing.set(1);
    let unstamped = (rig.step(Some(&open)), counted(&rig), rig.reads.get());
    assert_eq!(unstamped, (clockless(), (0, 0), 2));

    // An ask that ended with no answer, over a page command that stayed out; the command then ends and its
    // list read is taken by two service calls of the case's own, as the owner's turn makes them.
    let silent = |case: &str| {
        let mut rig = Rig::new(case);
        hold(true);
        assert_eq!(rig.step(Some(&open)), Step::Open);
        rig.now_us.set(7_000_001);
        assert_eq!((rig.step(None), counted(&rig)), (Step::Unanswered, (2, 1)));
        hold(false);
        rig.disk.service();
        rig.disk.service();
        let ended = rig.ask.silent.map(|earlier| rig.handle.ended(earlier));
        assert_eq!((ended, rig.handle.listing()), (Some(true), false), "{case}");
        rig
    };
    let behind = request(Edge::Open, 12_000_000);
    let mut rig = silent("entries-behind-silent");
    assert_eq!(
        (rig.step(Some(&behind)), counted(&rig)),
        (Step::Open, (4, 2)),
        "a request taken behind a silent ask"
    );
    let mut rig = silent("entries-unstamped-behind-silent");
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    rig.missing.set(u32::MAX);
    assert_eq!(
        (unstamped, counted(&rig)),
        (clockless(), (3, 1)),
        "a missing second reading behind one"
    );
    let displaced = rig.step(Some(&request(Edge::Close, 12_000_000)));
    assert_eq!(
        (displaced, counted(&rig)),
        (stated("close", "unasked", UNOPENED), (3, 1)),
        "the close of another run than the run of that open"
    );
    let kept = rig.step(Some(&named("span-2", Edge::Close, 12_000_000)));
    assert_eq!(
        (kept, counted(&rig)),
        (Step::Open, (5, 2)),
        "the close of that open's run is taken"
    );
}

/// A request of `run` at `edge` under `deadline_us`.
fn named(run: &str, edge: Edge, deadline_us: u64) -> Request {
    Request::new(run, edge, deadline_us, 4242).expect("a request")
}

/// The entries into the service closure so far, beside the page commands, the list reads and the admin
/// polls the scripted driver has taken.
fn entered(rig: &Rig) -> (u32, [usize; 3]) {
    (rig.entries.get(), taken())
}

/// The three requests of `run` at `edge` that the ask refuses ahead of the driver, each stepped once: one
/// whose deadline has passed at the clock's reading of 10,000,000, one whose deadline stands more than
/// five seconds ahead of that reading, and one for which the clock gives no reading. The clock's next
/// reading behind them is 10,001,000.
fn refused_early(rig: &mut Rig, run: &str, edge: Edge) -> [Step; 3] {
    rig.now_us.set(10_000_000);
    let passed = rig.step(Some(&named(run, edge, 9_999_999)));
    rig.now_us.set(10_000_000);
    let ahead = rig.step(Some(&named(run, edge, 15_000_001)));
    rig.blind.set(true);
    let clockless = rig.step(Some(&named(run, edge, 15_000_000)));
    rig.blind.set(false);
    [passed, ahead, clockless]
}

/// The three answers of [`refused_early`] where each refusal is answered `unasked` `at` its edge, each
/// reason written out.
fn unasked_early(at: &str) -> [Step; 3] {
    [
        "the request's deadline had passed when the owner took it",
        "the request's deadline stands more than five seconds ahead of the owner's clock",
        "the owner's clock gave no reading for the request",
    ]
    .map(|reason| stated(at, "unasked", reason))
}

/// The three steps of [`refused_early`] where each refused request ended with no answer.
const SILENT_EARLY: [Step; 3] = [Step::Unanswered, Step::Unanswered, Step::Unanswered];

/// The reason of a `close` whose run is not the run the ask keeps.
const UNOPENED: &str =
    "the request's run is not the run of the last open reading this owner answered";
/// The reason of a request behind an ask whose page command has not ended.
const STANDING: &str = "the page command of an earlier request has not ended";

/// A rig behind a page request that an ask left with no command. The `open` of `span-1` is answered. A
/// request of another holder, as a serving owner makes one, is answered with a page, and the volume holds
/// the list read behind that page. The `open` of `span-2` requests behind the held read, so the driver
/// submits no command for it, and it ends with no answer at a read more than two seconds behind its
/// deadline, its request still waiting. A service call of the case's own, as the owner's turn makes one,
/// then takes the list read, and the volume holds each page command from there on. By then the driver has
/// taken two page commands, two list reads and six admin polls, the ask has entered its service five
/// times, and the clock's next reading is 7,001,001.
fn behind_a_request_left_with_no_command(case: &str) -> Rig {
    let mut rig = Rig::new(case);
    let first = request(Edge::Open, 5_000_000);
    let steps = [rig.step(Some(&first)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page], "{case}");
    let other = rig.handle.request();
    rig.disk.service();
    SCRIPT.with_borrow_mut(|script| script.lists_held = true);
    rig.disk.service();
    assert_eq!(
        (rig.handle.ended(other), rig.handle.listing(), taken()),
        (true, true, [2, 2, 3]),
        "{case}: the other holder's page is published and its list read is held"
    );
    let earlier = named("span-2", Edge::Open, 5_000_000);
    assert_eq!(
        (rig.step(Some(&earlier)), taken()),
        (Step::Open, [2, 2, 4]),
        "{case}"
    );
    rig.now_us.set(7_000_001);
    assert_eq!(
        (rig.step(None), taken()),
        (Step::Unanswered, [2, 2, 5]),
        "{case}"
    );
    SCRIPT.with_borrow_mut(|script| script.lists_held = false);
    hold(true);
    rig.disk.service();
    let left = (
        rig.ask.silent.map(|earlier| rig.handle.ended(earlier)),
        rig.handle.listing(),
        entered(&rig),
    );
    assert_eq!(
        left,
        (Some(false), false, (5, [2, 2, 6])),
        "{case}: the request of span-2 waits with no command"
    );
    rig
}

/// An `open` whose own look submits an earlier ask's page command ends with no answer. The request of
/// `span-2` was left with no command behind a held list read ([`behind_a_request_left_with_no_command`]).
/// While that request waits, an `open` past its deadline, more than five seconds ahead and with no clock
/// reading each get no line, with no entry into the service: the receipt reads open, and a service call
/// of the owner's next turn would submit the waiting command inside the span. The next `open` that passes
/// those checks makes its one service call for the look, in which the driver submits that request's
/// command, the third it took, and the volume holds it: the receipt reads open, the `open` gets no line,
/// and the ask has entered its service once. The refused `open` asked for no page of its own: once the
/// earlier command has ended and its list read is taken, a further service call submits nothing. The same
/// request is then taken in one step of two entries, the look and the call of its own request, and is
/// answered with the fourth page. In the second rig the driver's submit of the waiting command is refused
/// for memory inside the look's call: the refusal ends the earlier request with no command and no list
/// read, so nothing stands, and the `open` is taken in that step of two entries. An ask that answered
/// such an `open` as `unasked` would return status 0 to a caller whose span then begins over the command
/// the `open`'s own call submitted.
#[test]
fn an_open_whose_look_submits_an_earlier_ask_s_page_command_ends_with_no_answer_and_asks_no_page() {
    let mut rig = behind_a_request_left_with_no_command("submitted-by-the-look");
    let refused = refused_early(&mut rig, "span-3", Edge::Open);
    assert_eq!(
        (refused, entered(&rig)),
        (SILENT_EARLY, (5, [2, 2, 6])),
        "over the request that waits with no command"
    );
    let next = named("span-3", Edge::Open, 12_000_000);
    assert_eq!(
        (rig.step(Some(&next)), entered(&rig)),
        (Step::Unanswered, (6, [3, 2, 6]))
    );
    hold(false);
    rig.disk.service();
    rig.disk.service();
    let ended = rig.ask.silent.map(|earlier| rig.handle.ended(earlier));
    assert_eq!(
        (ended, rig.handle.listing(), taken()),
        (Some(true), false, [3, 3, 8]),
        "the earlier command has ended and its list read is taken"
    );
    rig.disk.service();
    assert_eq!(taken(), [3, 3, 8], "no request of the refused open waits");
    assert_eq!(
        (rig.step(Some(&next)), entered(&rig)),
        (Step::Open, (8, [4, 3, 8])),
        "the request is taken in one step of two entries"
    );
    let steps = [rig.step(None), rig.step(None)];
    let anew = Step::Answered(page_lines("open", (10_003_000, 10_005_000, 4)));
    assert_eq!(
        (steps, entered(&rig)),
        ([Step::Open, anew], (10, [4, 4, 10]))
    );

    let mut rig = behind_a_request_left_with_no_command("refused-at-the-look");
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENOMEM));
    let taken_anew = rig.step(Some(&next));
    let ended = rig.handle.latest().map(|reading| reading.outcome);
    assert_eq!(
        (taken_anew, entered(&rig), ended),
        (
            Step::Open,
            (7, [4, 2, 6]),
            Some(Err(StatisticsFailure::Refused(-libc::ENOMEM)))
        ),
        "the refused submit ended the earlier request, and the open is taken"
    );
}

/// Over an earlier ask's page command that has not ended, an `open` that the ask refuses ahead of the
/// driver ends with no answer, and a `close` there is answered `unasked`. The `open` of `span-1` is
/// answered, and the run's `close` ends with no answer while the volume holds its command. An `open` of
/// `span-2` whose deadline has passed, one more than five seconds ahead and one with no clock reading each
/// get no line, with no entry into the service and no call of the driver. The same three refusals of a
/// `close` are each answered `unasked` with no entry, and so is the `close` of `span-2`, whose `open` got
/// no answer, as the close of a run that is not the run kept. The `close` of `span-1` makes the one call
/// of its look and is answered `unasked` for the standing command, and an `open` that reaches its look
/// gets no line behind that one call. The look of a further `open` ends the standing command, and the
/// driver submits the list read behind it inside that call; the `open`'s second clock reading is
/// withheld, and it gets no line over that list read. The `open` behind it is taken in one step of two
/// entries, whose look takes the list read. An ask that answered the early refusals of an `open` as
/// `unasked` would hand its caller status 0 over a page command that the volume still holds, one that
/// looked at the earlier receipt by a service call ahead of such an answer would enter the service on
/// those rows, one that forgot the earlier ask once its receipt read ended would answer the `open` whose
/// look ended the command over the list read of that command, and one that withheld a `close`'s answer
/// there would leave a run's last reading without its line.
#[test]
fn an_open_refused_ahead_of_the_driver_over_an_earlier_ask_s_standing_command_ends_with_no_answer()
{
    let mut rig = Rig::new("refused-over-a-standing-command");
    let open = request(Edge::Open, 5_000_000);
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page]);
    hold(true);
    assert_eq!(rig.step(Some(&request(Edge::Close, 5_000_000))), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(
        (rig.step(None), entered(&rig)),
        (Step::Unanswered, (5, [2, 1, 3]))
    );
    let refused = refused_early(&mut rig, "span-2", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (5, [2, 1, 3])));
    let closed = refused_early(&mut rig, "span-1", Edge::Close);
    assert_eq!(
        (closed, entered(&rig)),
        (unasked_early("close"), (5, [2, 1, 3]))
    );
    let another = rig.step(Some(&named("span-2", Edge::Close, 12_000_000)));
    assert_eq!(
        (another, entered(&rig)),
        (stated("close", "unasked", UNOPENED), (5, [2, 1, 3]))
    );
    let looked = rig.step(Some(&request(Edge::Close, 12_000_000)));
    assert_eq!(
        (looked, entered(&rig)),
        (stated("close", "unasked", STANDING), (6, [2, 1, 4]))
    );
    let looked = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    assert_eq!((looked, entered(&rig)), (Step::Unanswered, (7, [2, 1, 5])));
    hold(false);
    rig.missing.set(rig.reads.get() + 1);
    let ended = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    rig.missing.set(u32::MAX);
    assert_eq!(
        (ended, entered(&rig), rig.handle.listing()),
        (Step::Unanswered, (8, [2, 2, 6]), true),
        "the look ended the command, and its list read stands"
    );
    let anew = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    assert_eq!((anew, entered(&rig)), (Step::Open, (10, [3, 2, 7])));
}

/// The run of the last `open` the ask answered stays the run it keeps behind an `open` that got no
/// answer. In the history of [`behind_a_request_left_with_no_command`] the ask keeps `span-1`. An `open`
/// gets no line there, once under a run's name the ask has not seen, `span-3`, and once under the name of
/// the `open` that ended with no answer ahead of it, `span-2`. While the earlier command stands, the
/// `close` of `span-1` passes the rule of the run and is answered `unasked` for that command, behind the
/// one call of its look. Once the command has ended and its list read is taken, the `close` of the run
/// whose `open` got no line is answered `unasked` as the close of a run that is not the run kept, with no
/// entry, and the `close` of `span-1` is taken in one step of two entries and answered with a page of its
/// own. An ask that kept the run of an `open` it gave no answer would take that run's `close` and pair a
/// span that never began with a closing page, and would refuse the `close` of the span that did begin.
#[test]
fn the_run_of_the_last_answered_open_stays_the_run_kept_behind_an_open_that_got_no_answer() {
    for (case, run) in [("a-fresh-run", "span-3"), ("a-reused-run", "span-2")] {
        let mut rig = behind_a_request_left_with_no_command(case);
        let unanswered = rig.step(Some(&named(run, Edge::Open, 12_000_000)));
        let kept = request(Edge::Close, 12_000_000);
        assert_eq!(
            (rig.step(Some(&kept)), entered(&rig)),
            (stated("close", "unasked", STANDING), (7, [3, 2, 7])),
            "{case}: the close of the run kept, over the standing command"
        );
        hold(false);
        rig.disk.service();
        rig.disk.service();
        let later = rig.step(Some(&named(run, Edge::Close, 12_000_000)));
        assert_eq!(
            (later, entered(&rig)),
            (stated("close", "unasked", UNOPENED), (7, [3, 3, 9])),
            "{case}: the close of the run whose open got no answer"
        );
        assert_eq!(
            (rig.step(Some(&kept)), entered(&rig)),
            (Step::Open, (9, [4, 3, 9])),
            "{case}: the close of the run kept is taken in one step of two entries"
        );
        let steps = [rig.step(None), rig.step(None)];
        let page = Step::Answered(page_lines("close", (7_005_001, 7_007_001, 4)));
        assert_eq!(
            (steps, entered(&rig)),
            ([Step::Open, page], (11, [4, 4, 11])),
            "{case}"
        );
        assert_eq!(
            unanswered,
            Step::Unanswered,
            "{case}: the open gets no line"
        );
    }
}

/// Behind a published loss of the driver's device, an `open` that the ask refuses ahead of the driver ends
/// with no answer, and its run is not kept. In the first rig the loss is published through a page command
/// of another holder, as a serving owner's own request submits one, so no ask has ended with no answer.
/// The `open` of `span-1` past its deadline, more than five seconds ahead, with no clock reading and with
/// its second clock reading withheld each get no line, with no entry into the service and no call of the
/// driver. The `close` of `span-1` behind them is answered `unasked` as the close of a run that is not the
/// run kept, with no entry. None of those refusals made a request of the driver: a further service call
/// submits nothing and publishes nothing, though the service of a driver that is gone would publish a
/// further loss for a request that waited, with no native call, and the receipt of the case's next
/// request is the second, behind the other holder's one. In the second rig
/// the device is lost at the poll of a list read with no request waiting, so the driver publishes no loss
/// and its latest publication stays a page. No ask has ended with no answer either, and the three early
/// refusals of an `open` are answered `unasked`: nothing of those requests stands. The next `open` that
/// passes the checks is taken in one entry, in which the driver publishes the loss as its second reading,
/// and ends with no answer there; behind it the three early refusals get no line. In the third rig the ask
/// keeps the run of an `open` that was answered with a page, and the loss is published behind it through
/// another holder's command. The three early refusals of an `open` of `span-2` get no line and leave the
/// run kept as it was: the `close` of `span-2` is refused as the close of a run that is not the run kept,
/// and the `close` of `span-1` is taken in one entry and answered `lost`. An ask that answered a
/// refused `open` as `unasked` behind a published loss would hand its caller status 0 from a driver that
/// serves nothing, and would keep the run, so the run's `close` would be taken and answered `lost` for a
/// span that never began. One that made a request of the driver for an `open` it refused would leave that
/// request to the gone driver's next service, and one that dropped the run kept at a loss would refuse
/// the `close` of a span that had begun.
#[test]
fn an_open_refused_ahead_of_the_driver_behind_a_published_loss_ends_with_no_answer_and_its_run_is_not_kept()
 {
    let mut rig = Rig::new("refused-behind-a-loss");
    rig.handle.request();
    rig.disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    rig.disk.service();
    let lost = Err(StatisticsFailure::DeviceGone(Some(6)));
    assert_eq!(
        (rig.handle.latest().map(|reading| reading.outcome), taken()),
        (Some(lost), [1, 0, 1]),
        "the loss is the driver's latest publication"
    );
    let refused = refused_early(&mut rig, "span-1", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (0, [1, 0, 1])));
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = rig.step(Some(&request(Edge::Open, 12_000_000)));
    rig.missing.set(u32::MAX);
    assert_eq!(
        (unstamped, entered(&rig)),
        (Step::Unanswered, (0, [1, 0, 1])),
        "the second clock reading is withheld, with no ask silent"
    );
    let close = rig.step(Some(&request(Edge::Close, 12_000_000)));
    assert_eq!(
        (close, entered(&rig)),
        (stated("close", "unasked", UNOPENED), (0, [1, 0, 1]))
    );
    let published = || rig.handle.latest().map(|reading| reading.sequence);
    let ahead = published();
    rig.disk.service();
    assert_eq!(
        (ahead, published(), taken()),
        (Some(1), Some(1), [1, 0, 1]),
        "no request of a refused open waits"
    );
    // A receipt is its request's place in the order of the requests made, the first one 1.
    let next = format!("{:?}", rig.handle.request());
    assert_eq!(next, "StatisticsReceipt(2)", "the refusals made no request");

    let mut rig = Rig::new("loss-not-published");
    rig.handle.request();
    rig.disk.service();
    rig.disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    rig.disk.service();
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome.is_ok()));
    assert_eq!(
        (latest, rig.handle.listing(), taken()),
        (Some((1, true)), true, [1, 1, 2]),
        "the device is lost at the poll of the list read, and no loss is published"
    );
    let refused = refused_early(&mut rig, "span-1", Edge::Open);
    assert_eq!(
        (refused, entered(&rig)),
        (unasked_early("open"), (0, [1, 1, 2]))
    );
    let met = rig.step(Some(&request(Edge::Open, 12_000_000)));
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome));
    assert_eq!(
        (met, entered(&rig), latest),
        (Step::Unanswered, (1, [1, 1, 2]), Some((2, lost))),
        "the open that is taken publishes the loss and meets it"
    );
    let refused = refused_early(&mut rig, "span-1", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (1, [1, 1, 2])));

    let mut rig = Rig::new("a-kept-run-behind-a-loss");
    let open = request(Edge::Open, 5_000_000);
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page]);
    rig.handle.request();
    rig.disk.service();
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    rig.disk.service();
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome));
    assert_eq!(
        (latest, entered(&rig)),
        (Some((2, lost)), (3, [2, 1, 3])),
        "the loss is published behind the run's answered open"
    );
    let refused = refused_early(&mut rig, "span-2", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (3, [2, 1, 3])));
    let other = rig.step(Some(&named("span-2", Edge::Close, 15_000_000)));
    assert_eq!(
        (other, entered(&rig)),
        (stated("close", "unasked", UNOPENED), (3, [2, 1, 3]))
    );
    let kept = rig.step(Some(&request(Edge::Close, 15_000_000)));
    let gone = stated(
        "close",
        "lost",
        "the driver's device is gone with the code 6",
    );
    assert_eq!(
        (kept, entered(&rig)),
        (gone, (4, [2, 1, 3])),
        "the close of the run kept is taken and reads the loss"
    );
}

/// An `open` whose second clock reading fails behind a look that submitted a page command of another
/// holder is answered `unasked`, and that command stays out behind the answer. An ask ended with no
/// answer, its command has ended since and its list read is taken, so nothing of an earlier ask stands. A
/// request of another holder waits, as a serving owner makes one about once a second. The `open` of
/// `span-2` passes its checks and makes the one service call of its look, in which the driver takes the
/// waiting request and submits its page command, the second the driver took, and the volume holds that
/// command. The `open`'s second clock reading is withheld. The earlier ask's receipt reads ended, no list
/// read is stated and no loss is published, so the `open` is answered `unasked` in the clock's words,
/// behind one entry, with the other holder's receipt open. The line speaks of the ask's own requests: the
/// ask made none for this `open`, and a page command of the serving owner's own can stand behind any
/// answer. The `open`'s run is the run kept: its `close` is taken, in two entries. An ask that gave such
/// an `open` no line, because the call of its look had submitted a command, would turn each page command
/// that an owner's own request had waiting into a failed `open`.
#[test]
fn an_open_whose_stamp_fails_behind_a_look_that_submitted_another_holder_s_command_is_answered_unasked()
 {
    let mut rig = Rig::new("submitted-inside-the-look");
    let open = request(Edge::Open, 5_000_000);
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(rig.step(None), Step::Unanswered);
    hold(false);
    rig.disk.service();
    rig.disk.service();
    let other = rig.handle.request();
    hold(true);
    let ahead = (
        rig.ask.silent.map(|earlier| rig.handle.ended(earlier)),
        rig.handle.listing(),
        rig.handle.latest().map(|reading| reading.outcome.is_ok()),
        entered(&rig),
    );
    assert_eq!(
        ahead,
        (Some(true), false, Some(true), (2, [1, 1, 3])),
        "nothing of the earlier ask stands ahead of the look"
    );
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    rig.missing.set(u32::MAX);
    let clockless = stated(
        "open",
        "unasked",
        "the owner's clock gave no reading for the request",
    );
    let left = (
        rig.handle.ended(other),
        rig.handle.listing(),
        rig.handle.latest().map(|reading| reading.sequence),
    );
    assert_eq!(
        (unstamped, entered(&rig), left),
        (clockless, (3, [2, 1, 3]), (false, false, Some(1))),
        "the look's call submitted the other holder's command, which stays out behind the answer"
    );
    let close = rig.step(Some(&named("span-2", Edge::Close, 12_000_000)));
    assert_eq!(
        (close, entered(&rig), rig.handle.ended(other)),
        (Step::Open, (5, [2, 1, 5]), false),
        "the close of the open's run is taken"
    );
}

/// An `open` whose second clock reading, the stamp of its request, fails behind the look at a published
/// loss ends with no answer. In the first rig the poll of an `open`'s page command finds the device lost,
/// so that ask ends with no answer and its receipt, which the loss ended, is the one the next request
/// looks at. The next `open` reads the clock, makes the one service call of its look and reads the receipt
/// ended; its second reading of the clock is withheld, and it gets no line behind that one entry and two
/// reads of the clock, and the driver takes no command. In the second rig the loss is published inside
/// the look's own call. An ask ended with no answer, its command has ended since and its list read is
/// taken, so neither state holds ahead of the look; a request of another holder waits, and the driver's
/// submit of its command inside the look's call is refused with the device's loss, which the driver
/// publishes as its second reading. The `open`'s second clock reading is withheld, and it gets no line.
/// An ask that answered the missing stamp as `unasked` there would hand its caller status 0 from a driver
/// whose latest publication is the loss of its device, and one that read the two states ahead of its look
/// would answer the `open` of the second rig.
#[test]
fn an_open_whose_stamp_fails_behind_the_look_at_a_published_loss_ends_with_no_answer() {
    let mut rig = Rig::new("unstamped-behind-a-loss");
    let open = request(Edge::Open, 5_000_000);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    assert_eq!(
        (rig.step(None), entered(&rig)),
        (Step::Unanswered, (2, [1, 0, 1]))
    );
    let ended = rig.ask.silent.map(|earlier| rig.handle.ended(earlier));
    assert_eq!(
        ended,
        Some(true),
        "the loss ended the receipt the look reads"
    );
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = (rig.step(Some(&open)), entered(&rig), rig.reads.get());
    assert_eq!(unstamped, (Step::Unanswered, (3, [1, 0, 1]), 6));

    let mut rig = Rig::new("lost-inside-the-look");
    hold(true);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(rig.step(None), Step::Unanswered);
    hold(false);
    rig.disk.service();
    rig.disk.service();
    rig.handle.request();
    SCRIPT.with_borrow_mut(|script| script.log_page_rc.push_back(-libc::ENXIO));
    let ahead = (
        rig.ask.silent.map(|earlier| rig.handle.ended(earlier)),
        rig.handle.listing(),
        rig.handle.latest().map(|reading| reading.outcome.is_ok()),
        entered(&rig),
    );
    assert_eq!(
        ahead,
        (Some(true), false, Some(true), (2, [1, 1, 3])),
        "neither state holds ahead of the look"
    );
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome));
    let lost = Err(StatisticsFailure::DeviceGone(Some(6)));
    assert_eq!(
        (unstamped, entered(&rig), latest),
        (Step::Unanswered, (3, [2, 1, 3]), Some((2, lost))),
        "the look's call published the loss"
    );
}

/// Behind an ask that ended with no answer, an `open` that the ask refuses while the driver states a list
/// read outstanding ends with no answer, though that ask's receipt reads ended. In the first rig the
/// volume holds the list read behind an `open`'s page past two seconds behind the deadline: the ask ends
/// with no answer, its receipt ended and the read stated. An `open` of `span-2` past its deadline, more
/// than five seconds ahead and with no clock reading each get no line with no entry; one whose second
/// clock reading is withheld gets none behind the one call of its look, which the held read outlasts; and
/// the same three early refusals of a `close` are answered `unasked`. Once a service call of the case's
/// own has taken the list read, the three early refusals of the `open` are answered `unasked` again, and
/// the `open` is then taken in one step of two entries. In the second rig the driver abandons the list
/// read behind a `close`'s page at the poll that the scripted layer answers with the device's loss. No
/// request waited at that poll, so the driver's latest publication stays the page and not the loss, and
/// the read stays stated; the ask ends with no answer, and the three early refusals of an `open` get no
/// line. The next `open` that passes the early checks is taken in one step of two entries, the look and
/// the call of its own request, in which the driver publishes the loss as its third reading, and that
/// `open` ends with no answer at the loss: no state is left in which the ask takes no later request. An
/// ask that answered an `open` there as `unasked` would hand its caller status 0 over a list read
/// that a later service call, or the teardown of a driver that is gone, polls inside the span; one that
/// forgot the earlier ask ahead of the request's stamp would answer the row of the withheld reading; and
/// one that withheld the answer wherever an ask had ended with no answer would fail the rows behind the
/// read's take.
#[test]
fn an_open_refused_over_a_list_read_behind_an_ask_that_ended_with_no_answer_ends_with_no_answer() {
    let mut rig = Rig::new("list-read-outstanding");
    SCRIPT.with_borrow_mut(|script| script.lists_held = true);
    let open = request(Edge::Open, 5_000_000);
    assert_eq!(rig.step(Some(&open)), Step::Open);
    assert_eq!((rig.step(None), taken()), (Step::Open, [1, 1, 1]));
    rig.now_us.set(7_000_001);
    assert_eq!(
        (rig.step(None), entered(&rig)),
        (Step::Unanswered, (3, [1, 1, 2]))
    );
    let ended = rig.ask.silent.map(|earlier| rig.handle.ended(earlier));
    assert_eq!((ended, rig.handle.listing()), (Some(true), true));
    let refused = refused_early(&mut rig, "span-2", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (3, [1, 1, 2])));
    rig.missing.set(rig.reads.get() + 1);
    let unstamped = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    rig.missing.set(u32::MAX);
    assert_eq!(
        (unstamped, entered(&rig)),
        (Step::Unanswered, (4, [1, 1, 3]))
    );
    let closed = refused_early(&mut rig, "span-2", Edge::Close);
    assert_eq!(
        (closed, entered(&rig)),
        (unasked_early("close"), (4, [1, 1, 3]))
    );
    SCRIPT.with_borrow_mut(|script| script.lists_held = false);
    rig.disk.service();
    assert_eq!((rig.handle.listing(), taken()), (false, [1, 1, 4]));
    let asked = refused_early(&mut rig, "span-2", Edge::Open);
    assert_eq!(
        (asked, entered(&rig)),
        (unasked_early("open"), (4, [1, 1, 4]))
    );
    let anew = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    assert_eq!((anew, entered(&rig)), (Step::Open, (6, [2, 1, 4])));

    let mut rig = Rig::new("list-read-abandoned");
    let steps = [rig.step(Some(&open)), rig.step(None), rig.step(None)];
    let page = Step::Answered(page_lines("open", (2_000, 4_000, 1)));
    assert_eq!(steps, [Step::Open, Step::Open, page]);
    let close = request(Edge::Close, 5_000_000);
    assert_eq!(
        [rig.step(Some(&close)), rig.step(None)],
        [Step::Open, Step::Open]
    );
    SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
    assert_eq!(rig.step(None), Step::Open);
    rig.now_us.set(7_000_001);
    assert_eq!(
        (rig.step(None), entered(&rig)),
        (Step::Unanswered, (7, [2, 2, 4]))
    );
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome.is_ok()));
    assert_eq!(
        (latest, rig.handle.listing()),
        (Some((2, true)), true),
        "the loss is not published, and the abandoned read stays stated"
    );
    let refused = refused_early(&mut rig, "span-2", Edge::Open);
    assert_eq!((refused, entered(&rig)), (SILENT_EARLY, (7, [2, 2, 4])));
    let met = rig.step(Some(&named("span-2", Edge::Open, 12_000_000)));
    let lost = Err(StatisticsFailure::DeviceGone(Some(6)));
    let latest = rig
        .handle
        .latest()
        .map(|reading| (reading.sequence, reading.outcome));
    assert_eq!(
        (met, entered(&rig), latest),
        (Step::Unanswered, (9, [2, 2, 4]), Some((3, lost))),
        "the open that is not refused is taken and meets the loss"
    );
}
