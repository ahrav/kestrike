//! [`text`] writes the record of one run: one JSON object on one line, which no `MEASURE` line
//! reads.
//!
//! Its members, in this order: `form` (2, or `"hit-gate"`); `workload_sha256`, the digest of
//! the workload file the command was given, which a driver's header names and the hit gate's
//! file does not attest: the hit gate's header holds no kind and no workload digest, so its
//! lines take their kind, and its large row its size, from that file; `samples_sha256`, the
//! SHA-256 of the samples file's bytes as the command read them, in either form, written alike
//! with `--samples-sha256` and without it: under that flag the command refuses a file whose
//! bytes have another SHA-256 ahead of the record and creates none, so the member names the
//! bytes read and does not say that a stated digest was held to them; for a driver's file
//! `plan_sha256`, where the command was given the run's plan with `--plan` and the plan held:
//! the SHA-256 of the plan file's bytes, which the command held line by line to the plan that
//! the workload file's bytes yield for the header's `run`; it names the file the command was
//! given, and a samples file states no plan that its driver read. A record of a driver's file
//! without
//! the member is of a call that was given no plan: its absence states that no plan was held,
//! and a reader takes it for no pass; for a driver's file `run`,
//! the header's name of the run, and `members`, the header's members, each as the header states
//! it, where the hit gate's record holds `samples_sha256` alone of the four: by the digest,
//! the run and the members a reader joins a record to the one file its counts were taken from
//! and to the records that the run's own programs keep of it, which the command leaves unread;
//! `seed`;
//! `zero_unix_us` (for the hit gate's form its header's `started_unix_ms` times 1,000, written
//! exactly whatever the header's number: a wall reading of whole milliseconds that the cell
//! takes as its run starts, just behind the start of its sample clock);
//! `outcomes`, the count of rows by outcome; `owners`, the count of rows by the owner that
//! answered, under `null` where none did, and for the hit gate's form under the label of the
//! run's one routed owner, which every row carries; `sizes`, for each body size of the workload file the
//! `hits` and the `fills` of the steady phase that a latency line stands on, the hits of the
//! GETs of a key of the population and the acknowledged fills behind a miss of a key outside
//! it, as `rows` takes them, each with its `count` and
//! the nearest-rank `p50_us`, `p90_us`, `p99_us` and `p999_us` of its latencies, `null` where it
//! holds no sample; a hit of a key outside the population and a fill behind a miss of a key
//! of the population stand in `outcomes` and in no table; `expected`, for each latency row of the form the count of the `requests` it
//! expects and of the `others` among them, which ended with another outcome, as `rows` counts
//! them for the bound of one in a thousand; `lag_us`, the largest first attempt less intended send among the steady GET
//! rows; `rates`, for each closed-loop phase its rows of every outcome a second over its span,
//! a whole number rounded down, so a phase of less than one row a second reads 0 as a phase
//! of no row does, and `null` for a phase that spans no time; `in_flight`, for each phase the
//! file opens, a count of requests in flight at one instant. For the steady phase of a
//! driver's file it is the greatest `in_flight` among the phase's rows, the driver's own count
//! of the requests its client held admitted directly behind an admission, which `schedule`
//! holds between the least count that the phase's stamps force and the most that they admit;
//! the count is 0 for a steady phase that holds no row. For every other phase it is the count
//! that the stamps and the order of the rows force, as `run::in_flight` counts it: a request
//! counts from
//! its start to the instant before its end, ends are applied ahead of starts at one stamp, and
//! a request of no length holds one slot beside the requests that span its stamp and beside
//! those that start there on an
//! earlier row and end later; several requests of no length at one stamp count as one. A
//! driver's two closed loops and the cell admit in the rows' order.
//! The stamps are whole microseconds, and that count is the least that the file forces: no
//! run that wrote the file held fewer requests at once, so the count is never above the
//! run's own. The count is 0 for a phase that holds no row; the hit
//! gate's file opens no phase, and its one member `steady` counts every GET from its
//! `admitted_us`; for a driver's file `in_flight_most`, for each phase the file opens, the
//! most requests that the stamps admit in flight at one instant, whatever the order of the
//! rows, as `run::in_flight_most` counts it: a request counts from its start through its end
//! and starts are applied ahead of ends at one stamp, so no run that wrote the file held
//! more requests at once. In a driver's two closed loops `in_flight` and `in_flight_most` are
//! the lower and the upper bound
//! of the run's own count, which is exact where the two are equal; for a driver's file
//! `in_flight_mean`, for each of its two closed-loop phases the mean count of requests in
//! flight, the sum of each row's end less its start over the phase's span, as a number of at
//! most three decimals rounded down, and `null` for a phase that spans no time: the mean a
//! throughput row is held to, as `rows` states, which stands at or under the run's own count
//! and so at or under `in_flight_most`; for a driver's file `held_share`, for each of its two
//! closed-loop phases the share of the phase's slot time, the workload file's `concurrency`
//! times the phase's span, that its requests held which ended otherwise than the phase's
//! throughput row expects, each from its start to its end, as a number of at most three
//! decimals rounded up, and `null` for a phase that spans no time: the share a throughput
//! row is held to, as `rows` states, written also where the row gives no line, and rounded
//! up so that a share above the twentieth a line allows never reads at it; for a driver's
//! file `debug_assertions`, the header's
//! word on the driver's build, which is `true` for a rehearsal that gives no line; for a
//! driver's file `counters`, what the phase lines state of the client's port: for each of the
//! three phases the six counts at its `begin`, read ahead of the phase, and at its `end`, read
//! behind it, in the file's order, the port's five allowance counts, of inbound bandwidth,
//! outbound bandwidth, packets a second, tracked connections and link-local traffic, and then
//! the receiving port's count of missed frames, with each count's `difference`, in that same
//! order, the later reading less the
//! earlier. A count is `null` where its line states `null`, and a difference is `null` where
//! either reading is missing or the later is the lower, as `run::risen` holds it: a count
//! that was not read is never 0, and a count that was reset and passed its earlier reading
//! again gives a difference under its true rise. The member is `null` for a file of the earlier
//! form, whose phase lines state no counters. The record names no regime and no tenth of a
//! phase, and neither the read-back's two lines nor the client's own counters of a phase line
//! enter it. For a driver's file `poll`, what the phase lines state of the thread that turns
//! the client's poll: for each of the three phases `cpu_us`, the CPU time the thread took in
//! the phase, the closing line's `poll_cpu_us` less the opening line's; `turns`, the count of
//! the thread's turns in the phase, the same difference of `poll_turns`; and `longest_us`, the
//! thread's longest turn of the phase, the closing line's `poll_longest_us`. A difference is
//! `null` where either line states no such reading or the later is the lower, and the longest
//! turn where the closing line states none: a reading that was not taken is never 0. Behind
//! the three phases `poll` holds `longest_span`, one fixed word for what `longest_us` spans,
//! `turn-call`: the call of one turn of the polling thread. The span opens at the turn's own
//! time, which the thread reads as the turn takes the table's work, and ends at one reading
//! of the same clock that the turn makes behind the publication of what it decided, that
//! publication's wakes and its count of refused reports. It leaves out the wait for the
//! table's lock ahead of
//! the turn's time, the recovery of the port, the look at the port with its read of the
//! port's counts, and the wait between two turns. It is wall time in whole microseconds on
//! the runtime's clock, so it holds time in which the system had the thread off its
//! processor, and it is taken over each turn that the phase's two lines count between them,
//! an idle one and one whose poll failed among them. It is no bound on the wait of a
//! datagram. The
//! member is `null` for a file of the earlier form, whose phase lines state no counters. For
//! a driver's file `volume_page`, the two readings of the volume's statistics
//! page that the file holds around its saturation span: under `open` the group of page lines
//! directly ahead of the saturation's opening line and under `close` the one directly behind
//! its closing line. A side that states a page holds the members of its three lines in the
//! lines' order, `page`, `asked_us`, `returned_us`, `sequence`, `read`, `write`, `exceeded`,
//! `page_read_latency` and `page_write_latency`; a side whose reading gave no page holds its
//! `state` and, as `failed`, its reason; and a side the file does not hold has the state
//! `missing` and `null` for the reason. `note` is `null` where the two sides are a pair, and
//! otherwise `the saturation span has no attribution: ` with the first of six causes that
//! holds: a side is missing; a side holds no page; a group stands in the other's place, which
//! is out of order; a side's sequence is 0, which is no publication, since the page's first
//! publication holds the sequence number 1; the close's sequence is not above the open's,
//! which is stale; or the stamps do not run open asked, open returned, close asked, close
//! returned, which is out of order. A `null` note says that the two readings are consistent
//! as the file states them, and nothing in the file shows that both are of one volume, of one
//! owner's clock or of one run of the device's driver: a client that answers asks one volume
//! for both readings, stamps both on one clock, and answers a reading that gave none where it
//! cannot. The
//! stamps stand on the clock of the owner that read the page, and the record holds them to
//! no stamp of a row. `returned_us` is the time of a reading's return, and no time at which
//! the device refreshed its page. The record states no difference of the two pages and no
//! queue length, and no cause refuses the file or moves a line. For a driver's file read
//! beside the client class's sustained rate, which the
//! command requires, `sustained_bits_per_second`, that rate as given, and `throughput`: for
//! each of the three phases, in the file's order, the `cap` that applies to it, as `cap`
//! derives it from that rate and the workload file, the fills' cap for the load and the hits'
//! cap for the steady phase and for the saturation, and `uncapped`, the phase's body bytes a
//! second as `rows::rate` computes them from the file, over the load's acknowledged fills and
//! over the steady phase's and the saturation's hits, and `null` for a phase that spans no
//! time. The load's and the saturation's figures are those of their throughput rows, which a
//! row's line prints where it stands at or under the cap; the steady phase gives no throughput
//! row, and its figure enters no line; for a driver's file
//! `owner_port`, the sentence that the owner's port is not read, and behind
//! it, where the header states one, `caller`, the header's word on how the driver takes the
//! client's decisions, as the header states it: a record without the member is of a header
//! without it and states nothing of the caller's form; and, for
//! the hit gate's form, its `slots`
//! and under `comparison` the sentence on its byte comparison.

