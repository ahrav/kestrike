use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use serde_json::Value;

use super::*;
use crate::storage::device::spdk::hardware_tests::pair::seam::{self, Seam};
use crate::storage::device::spdk::hardware_tests::siblings::acts::Kind;
use crate::storage::device::spdk::hardware_tests::siblings::director::{
    Act, Director, Do, Lever, Shown, boot,
};
use crate::storage::device::spdk::hardware_tests::siblings::evidence::{
    Got, Resume, Stated, Tenure, act_line, kill_line, resume, start_line,
};
use crate::storage::device::spdk::hardware_tests::siblings::verdict::{Open, judged};

const STEP_US: u64 = 50_000;
const BACKOFF_US: u64 = 1_000_000;
const RECORDS: usize = 6;
const TOKENS: usize = 8;
const PACE: u64 = 1_000_000 / STEP_US;
const STEPS_MOST: usize = 40_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Right,
    OneWord,
    ServesOn,
    Cold,
    Misplaced,
    NoAnew,
    StartsBehindItsKill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    None,
    Known(u64),
    Either(u64, u64),
}

fn body(range: usize, unit: usize, version: u64) -> [u8; PAGE] {
    if version == 0 {
        return [0; PAGE];
    }
    let seed = (range as u64 + 1) * 1_000_003 + unit as u64 * 1_009 + version * 7;
    let mixed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    std::array::from_fn(|at| (mixed.rotate_left((at % 61) as u32) as u8) ^ at as u8)
}

type Planted = SpdkDisk<'static, Seam<Scripted>, Lent>;

struct Out {
    unit: usize,
    wrote: Option<u64>,
    intended_us: u64,
}

struct Incarnation {
    disk: Planted,
    base: NonNull<u8>,
    out: [Option<Out>; TOKENS],
    opening: Vec<usize>,
    turns: u64,
    stopping: bool,
}

impl Incarnation {
    fn page(&mut self, token: usize) -> &mut [u8] {
        // SAFETY: the range's arena holds `TOKENS` pages at `base` until the tenure's proof is returned, and this
        // thread alone reads and writes them outside a native call.
        unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr().add(token * PAGE), PAGE) }
    }

    fn submit(&mut self, write: bool, token: usize, unit: usize) -> Result<(), RefusalReason> {
        let page = NonNull::from(self.page(token)).cast();
        let memory = DmaRange::new(page, token * PAGE, PAGE as u32);
        let device = DeviceRange::new((unit * PAGE) as u64, PAGE as u32).unwrap();
        let token = CommandToken::from_raw(token as u64);
        // SAFETY: the page stays the command's until its terminal or the proven stop.
        let taken = unsafe {
            match write {
                true => self.disk.submit_write(token, device, memory),
                false => self.disk.submit_read(token, device, memory),
            }
        };
        taken.map_err(|refusal| refusal.reason)
    }

    fn pick(&mut self) -> Vec<(usize, u16)> {
        let mut out: Vec<Completion> = Vec::with_capacity(TOKENS);
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut out, TOKENS));
        let raw = |completion: &Completion| match completion.status {
            crate::storage::DeviceStatus::Nvme(raw) => raw,
            other => panic!("the driver reports NVMe status words: {other:?}"),
        };
        out.iter()
            .map(|done| (done.token.raw() as usize, raw(done)))
            .collect()
    }

    fn busy(&self, unit: usize) -> bool {
        self.out.iter().flatten().any(|out| out.unit == unit)
    }
}

struct Past {
    number: u64,
    open: Open,
    records: u64,
    window_end_us: Option<u64>,
    since_us: Option<u64>,
    gets: Vec<Got>,
}

impl Past {
    fn tenure(&self, gets: usize) -> Tenure<'_> {
        Tenure {
            number: self.number,
            open: self.open,
            records: self.records,
            window_end_us: self.window_end_us,
            gets: &self.gets[..gets.min(self.gets.len())],
        }
    }
}

