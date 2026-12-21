//! The probe models device timing for multi-extent GETs: `outside_arm::Arm` orders and times the volume's reads.

use crate::index::ShardIndex;
use crate::storage::device::sim::Captured;
use crate::storage::outside_arm::{Arm, Command, Terms};
use crate::storage::owner_fixture::{
    SimControl, arena_sized, device_shaped, publish_sequence, sequence_storage_serving,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::{CommandToken, EngineBudget, Operation, WorkBudget};

use super::client::{Client, SessionState};
use super::fetch::{FetchConfig, Outcome, Releases};
use super::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use super::link::{Faults, LinkEnd, network};
use super::owner::OwnerConfig;
use super::owner_tests::{Mux, OWNER, client_config, configured_client, key, start_on};
use super::packet::test_pool;
use super::requests::RequestId;
use super::serve::{GRANT_ROUND, ServeConfig};
use super::session::Caps;

const STEP_US: u64 = 50;
const SPAN: u32 = 256 * 1024;
const EXTENTS: u32 = 18;
const MOVED_US: f64 = 500.0;

struct Sent {
    arrive_us: f64,
    token: CommandToken,
    command: Command,
}

#[derive(Debug, Clone, Copy)]
struct Served {
    command: Command,
    positioned: bool,
    busy_us: f64,
    moved_us: f64,
    done_us: f64,
}

struct Disk<'c> {
    control: &'c SimControl,
    terms: Terms,
    arm: Arm,
    sent: Vec<Sent>,
    serving: Option<(Sent, Served)>,
    waiting: bool,
    clock_us: f64,
    served: Vec<Served>,
    ranges: Vec<(u64, u64)>,
    most: usize,
    on: bool,
    staying: bool,
}

impl<'c> Disk<'c> {
    fn new(control: &'c SimControl, terms: Terms) -> Self {
        control.clear_capture();
        Disk {
            control,
            terms,
            arm: Arm::new(terms, 1.0),
            sent: Vec::new(),
            serving: None,
            waiting: true,
            clock_us: 0.0,
            served: Vec::new(),
            ranges: Vec::new(),
            most: 0,
            on: false,
            staying: false,
        }
    }