use std::collections::{BTreeMap, BTreeSet};

use super::cap::Caps;
use super::rows::{ROWS, held_share, rate, tallies};
use super::run::{
    Form, Group, Polled, Run, Stage, in_flight, in_flight_most, numbered, object, risen,
    thousandths,
};
use crate::hit_gate::{QUANTILES, quantile};
use crate::measure::samples::Outcome;
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// Each outcome that a row of a driver's file or of the hit gate's file reads, with the word the
/// row writes for it, in the order of `outcomes`. Neither file holds a `mismatched` row: a driver
/// that reads other bytes than a key's content stops with its `failed` line, and the hit gate's
/// cell gives a GET the stratum `hit` behind its own comparison of the returned bytes.
const OUTCOMES: [(Outcome, &str); 5] = [
    (Outcome::Hit, "hit"),
    (Outcome::Miss, "miss"),
    (Outcome::Acked, "acked"),
    (Outcome::Refused, "refused"),
    (Outcome::Error, "error"),
];

const COMPARISON: &str = "the cell gives a GET the stratum hit only behind its own comparison of \
                          every returned byte with the record it generates, and its samples file \
                          holds no count of compared bytes";

/// The sentence of a driver's record on the owner's side of the run.
const OWNER_PORT: &str = "the owner's port is not read in a driven run: an owner reports no \
                          counters to a client, and the members of the run's order stand for \
                          the owner's side";