#[derive(Default)]
struct Range {
    now: Option<Incarnation>,
    registration: Option<&'static mut ArenaRegistration<'static>>,
    arena: Option<Box<[u8]>>,
    unwound: bool,
    pasts: Vec<Past>,
    ended_us: Option<u64>,
    stop: AtomicBool,
    lever: Lever,
    left: Option<u64>,
    served_on: u32,
}

struct Stand {
    form: Form,
    drive: Lender,
    ranges: [Range; 2],
    ledger: [[Kept; RECORDS]; 2],
    now_us: u64,
    halting: bool,
}

fn seated(
    drive: &mut Lender,
    range: usize,
) -> (Planted, Box<[u8]>, &'static mut ArenaRegistration<'static>) {
    let seat = drive.lend(range).unwrap();
    let Seat {
        holder,
        ctrlr,
        ns,
        pci,
        pairs,
        slots,
        limits,
        slice,
        facts,
        acceptance,
        device,
        entry,
        reservation,
        head,
        _native: _,
    } = seat;
    let seat = Seat::<Seam<Scripted>> {
        holder,
        ctrlr,
        ns,
        pci,
        pairs,
        slots,
        limits,
        slice,
        facts,
        acceptance,
        device,
        entry,
        reservation,
        head,
        _native: std::marker::PhantomData,
    };
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = Box::leak(Box::new(registration_tests::new_arena()));
    let registration = Box::leak(Box::new(registration_tests::ready(env, arena)));
    let binding = Binding {
        instance: "i-0123456789abcdef0".to_owned(),
        volume: NAMES[range].to_owned(),
        attachment: "attachment".to_owned(),
    };
    let key = Key::decode((1 << 32) | 1).unwrap();
    let record = LocalRecord::fresh(binding, key, || Some([7; 16])).unwrap();
    let mut disk = Planted::seated(seat, registration, record);
    let facts = disk.facts.clone();
    disk.set_facts_as(DeviceKind::Nvme, facts);
    let mut pages = vec![0u8; TOKENS * PAGE].into_boxed_slice();
    let base = pages.as_mut_ptr().addr();
    disk.registered = Some((base, usize::MAX - base));
    disk.medium_withheld = false;
    (disk, pages, registration)
}

impl Stand {
    fn new(form: Form, case: &str, kept: &Kept2, now_us: u64) -> Self {
        let drive = lender(case);
        SCRIPT.with_borrow_mut(|script| {
            script.medium = true;
            script.media = kept.media.clone();
        });
        seam::open_wide();
        Self {
            form,
            drive,
            ranges: Default::default(),
            ledger: kept.ledger,
            now_us,
            halting: false,
        }
    }

    fn start(&mut self, at: usize) {
        let (disk, mut arena, registration) = seated(&mut self.drive, at);
        let number = self.ranges[at].lever.began();
        let held = |kept: &&Kept| **kept != Kept::None;
        let mut records = self.ledger[at].iter().filter(held).count();
        let mut open = match records {
            0 => Open::First,
            _ => Open::Warm,
        };
        if self.form == Form::Cold && records > 0 {
            self.ledger[at] = [Kept::None; RECORDS];
            (open, records) = (Open::Cold, 0);
        }
        let known = |unit: &usize| self.ledger[at][*unit] != Kept::None;
        let range = &mut self.ranges[at];
        range.now = Some(Incarnation {
            disk,
            base: NonNull::new(arena.as_mut_ptr()).unwrap(),
            out: Default::default(),
            opening: (0..RECORDS).filter(known).collect(),
            turns: 0,
            stopping: false,
        });
        (range.registration, range.arena) = (Some(registration), Some(arena));
        range.pasts.push(Past {
            number,
            open,
            records: records as u64,
            window_end_us: None,
            since_us: None,
            gets: Vec::new(),
        });
    }
}