    fn absorb(&mut self, now_us: f64) {
        let capture = self.control.capture();
        assert!(!capture.overflow, "the capture's bound");
        for event in capture.events {
            let Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } = event
            else {
                continue;
            };
            self.ranges.push((device.start(), device.end()));
            if self.on {
                self.control.hold(token);
                self.sent.push(Sent {
                    arrive_us: now_us + self.terms.behind_us,
                    token,
                    command: Command {
                        start: device.start(),
                        bytes: (device.end() - device.start()) as u32,
                        write: false,
                    },
                });
            }
        }
        self.control.clear_capture();
        self.most = (self.most).max(self.sent.len() + usize::from(self.serving.is_some()));
    }

    /// `start` returns `false` if no command has arrived by `at_us`. Otherwise, it selects the arrived command requiring the least positioning within the first `held` queue entries. When `linger_us > 0` or `segments > 0` and the selection requires positioning, the arm prefers the first awaited follower arriving after `at_us`. If no such follower exists and `arm.leaves(at_us) > now_us`, `start` sets `staying` and returns `false`.
    fn start(&mut self, at_us: f64, now_us: f64) -> bool {
        self.staying = false;
        if !matches!(self.sent.first(), Some(sent) if sent.arrive_us <= at_us) {
            self.waiting = true;
            return false;
        }
        let leave = match self.waiting {
            true => at_us + self.terms.idle_us,
            false => at_us,
        };
        let formed = self.terms.linger_us > 0.0 || self.terms.segments > 0;
        let reach = self.sent.len().min(self.terms.held);
        let (mut pick, mut least, mut from) = (0, f64::INFINITY, leave);
        for (at, sent) in self.sent[..reach].iter().enumerate() {
            if sent.arrive_us > at_us {
                break;
            }
            let (positioning, begin) = match self.arm.through(at_us, sent.command.start) {
                _ if formed && self.arm.holds(sent.command) => (0.0, at_us),
                Some(wait) => (wait, at_us),
                None if formed => {
                    let left = self.arm.leaves(leave);
                    (self.arm.positioning(left, sent.command.start), leave)
                }
                None => (self.arm.positioning(leave, sent.command.start), leave),
            };
            if positioning < least {
                (pick, least, from) = (at, positioning, begin);
            }
        }
        let mut begin = if least > 0.0 { from } else { at_us };
        if formed && least > 0.0 {
            let awaited = (self.sent.iter()).position(|sent| {
                sent.arrive_us > at_us && self.arm.awaits(sent.arrive_us, sent.command)
            });
            match awaited {
                Some(at) => (pick, begin) = (at, self.sent[at].arrive_us),
                None if self.arm.leaves(at_us) > now_us => {
                    self.staying = true;
                    return false;
                }
                None => {}
            }
        }
        self.waiting = false;
        let sent = self.sent.remove(pick);
        let (done_us, positioned) = self.arm.serve(begin, sent.command);
        let transfer = f64::from(sent.command.bytes) / self.terms.track_bytes * self.terms.turn_us;
        let served = Served {
            command: sent.command,
            positioned,
            busy_us: done_us - at_us,
            moved_us: done_us - at_us - transfer,
            done_us,
        };
        self.serving = Some((sent, served));
        true
    }

    /// `run_to` releases tokens for services completed by `now_us`. Whenever the arm becomes idle, `start` selects among eligible commands at the later of `clock_us` and the first queued arrival, up to `now_us`.
    fn run_to(&mut self, now_us: f64) {
        loop {
            match &self.serving {
                Some((_, served)) if served.done_us <= now_us => {
                    let (sent, served) = self.serving.take().expect("a service");
                    self.control.release(sent.token);
                    self.clock_us = served.done_us;
                    self.served.push(served);
                }
                Some(_) => return,
                None => {}
            }
            let at_us = match self.sent.first() {
                Some(sent) if sent.arrive_us <= self.clock_us => self.clock_us,
                Some(sent) if sent.arrive_us <= now_us => {
                    self.waiting = true;
                    sent.arrive_us
                }
                _ => break,
            };
            self.clock_us = at_us;
            if !self.start(at_us, now_us) {
                if self.staying {
                    return;
                }
                break;
            }
        }
        self.waiting = true;
        self.clock_us = self.clock_us.max(now_us);
    }
}