fn number(value: Option<u64>) -> String {
    value.map_or("null".to_owned(), |value| value.to_string())
}

/// The record's `counters` of a driver's run: for each phase the port's six counts at its two
/// bounds and each count's difference, and `null` where the file's phase lines state none.
fn counters(run: &Run) -> String {
    let listed = |counts: [Option<u64>; 6]| format!("[{}]", counts.map(number).join(", "));
    let phases = run.phases.iter().map(|phase| {
        let [ahead, behind] = phase.counters.as_ref()?;
        let rise = std::array::from_fn(|at| risen(ahead.port[at], behind.port[at]));
        let bounds = [
            ("begin".to_owned(), listed(ahead.port)),
            ("end".to_owned(), listed(behind.port)),
            ("difference".to_owned(), listed(rise)),
        ];
        Some((phase.stage.word().to_owned(), object(bounds)))
    });
    let phases: Option<Vec<(String, String)>> = phases.collect();
    phases.map_or("null".to_owned(), object)
}

/// The word of the record's `longest_span`, which says what a phase's `longest_us` spans: the
/// call of one turn of the polling thread, from the turn's own time to one reading of the
/// same clock behind the turn's publication, ahead of the fold and of the call's return. It
/// holds no recovery of the port, no look at the port and no wait between two turns, as the
/// module's text states.
const LONGEST_SPAN: &str = "turn-call";