struct Kept2 {
    ledger: [[Kept; RECORDS]; 2],
    media: BTreeMap<u64, Vec<u8>>,
}

impl Stand {
    fn holds(&mut self, at: usize, unit: usize, page: &[u8]) -> bool {
        let read = |version: u64| page == body(at, unit, version);
        let settled = match self.ledger[at][unit] {
            Kept::None => None,
            Kept::Known(version) => read(version).then_some(version),
            Kept::Either(old, new) => [new, old].into_iter().find(|version| read(*version)),
        };
        match settled {
            Some(0) => self.ledger[at][unit] = Kept::None,
            Some(version) => self.ledger[at][unit] = Kept::Known(version),
            None => {}
        }
        settled.is_some()
    }

    fn offer(&mut self, at: usize, own: &mut Incarnation, write: Option<u64>, unit: usize) {
        let Some(token) = own.out.iter().position(Option::is_none) else {
            return;
        };
        let misplaced = self.form == Form::Misplaced
            && write.is_none()
            && self.ranges[at].pasts.len() > 1
            && own.turns.is_multiple_of(5);
        if let Some(version) = write {
            let old = match self.ledger[at][unit] {
                Kept::Known(old) => old,
                _ => 0,
            };
            own.page(token).copy_from_slice(&body(at, unit, version));
            self.ledger[at][unit] = Kept::Either(old, version);
        }
        own.out[token] = Some(Out {
            unit,
            wrote: write,
            intended_us: self.now_us,
        });
        let placed = match misplaced {
            true => (unit + 1) % RECORDS,
            false => unit,
        };
        let taken = own.submit(write.is_some(), token, placed);
        assert_eq!(taken, Ok(()), "owner {at}, unit {unit}, write {write:?}");
    }

    fn serve(&mut self, at: usize) {
        let now = self.now_us;
        let Some(mut own) = self.ranges[at].now.take() else {
            return;
        };
        let picked = match own.stopping {
            true => Vec::new(),
            false => own.pick(),
        };
        for (token, status) in picked {
            assert_eq!(
                status, 0,
                "a command of owner {at} ended with another status"
            );
            let out = own.out[token]
                .take()
                .expect("a completion names a command that is out");
            match out.wrote {
                Some(version) => self.ledger[at][out.unit] = Kept::Known(version),
                None => {
                    let page = own.page(token).to_vec();
                    let wrong = !self.holds(at, out.unit, &page);
                    let past = self.ranges[at].pasts.last_mut().unwrap();
                    if !wrong {
                        past.since_us.get_or_insert(now);
                        self.ranges[at].lever.serves(now);
                    }
                    past.gets.push(Got {
                        end_us: now,
                        latency_us: now - out.intended_us,
                        wrong,
                    });
                }
            }
        }
        let serves_on = self.form == Form::ServesOn;
        let range = &mut self.ranges[at];
        let lost = range.lever.lost();
        if (range.stop.load(Ordering::Acquire) || lost) && !own.stopping {
            let past = range.pasts.last_mut().unwrap();
            past.window_end_us.get_or_insert(now);
            range.served_on += 1;
            own.stopping = !(serves_on && lost && range.served_on <= 3);
            if own.stopping {
                range.lever.halted();
            }
        }
        if own.stopping {
            match own.disk.quiesce() {
                QuiesceStatus::Stopped => {
                    let proof = own
                        .disk
                        .stop_proof()
                        .expect("a stopped driver gives its proof");
                    let registration = range.registration.take().unwrap();
                    registration.device_stopped(proof).unwrap();
                    (range.arena, range.ended_us) = (None, Some(now));
                    range.stop.store(false, Ordering::Release);
                    range.lever.ended();
                    range.served_on = 0;
                }
                QuiesceStatus::Pending => range.now = Some(own),
                failed => panic!("the stop of owner {at} answered {failed:?}"),
            }
            return;
        }
        own.turns += 1;
        let free = |own: &Incarnation, unit: &usize| !own.busy(*unit);
        let from = own.turns as usize % RECORDS;
        let around = (0..RECORDS).map(|step| (from + step) % RECORDS);
        let read = match own.opening.pop() {
            Some(unit) => Some(unit),
            None => around
                .clone()
                .find(|unit| self.ledger[at][*unit] != Kept::None && free(&own, unit)),
        };
        if let Some(unit) = read {
            self.offer(at, &mut own, None, unit);
        }
        let unwritten = |unit: &usize| self.ledger[at][*unit] == Kept::None;
        let rewrite = own
            .turns
            .is_multiple_of(4)
            .then_some((own.turns / 4) as usize % RECORDS);
        let written = match (0..RECORDS).find(|unit| unwritten(unit) && free(&own, unit)) {
            Some(unit) => Some((unit, 1)),
            None => rewrite.and_then(|unit| match self.ledger[at][unit] {
                Kept::Known(version) if free(&own, &unit) => Some((unit, version + 1)),
                _ => None,
            }),
        };
        if let Some((unit, version)) = written {
            self.offer(at, &mut own, Some(version), unit);
        }
        self.ranges[at].now = Some(own);
    }