#[derive(Debug, Clone, Copy)]
struct Form {
    terms: Terms,
    read_ahead: u8,
    /// The client's window in fragments.
    window: u32,
    /// The application's pace in bytes per second.
    pace: u64,
    /// The number of gets that start together.
    group: usize,
    objects: usize,
    /// When `commanded == 0`, `ServeCore::wants_grant` requires at least `min(round, buffers)` free buffers.
    round: u32,
    /// `gap_us` spaces successive objects' get deadlines in microseconds. At 0, gets start in groups of up to `form.group`.
    gap_us: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Got {
    wait_us: f64,
    first_us: f64,
    commands: u32,
    positioned: u32,
    /// `moves` counts commands with `bytes > 4096` and `moved_us > MOVED_US`.
    moves: u32,
    busy_us: f64,
    busy_full_us: f64,
}

struct Reader {
    id: RequestId,
    object: usize,
    start_us: u64,
    allowance: f64,
    taken: u64,
    first_us: Option<u64>,
    end_us: Option<u64>,
}

struct Played {
    gets: Vec<Got>,
    most: usize,
    body: u64,
    span_us: f64,
    ahead: u64,
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

fn disk(name: &str) -> Terms {
    let fitted = Terms::fitted();
    match name {
        "E" => fitted,
        "R" => Terms {
            skip: 65_536.0,
            ..fitted
        },
        "N" => Terms {
            strict: true,
            ..fitted
        },
        "F" | "G" => Terms {
            linger_us: if name == "F" { 100.0 } else { 25.0 },
            skip: 65_536.0,
            segments: 1,
            ..fitted
        },
        other => panic!("no disk {other}"),
    }
}

fn feed<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    reader: &mut Reader,
    pace: u64,
    body: u64,
    now_us: u64,
) {
    if reader.end_us.is_some() {
        return;
    }
    let fragment_len = f64::from(FRAGMENT_LEN);
    reader.allowance += pace as f64 * STEP_US as f64 / 1e6;
    while pace == 0 || reader.allowance >= fragment_len {
        let Some(fragment) = client.take(reader.id) else {
            reader.allowance = reader.allowance.min(fragment_len);
            break;
        };
        let len = fragment.bytes().len() as u64;
        reader.allowance -= len as f64;
        reader.taken += len;
        reader.first_us.get_or_insert(now_us);
    }
    let outcome = client.outcome(reader.id);
    assert!(
        outcome.is_none_or(|outcome| outcome == Outcome::Complete),
        "{outcome:?}"
    );
    if reader.taken == body && outcome.is_some() {
        reader.end_us = Some(now_us);
        assert!(client.retire(reader.id), "a complete get retires");
    }
}

fn shuffled(count: usize, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut rng = SplitMix64::new(seed);
    for at in (1..count).rev() {
        order.swap(at, (rng.next_u64() % (at as u64 + 1)) as usize);
    }
    order
}

fn mean(gets: &[Got], of: impl Fn(&Got) -> f64) -> f64 {
    gets.iter().map(of).sum::<f64>() / gets.len() as f64
}

const WAIT_US: u64 = 600_000_000;
const GAP_STEPS: u64 = 400;
const LIMIT: u64 = 1 << 26;

fn play(form: Form) -> Played {
    let played = std::thread::spawn(move || play_here(form));
    played.join().expect("a play")
}

fn play_here(form: Form) -> Played {
    let slots = match form.gap_us {
        0 => (form.group as u32).max(2),
        _ => setting("OUTSIDE_PACED_SLOTS", 64),
    };
    let request_slots = slots.max(4);
    let read_ops = request_slots.max(8);
    let read_commands = read_ops * (1 + u32::from(form.read_ahead));
    GRANT_ROUND.set(form.round);
    let storage = sequence_storage_serving(
        EXTENTS as usize,
        form.objects,
        form.read_ahead,
        read_ops,
        read_commands,
    );
    let held = BUFFERS_PER_READ + u32::from(form.read_ahead);
    let buffers = arena_sized(request_slots * held, SPAN);
    let units = 256 * u64::from(EXTENTS) * form.objects as u64;
    let media = (units * 4096 + (16 << 20)).next_multiple_of(1 << 20);
    let depth = (read_commands + 8) as u16;
    let mut device = device_shaped(&storage, &buffers, depth, SPAN, media);
    let mut body = 0;
    for object in 0..form.objects {
        let name = key(object as u8 + 1);
        body = publish_sequence(&storage, &mut device, &name, EXTENTS, 0, None).len() as u64;
        let serviced = storage.service_fills(ShardIndex(0), 2, &mut WorkBudget::new(1 << 12));
        serviced.expect("a fill service");
    }
    let config = OwnerConfig {
        caps: Caps {
            slots,
            window: form.window,
        },
        serve: ServeConfig {
            slots,
            burst: 4096,
            attempts: 10_000,
            max_wait_us: WAIT_US,
            ..OWNER.serve
        },
        request_slots,
        peer_requests: request_slots,
        ..OWNER
    };
    let receive = test_pool(64, 8).unwrap();
    let boxes = form.window * slots;
    let client_pool = test_pool(boxes + 64, 8).unwrap();
    let releases = Releases::new(slots, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(8192, 8384, 31, [Faults::default(); 2]);
    let transport = Mux::new(vec![owner_end]);
    let (mut owner, control) = start_on(config, &storage, device, &receive, transport);
    let mut settings = client_config(0);
    settings.caps = config.caps;
    settings.fetch = FetchConfig {
        window: form.window,
        boxes,
        attempts: 10_000,
        ..settings.fetch
    };
    let mut client = configured_client(
        0,
        settings,
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        super::auth::os_entropy,
        super::client_tests::routes(),
    );
    let mut disk = Disk::new(&control, form.terms);
    let mut turn = 0u64;
    macro_rules! step {
        ($readers:expr, $pace:expr) => {{
            turn += 1;
            let now_us = turn * STEP_US;
            net.borrow_mut().advance(turn);
            let _ = client.poll(now_us);
            for reader in $readers.iter_mut() {
                feed(&mut client, reader, $pace, body, now_us);
            }
            disk.run_to(now_us as f64);
            control.advance_to(now_us.max(control.now()));
            control.tick(64);
            let _ = owner.poll(now_us);
            disk.absorb(now_us as f64);
            assert!(
                turn < LIMIT,
                "{} steps: {:?} {:?} {:?}",
                turn,
                client.state(),
                ($readers.iter())
                    .map(|reader| (reader.taken, client.outcome(reader.id)))
                    .collect::<Vec<_>>(),
                owner.volume_report()
            );
        }};
    }
    macro_rules! get {
        ($object:expr, $start:expr) => {{
            let now_us = turn * STEP_US;
            let name = key($object as u8 + 1);
            let got = client.get(name, 64, 1 << 23, now_us, WAIT_US).ok();
            got.map(|id| Reader {
                id,
                object: $object,
                start_us: $start,
                allowance: 0.0,
                taken: 0,
                first_us: None,
                end_us: None,
            })
        }};
    }
    let mut idle: [Reader; 0] = [];
    client.session(0);
    while client.state() != SessionState::Active {
        step!(idle, 0);
    }
    let mut hulls: Vec<(u64, u64)> = Vec::new();
    for object in 0..form.objects {
        let mut reader = [get!(object, turn * STEP_US).expect("a slot")];
        while reader[0].end_us.is_none() {
            step!(reader, 0);
        }
        let ranges = std::mem::take(&mut disk.ranges);
        assert_eq!(ranges.len(), EXTENTS as usize, "object {object}");
        let mut full: Vec<_> = ranges
            .iter()
            .filter(|range| range.1 - range.0 > 4096)
            .collect();
        full.sort_unstable();
        let joined = full.windows(2).all(|pair| pair[0].1 == pair[1].0);
        assert!(joined, "object {object} is read as one run: {full:?}");
        let start = ranges.iter().map(|range| range.0).min().expect("a read");
        let end = ranges.iter().map(|range| range.1).max().expect("a read");
        assert!(hulls.last().is_none_or(|last| last.1 <= start), "{hulls:?}");
        hulls.push((start, end));
    }
    disk.on = true;
    let ahead = owner.volume_report().reads_ahead;
    let mut gets = vec![Got::default(); form.objects];
    let order = shuffled(form.objects, setting("OUTSIDE_PACED_SEED", 1));
    for _ in 0..GAP_STEPS {
        step!(idle, 0);
    }
    let base_us = turn * STEP_US;
    let mut readers: Vec<Reader> = Vec::new();
    let mut at = 0;
    while at < order.len() || readers.iter().any(|reader| reader.end_us.is_none()) {
        let live = readers.iter().any(|reader| reader.end_us.is_none());
        if form.gap_us == 0 && !live {
            for _ in 0..GAP_STEPS {
                step!(idle, 0);
            }
            let end = (at + form.group).min(order.len());
            for &object in &order[at..end] {
                readers.push(get!(object, turn * STEP_US).expect("a slot"));
            }
            at = end;
        }
        while form.gap_us > 0 && at < order.len() {
            let due_us = base_us + at as u64 * form.gap_us;
            if due_us > turn * STEP_US {
                break;
            }
            let Some(reader) = get!(order[at], due_us) else {
                break;
            };
            readers.push(reader);
            at += 1;
        }
        step!(readers, form.pace);
    }
    let span_us = (turn * STEP_US - base_us) as f64;
    for reader in &readers {
        let got = &mut gets[reader.object];
        got.wait_us = (reader.end_us.expect("an end") - reader.start_us) as f64;
        got.first_us = (reader.first_us.expect("a fragment") - reader.start_us) as f64;
    }
    for _ in 0..GAP_STEPS {
        step!(idle, 0);
    }
    assert!(disk.sent.is_empty() && disk.serving.is_none(), "the disk");
    for served in &disk.served {
        let at = hulls.partition_point(|hull| hull.0 <= served.command.start) - 1;
        assert!(served.command.start < hulls[at].1, "{served:?}");
        let full = served.command.bytes > 4096;
        let got = &mut gets[at];
        got.commands += 1;
        got.positioned += u32::from(served.positioned);
        got.moves += u32::from(full && served.moved_us > MOVED_US);
        got.busy_us += served.busy_us;
        if full {
            got.busy_full_us += served.busy_us;
        }
    }
    GRANT_ROUND.set(0);
    Played {
        gets,
        most: disk.most,
        body,
        ahead: owner.volume_report().reads_ahead - ahead,
        span_us,
    }
}

fn form(disk_name: &str, read_ahead: u8, window: u32, mbit: u64, group: usize) -> Form {
    Form {
        terms: disk(disk_name),
        read_ahead,
        window,
        pace: mbit * 125_000,
        group,
        objects: setting("OUTSIDE_PACED_OBJECTS", 16),
        round: 0,
        gap_us: 0,
    }
}

fn line(name: &str, form: Form, mbit: u64) -> String {
    let played = play(form);
    let gets = &played.gets;
    let paced_us = match form.pace {
        0 => 0.0,
        pace => played.body as f64 * 1e6 / pace as f64,
    };
    let mut late: Vec<f64> = gets.iter().map(|got| got.wait_us - paced_us).collect();
    late.sort_by(f64::total_cmp);
    let busy: f64 = gets.iter().map(|got| got.busy_us).sum();
    format!(
        "PACED disk={name} ahead={} window={} mbit={mbit} group={} round={} gap_us={} gets={} body={} commands={:.2} positioned={:.2} moves={:.2} busy_ms={:.2} busy_full_ms={:.2} wait_ms={:.2} first_ms={:.2} late_ms={:.2} late_p90_ms={:.2} late_max_ms={:.2} arm={:.3} held={} read_ahead={}",
        form.read_ahead,
        form.window,
        form.group,
        form.round,
        form.gap_us,
        gets.len(),
        played.body,
        mean(gets, |got| f64::from(got.commands)),
        mean(gets, |got| f64::from(got.positioned)),
        mean(gets, |got| f64::from(got.moves)),
        mean(gets, |got| got.busy_us) / 1e3,
        mean(gets, |got| got.busy_full_us) / 1e3,
        mean(gets, |got| got.wait_us) / 1e3,
        mean(gets, |got| got.first_us) / 1e3,
        late.iter().sum::<f64>() / late.len() as f64 / 1e3,
        late[late.len() * 9 / 10] / 1e3,
        late[late.len() - 1] / 1e3,
        busy / played.span_us,
        played.most,
        played.ahead,
    )
}

/// Any valid Unicode value for `OUTSIDE_PROBE`, including the empty string, enables the probe. It prints one line per comma-separated `disk:ahead:window:mbit:group:round:gap_us` entry in `OUTSIDE_PACED_FORMS`.
#[test]
fn outside_probe_prints_gets_at_a_pace() {
    if std::env::var("OUTSIDE_PROBE").is_err() {
        return;
    }
    let forms: String = setting("OUTSIDE_PACED_FORMS", "E:1:64:0:1:0:0".to_string());
    for text in forms.split(',') {
        let parts: Vec<&str> = text.split(':').collect();
        let [name, ahead, window, mbit, group, round, gap_us] = parts[..] else {
            panic!("a form is disk:ahead:window:mbit:group:round:gap_us, not {text}");
        };
        let number = |part: &str| part.parse::<u64>().expect("a number");
        let (mbit, group) = (number(mbit), number(group) as usize);
        let mut form = form(
            name,
            number(ahead) as u8,
            number(window) as u32,
            mbit,
            group,
        );
        form.round = number(round) as u32;
        form.gap_us = number(gap_us);
        println!("{}", line(name, form, mbit));
    }
}

/// For `objects = 8` and `group = 2`, `pairs` returns two per-get means: `moves` first, then `busy_full_us` converted to milliseconds.
fn pairs(name: &str, read_ahead: u8, window: u32, mbit: u64, round: u32) -> (f64, f64) {
    let form = Form {
        objects: 8,
        round,
        ..form(name, read_ahead, window, mbit, 2)
    };
    let played = play(form);
    let gets = &played.gets;
    let moves = mean(gets, |got| f64::from(got.moves));
    (moves, mean(gets, |got| got.busy_full_us) / 1e3)
}

/// At 25 Mbit/s, the four-fragment window produces at least three times the unpaced mean `busy_full_us`; the whole-object window keeps that mean within 1.25 times the unpaced value.
#[test]
fn a_paced_reader_breaks_a_run_that_a_window_of_the_object_keeps() {
    let (fast, fast_ms) = pairs("E", 1, 4, 0, 0);
    let (paced, paced_ms) = pairs("E", 1, 4, 25, 0);
    let (whole, whole_ms) = pairs("E", 1, 600, 25, 0);
    assert!(fast < 3.0, "at no pace the arm waits {fast} times a get");
    assert!(paced >= 12.0, "at a pace the arm waits {paced} times a get");
    assert!(whole < 3.0, "behind a window of the object {whole} times");
    assert!(paced_ms >= 3.0 * fast_ms, "{paced_ms} ms against {fast_ms}");
    assert!(
        whole_ms <= 1.25 * fast_ms,
        "{whole_ms} ms against {fast_ms}"
    );
}

/// At 25 Mbit/s behind a four-fragment window, `GRANT_ROUND = 8` brings the mean `busy_full_us` to at most 0.6 times its value with `GRANT_ROUND = 0`.
#[test]
fn a_grant_round_reads_a_paced_get_in_runs() {
    let (single, single_ms) = pairs("E", 7, 4, 25, 0);
    let (rounds, rounds_ms) = pairs("E", 7, 4, 25, 8);
    assert!(
        single >= 8.0,
        "a command a freed buffer waits {single} times"
    );
    assert!(rounds <= 5.0, "a round of eight waits {rounds} times");
    assert!(
        rounds_ms <= 0.6 * single_ms,
        "{rounds_ms} ms against {single_ms}"
    );
}

#[test]
fn a_disk_that_waits_for_a_follower_keeps_unpaced_runs_with_nothing_ahead_and_no_paced_ones() {
    let (left, _) = pairs("E", 0, 4, 0, 0);
    let (kept, kept_ms) = pairs("F", 0, 4, 0, 0);
    assert!(left > 16.0 && kept < 3.0, "{left} {kept}");
    assert!(kept_ms < 30.0, "{kept_ms}");
    let (short, _) = pairs("G", 0, 4, 0, 0);
    assert!(short > 16.0, "{short}");
    let (paced, paced_ms) = pairs("F", 1, 4, 25, 0);
    let (_, as_was_ms) = pairs("E", 1, 4, 25, 0);
    assert!(paced > 14.0, "{paced}");
    assert!((paced_ms / as_was_ms - 1.0).abs() < 0.05, "{paced_ms}");
}