/// The record's `poll` of a driver's run: for each phase the CPU time that the thread that
/// turns the client's poll took in it, the count of that thread's turns in it and its longest
/// turn of it, each `null` where the phase's lines state no reading for it, with
/// [`LONGEST_SPAN`] behind the phases, and `null` for the member where the file's phase lines
/// state no counters.
fn poll(run: &Run) -> String {
    let phases = run.phases.iter().map(|phase| {
        phase.counters.as_ref()?;
        let Polled {
            turns: [turned, turns],
            cpu_us: [ahead_us, behind_us],
            longest_us,
        } = phase.poll;
        let stated = [
            ("cpu_us".to_owned(), number(risen(ahead_us, behind_us))),
            ("turns".to_owned(), number(risen(turned, turns))),
            ("longest_us".to_owned(), number(longest_us)),
        ];
        Some((phase.stage.word().to_owned(), object(stated)))
    });
    let phases: Option<Vec<(String, String)>> = phases.collect();
    let span = ("longest_span".to_owned(), quoted(LONGEST_SPAN));
    phases.map_or("null".to_owned(), |phases| {
        object(phases.into_iter().chain([span]))
    })
}

/// The words that open the note of a saturation span whose two groups give no pair of pages.
const NO_ATTRIBUTION: &str = "the saturation span has no attribution: ";

/// The record's `volume_page` of a driver's run: under `open` and `close` the group of page
/// lines at that place of the file, and under `note` the first cause for which the two give
/// the saturation span no attribution, or `null` for a pair. A side is the members of a page's
/// three lines in the lines' order, or the `state` and the reason, `failed`, of a reading that
/// gave no page, and the state `missing` with no reason where the file holds no group there.
fn volume_page(pages: &[Option<Group>; 2]) -> String {
    let named = |members: &[(&str, String)]| {
        let members = members.iter();
        object(members.map(|(name, value)| ((*name).to_owned(), value.clone())))
    };
    let three = |[ops, bytes, time]: [u64; 3]| {
        let counts = [("ops", ops), ("bytes", bytes), ("time_us", time)];
        named(&counts.map(|(name, count)| (name, count.to_string())))
    };
    let bins = |bins: &[[u64; 3]]| {
        let bins = bins.iter().map(|bin| format!("{bin:?}"));
        format!("[{}]", bins.collect::<Vec<String>>().join(", "))
    };
    let side = |group: &Option<Group>| match group.as_ref().map(|group| (group.close, &group.page))
    {
        None => named(&[("state", quoted("missing")), ("failed", "null".to_owned())]),
        Some((_, Err((state, reason)))) => {
            named(&[("state", quoted(state)), ("failed", quoted(reason))])
        }
        Some((close, Ok(page))) => {
            let exceeded = [
                "volume_iops_us",
                "volume_throughput_us",
                "instance_iops_us",
                "instance_throughput_us",
            ];
            let exceeded: Vec<(&str, String)> = exceeded
                .into_iter()
                .zip(page.exceeded.map(|time| time.to_string()))
                .collect();
            named(&[
                ("page", quoted(if close { "close" } else { "open" })),
                ("asked_us", page.asked_us.to_string()),
                ("returned_us", page.returned_us.to_string()),
                ("sequence", page.sequence.to_string()),
                ("read", three(page.read)),
                ("write", three(page.write)),
                ("exceeded", named(&exceeded)),
                ("page_read_latency", bins(&page.read_latency)),
                ("page_write_latency", bins(&page.write_latency)),
            ])
        }
    };
    let placed = pages.each_ref().map(|group| group.as_ref());
    let cause = match placed.map(|group| group.map(|group| (group.close, group.page.as_ref()))) {
        [None, _] | [_, None] => Some("a side is missing"),
        [Some((_, Err(_))), _] | [_, Some((_, Err(_)))] => Some("a side holds no page"),
        [Some((true, _)), _] | [_, Some((false, _))] => {
            Some("a group stands in the other's place, which is out of order")
        }
        [Some((_, Ok(open))), Some((_, Ok(close)))] => {
            let stamps = [
                open.asked_us,
                open.returned_us,
                close.asked_us,
                close.returned_us,
            ];
            if open.sequence == 0 || close.sequence == 0 {
                Some("a side's sequence is 0, which is no publication")
            } else if close.sequence <= open.sequence {
                Some("the close's sequence is not above the open's, which is stale")
            } else if !stamps.is_sorted() {
                Some(
                    "on the owner's clock the stamps do not run open asked, open returned, \
                     close asked, close returned, which is out of order",
                )
            } else {
                None
            }
        }
    };
    let note = cause.map_or("null".to_owned(), |cause| {
        quoted(&format!("{NO_ATTRIBUTION}{cause}"))
    });
    named(&[
        ("open", side(&pages[0])),
        ("close", side(&pages[1])),
        ("note", note),
    ])
}