    fn turn(&mut self, at: usize) {
        let range = &mut self.ranges[at];
        range.left = range.lever.cut().or(range.left);
        if let Some(left) = range.left {
            seam::plant(left);
        }
        let ended = catch_unwind(AssertUnwindSafe(|| self.serve(at)));
        let left = seam::plant(0);
        let range = &mut self.ranges[at];
        match ended {
            Ok(()) => range.left = range.left.map(|_| left),
            Err(said) => {
                if said.downcast_ref::<String>().map(String::as_str) != Some(seam::PLANTED) {
                    resume_unwind(said);
                }
                let past = range.pasts.last_mut().unwrap();
                past.window_end_us.get_or_insert(self.now_us);
                (range.left, range.unwound) = (None, true);
                range.lever.ended();
            }
        }
    }
}

impl Stand {
    fn step(&mut self) {
        self.now_us += STEP_US;
        for at in 0..2 {
            self.turn(at);
        }
        let turned = self.drive.turn(self.now_us);
        assert_eq!(turned, Turn::Lending, "at {} us", self.now_us);
        for at in 0..2 {
            if self.ranges[at].unwound
                && let Some(proof) = self.drive.ended_proof(at)
            {
                let range = &mut self.ranges[at];
                let registration = range.registration.take().unwrap();
                registration.device_stopped(proof).unwrap();
                (range.arena, range.unwound) = (None, false);
                range.ended_us = Some(self.now_us);
            }
            let range = &self.ranges[at];
            let clean = range.now.is_none() && range.registration.is_none();
            let due = range
                .ended_us
                .is_none_or(|ended| self.now_us >= ended + BACKOFF_US);
            if clean && due && !self.halting {
                self.start(at);
            }
        }
    }

    fn shown(&self) -> [Shown; 2] {
        [0, 1].map(|at| self.ranges[at].lever.shown())
    }

    fn opened(&self) -> bool {
        let opened = |range: &Range| {
            let past = range.pasts.first()?;
            let read = past.gets.len() as u64 >= past.records;
            (read && (past.since_us.is_some() || past.records == 0)).then_some(())
        };
        self.ranges.iter().all(|range| opened(range).is_some())
    }

    fn act(&mut self, act: Act) {
        let both = self.form == Form::OneWord;
        match act.kind {
            Kind::Stop => {
                for at in 0..2 {
                    if at == act.owner || both {
                        self.ranges[at].lever.act(act, &self.ranges[at].stop);
                    }
                }
            }
            Kind::End | Kind::Loss => {
                let range = &self.ranges[act.owner];
                range.lever.act(act, &range.stop);
            }
        }
    }