/// The count and the quantiles of `latencies`, in microseconds.
fn figures(latencies: impl Iterator<Item = u64>) -> String {
    let mut sorted: Vec<u64> = latencies.collect();
    sorted.sort_unstable();
    let quantiles = QUANTILES.iter();
    let quantiles =
        quantiles.map(|(name, q)| (format!("{name}_us"), number(quantile(&sorted, *q))));
    object(
        [("count".to_owned(), sorted.len().to_string())]
            .into_iter()
            .chain(quantiles),
    )
}

/// The record of `run`, the run of a samples file whose bytes have the SHA-256 `samples_sha256`,
/// with `plan_sha256`, the SHA-256 of the plan file the command held for a driver's run, where
/// it was given one, read beside `wire`, the client class's sustained rate in bits a second
/// with the caps it gives the workload's mix, where the command was given one.
pub(super) fn text(
    workload: &Workload,
    run: &Run,
    samples_sha256: &str,
    plan_sha256: Option<&str>,
    wire: Option<(u64, Caps)>,
) -> String {
    let staged = |stage: Stage| {
        run.requests
            .iter()
            .filter(move |request| request.stage == stage)
    };
    let outcomes = OUTCOMES.map(|(outcome, word)| {
        let count = run
            .requests
            .iter()
            .filter(|request| request.outcome == outcome);
        (word.to_owned(), count.count().to_string())
    });
    let mut owners: BTreeMap<Option<u64>, u64> = BTreeMap::new();
    for request in &run.requests {
        *owners.entry(request.owner).or_default() += 1;
    }
    let owners = owners.into_iter();
    let sizes: BTreeSet<u64> = workload.object_bytes().iter().copied().collect();
    let sizes = sizes.into_iter().map(|size| {
        // The samples of a latency line by the tape's role: a hit of a GET of a key of the
        // population, or an acknowledged fill of a key outside it, which stands behind its miss.
        let of = |fill: bool| {
            let sized = staged(Stage::Steady).filter(move |request| {
                let sampled = request.fill == fill && request.absent == fill && request.counts();
                sampled && request.bytes == size
            });
            figures(sized.map(|request| request.latency_us))
        };
        let both = [
            ("hits".to_owned(), of(false)),
            ("fills".to_owned(), of(true)),
        ];
        (size.to_string(), object(both))
    });
    let gets = staged(Stage::Steady).filter(|request| !request.fill);
    let stages: Vec<Stage> = match run.form {
        Form::Driven { .. } => run.phases.iter().map(|phase| phase.stage).collect(),
        Form::Gate { .. } => vec![Stage::Steady],
    };
    // A driver's steady rows state the count: its loop admits a later call ahead of one it
    // keeps waiting, so the order of its rows says nothing of two starts at one stamp. Every
    // other loop admits in the rows' order.
    let flown = |stage: Stage| {
        let stated = run.phases.iter().find(|phase| phase.stage == stage);
        match stated {
            Some(phase) if stage == Stage::Steady => phase.in_flight,
            _ => in_flight(staged(stage).map(|request| (request.start_us, request.end_us))),
        }
    };
    let most = |stage: Stage| {
        in_flight_most(staged(stage).map(|request| (request.start_us, request.end_us)))
    };
    let by_stage = |count: &dyn Fn(Stage) -> u64| {
        let counts = stages.iter();
        object(counts.map(|stage| (stage.word().to_owned(), count(*stage).to_string())))
    };
    // The two closed-loop phases of a driver's file, each with its span in microseconds.
    let closed = || {
        let closed = run.phases.iter();
        let closed = closed.filter(|phase| phase.stage != Stage::Steady);
        closed.map(|phase| (phase.stage, u128::from(phase.end_us - phase.begin_us)))
    };
    let or_null = |figure: Option<String>| figure.unwrap_or("null".to_owned());
    let rates = closed().map(|(stage, span)| {
        let rows = staged(stage).count() as u128 * 1_000_000;
        let rate = rows.checked_div(span).map(|rate| rate.to_string());
        (stage.word().to_owned(), or_null(rate))
    });
    let means = closed().map(|(stage, span)| {
        let mean = thousandths(run.flown_us(stage), span);
        (stage.word().to_owned(), or_null(mean))
    });
    let shares = closed().map(|(stage, span)| {
        let share = held_share(workload, run, stage, span);
        (stage.word().to_owned(), or_null(share))
    });
    let form = match run.form {
        Form::Driven { .. } => "2",
        Form::Gate { .. } => "\"hit-gate\"",
    };
    let [hits, large, fills] = tallies(workload, run);
    let tallied = [&hits, &hits, &hits, &large, &fills].into_iter();
    let latency_rows = match run.form {
        Form::Driven { .. } => 5,
        Form::Gate { .. } => 4,
    };
    let expected = ROWS
        .iter()
        .zip(tallied)
        .take(latency_rows)
        .map(|(name, tally)| {
            let counts = [
                ("requests".to_owned(), tally.expected.to_string()),
                ("others".to_owned(), tally.others.to_string()),
            ];
            ((*name).to_owned(), object(counts))
        });
    let mut members = vec![
        ("form".to_owned(), form.to_owned()),
        ("workload_sha256".to_owned(), quoted(workload.sha256())),
        ("samples_sha256".to_owned(), quoted(samples_sha256)),
    ];
    if let Form::Driven { name, .. } = &run.form {
        let held = plan_sha256.map(|digest| ("plan_sha256".to_owned(), quoted(digest)));
        members.extend(held);
        members.push(("run".to_owned(), quoted(name)));
        members.push(("members".to_owned(), numbered(&run.members)));
    }
    members.extend([
        ("seed".to_owned(), run.seed.to_string()),
        ("zero_unix_us".to_owned(), run.zero_unix_us.to_string()),
        ("outcomes".to_owned(), object(outcomes)),
        (
            "owners".to_owned(),
            object(owners.map(|(owner, count)| (number(owner), count.to_string()))),
        ),
        ("sizes".to_owned(), object(sizes)),
        ("expected".to_owned(), object(expected)),
        (
            "lag_us".to_owned(),
            number(gets.map(|get| get.lag_us).max()),
        ),
        ("rates".to_owned(), object(rates)),
        ("in_flight".to_owned(), by_stage(&flown)),
    ]);
    match &run.form {
        Form::Driven {
            debug_assertions,
            caller,
            pages,
            ..
        } => {
            members.push(("in_flight_most".to_owned(), by_stage(&most)));
            members.push(("in_flight_mean".to_owned(), object(means)));
            members.push(("held_share".to_owned(), object(shares)));
            let built = debug_assertions.to_string();
            members.push(("debug_assertions".to_owned(), built));
            members.push(("counters".to_owned(), counters(run)));
            members.push(("poll".to_owned(), poll(run)));
            members.push(("volume_page".to_owned(), volume_page(pages)));
            if let Some((bits, caps)) = wire {
                members.push(("sustained_bits_per_second".to_owned(), bits.to_string()));
                let rows = [
                    (Stage::Load, Outcome::Acked, caps.fill),
                    (Stage::Steady, Outcome::Hit, caps.hit),
                    (Stage::Saturation, Outcome::Hit, caps.hit),
                ];
                let rows = rows.map(|(stage, outcome, cap)| {
                    let uncapped = rate(run, stage, outcome).map(|rate| rate.to_string());
                    let both = [
                        ("cap".to_owned(), cap.to_string()),
                        ("uncapped".to_owned(), or_null(uncapped)),
                    ];
                    (stage.word().to_owned(), object(both))
                });
                members.push(("throughput".to_owned(), object(rows)));
            }
            members.push(("owner_port".to_owned(), quoted(OWNER_PORT)));
            if let Some(caller) = caller {
                members.push(("caller".to_owned(), quoted(caller)));
            }
        }
        Form::Gate { slots } => {
            members.push(("slots".to_owned(), slots.to_string()));
            members.push(("comparison".to_owned(), quoted(COMPARISON)));
        }
    }
    format!("{}\n", object(members))
}