    fn line(&self, of: (&str, u64), (act, at_us): (Act, u64), tenure: u64, again: bool) -> Value {
        let pasts = &self.ranges[act.owner].pasts;
        let numbered = |number: u64| pasts.iter().find(|past| past.number == number);
        let stopped = numbered(tenure).expect("the acted tenure began in this process");
        let next = numbered(tenure + 1).filter(|_| again);
        let beside = 1 - act.owner;
        let served = self.ranges[beside].pasts.iter();
        let served: Vec<Got> = served.flat_map(|past| past.gets.iter().copied()).collect();
        let next = next.map(|past| past.tenure(usize::MAX));
        act_line(
            of,
            (act, at_us),
            &stopped.tenure(usize::MAX),
            (beside, &served),
            next.as_ref(),
        )
    }

    fn ended_by_plan(&mut self) {
        self.halting = true;
        for range in &mut self.ranges {
            range.stop.store(true, Ordering::Release);
        }
        let idle = |range: &Range| range.now.is_none() && range.registration.is_none();
        for _ in 0..64 {
            if self.ranges.iter().all(idle) {
                break;
            }
            self.step();
        }
        assert!(self.ranges.iter().all(idle), "each owner ended by plan");
        self.drive.close(self.now_us);
        let stopped = (1..16).any(|turn| self.drive.turn(self.now_us + turn) == Turn::Stopped);
        assert!(stopped, "the closed drive proves its controller's disable");
    }

    fn kept(&self) -> Kept2 {
        Kept2 {
            ledger: self.ledger,
            media: SCRIPT.with_borrow(|script| script.media.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Anew,
    Killed,
    Over,
    Reopened,
}

struct Run {
    form: Form,
    lines: Vec<Value>,
    kept: Kept2,
    now_us: u64,
}

fn text(lines: &[Value]) -> Vec<u8> {
    let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
    lines.concat().into_bytes()
}

fn first(range: &Range) -> Tenure<'_> {
    let past = &range.pasts[0];
    past.tenure(past.records as usize)
}

fn stated(id: &str, process: u64) -> Stated {
    Stated {
        run: "scripted".to_owned(),
        boot: id.to_owned(),
        process,
        commit: "0000000000000000000000000000000000000000".to_owned(),
        binary_sha256: "scripted".to_owned(),
        serial: "scripted".to_owned(),
        by_unit: true,
        pace: PACE,
        of_rate: 2 * PACE,
        pages_total: 16,
        pages_free: 10,
        an_end_keeps: 2,
    }
}

impl Run {
    fn process(&mut self, id: &str, process: u64, acts: Option<usize>) -> How {
        let case = format!("acts-{:?}-{process}", self.form);
        let mut stand = Stand::new(self.form, &case, &self.kept, self.now_us);
        let stated = stated(id, process);
        let order = || boot(2, stated.carried()).unwrap();
        let mut director = acts.map(|acts| Director::resumed(order(), acts).unwrap());
        let (mut done, mut started) = (acts.unwrap_or(0), false);
        let mut how = None;
        for _ in 0..STEPS_MOST {
            stand.step();
            if !started {
                if stand.opened() {
                    let opened: Vec<Tenure<'_>> = stand.ranges.iter().map(first).collect();
                    self.lines.push(start_line(&stated, &opened));
                    started = true;
                }
                continue;
            }
            let Some(playing) = director.as_mut() else {
                how = Some(How::Reopened);
                break;
            };
            match playing.step(stand.now_us, &stand.shown()) {
                None => {}
                Some(Do::Act(act)) => stand.act(act),
                Some(Do::Line {
                    act,
                    at_us,
                    tenure,
                    again,
                }) => {
                    let line = stand.line((id, process), (act, at_us), tenure, again);
                    self.lines.push(line);
                    done += 1;
                    if !again {
                        how = Some(How::Over);
                        break;
                    }
                }
                Some(Do::Anew) if self.form == Form::NoAnew => {
                    *playing = Director::resumed(order(), done).unwrap();
                }
                Some(Do::Anew) => {
                    stand.ended_by_plan();
                    how = Some(How::Anew);
                    break;
                }
                Some(Do::Kill) => {
                    self.lines.push(kill_line((id, process), stand.now_us));
                    how = Some(How::Killed);
                    break;
                }
            }
        }
        (self.kept, self.now_us) = (stand.kept(), stand.now_us);
        how.expect("the process ended in its steps")
    }
}

fn played(form: Form) -> Vec<Value> {
    let kept = Kept2 {
        ledger: [[Kept::None; RECORDS]; 2],
        media: BTreeMap::new(),
    };
    let mut run = Run {
        form,
        lines: Vec::new(),
        kept,
        now_us: 0,
    };
    let mut at = 1;
    for _ in 0..16 {
        let id = format!("boot-{at}");
        let (process, acts) = match resume(&text(&run.lines), &id).unwrap() {
            Resume::Play { process, acts } => (process, Some(acts)),
            Resume::Over { process } => (process, None),
            Resume::Killed => panic!("a process starts behind its boot's kill"),
        };
        match run.process(&id, process, acts) {
            How::Anew => {}
            How::Killed => {
                let behind = resume(&text(&run.lines), &id);
                assert_eq!(
                    behind,
                    Ok(Resume::Killed),
                    "the kill is its boot's last act"
                );
                if form == Form::StartsBehindItsKill {
                    run.process(&id, process + 1, None);
                    return run.lines;
                }
                at += 1;
            }
            How::Over | How::Reopened => return run.lines,
        }
    }
    panic!("the run ended in its processes")
}

fn passes(form: Form) {
    let lines = played(form);
    let judgement = judged(&text(&lines)).unwrap();
    let criteria = judgement["criteria"].as_array().unwrap();
    let short = |one: &&Value| one["verdict"] != "pass";
    let said = |one: &Value| format!("{}: {}: {}", one["criterion"], one["verdict"], one["why"]);
    let short: Vec<String> = criteria.iter().filter(short).map(said).collect();
    assert!(short.is_empty(), "{}", short.join("; "));
    assert_eq!(judgement["verdict"], "pass");
    assert_eq!(
        lines.len(),
        67,
        "two boots of two processes and the third boot's start"
    );
}

#[test]
fn two_boots_of_the_acts_on_two_ranges_of_one_scripted_drive_pass_the_judge() {
    passes(Form::Right);
}

#[test]
#[should_panic(expected = "under 0.9 of the pace")]
fn negative_control_one_stop_word_for_both_owners_leaves_the_serving_owner_s_span_short() {
    passes(Form::OneWord);
}

#[test]
#[should_panic(expected = "past its window's end")]
fn negative_control_an_owner_that_serves_on_behind_its_loss_has_a_hit_past_its_window_s_end() {
    passes(Form::ServesOn);
}

#[test]
#[should_panic(expected = "the next tenure opened Cold with 0 records")]
fn negative_control_a_next_tenure_that_opens_with_none_of_its_range_s_records_is_read() {
    passes(Form::Cold);
}

#[test]
#[should_panic(expected = "wrong bodies")]
fn negative_control_a_next_tenure_that_reads_at_a_neighbour_s_place_reads_wrong_bodies() {
    passes(Form::Misplaced);
}

#[test]
#[should_panic(expected = "ends of a thread, and its huge pages carry 5")]
fn negative_control_a_process_that_plays_every_end_holds_more_than_its_huge_pages_carry() {
    passes(Form::NoAnew);
}

#[test]
#[should_panic(expected = "follows a kill in its boot")]
fn negative_control_a_start_behind_its_boot_s_kill_is_read() {
    passes(Form::StartsBehindItsKill);
}
