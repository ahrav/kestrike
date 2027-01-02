//! Receipt writer stages preserve the first offered failure in Ended.

use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::time::{Duration, Instant};

use super::*;
use crate::storage::Operation;
use crate::storage::owner_fixture::{Device, SimControl, TestPlatform, arena_on, heap_storage_on};

const DEADLINE: Duration = Duration::from_secs(10);
const REQUIRED_PRIORS: [&str; 17] = [
    "none",
    "bytes",
    "cancelled",
    "stalled",
    "missing",
    "read",
    "refused",
    "begin",
    "fill",
    "lookup",
    "invalidate",
    "credits",
    "untracked",
    "inconclusive",
    "maintenance",
    "interrupted",
    "receipt",
];
const REQUIRED_STAGES: [&str; 4] = ["checkpoint", "final", "flush", "success"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Checkpoint,
    Final,
    Flush,
}
#[derive(Debug)]
struct Attempt {
    stage: Stage,
    requested: Vec<u8>,
    result: Result<usize, io::ErrorKind>,
}
struct Writer {
    fault: Option<Stage>,
    stage: Stage,
    attempts: Vec<Attempt>,
    bytes: Vec<u8>,
    prefix: [bool; 2],
    interrupted: [bool; 2],
    failed: bool,
}
impl Writer {
    fn new(fault: Option<Stage>) -> Self {
        Self {
            fault,
            stage: Stage::Checkpoint,
            attempts: vec![],
            bytes: vec![],
            prefix: [false; 2],
            interrupted: [false; 2],
            failed: false,
        }
    }
}
impl Write for Writer {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        assert!(self.attempts.len() < 10000, "writer script exhausted");
        if buffer.starts_with(b"{\"envelope\"") {
            self.stage = if buffer.windows(11).any(|bytes| bytes == b"\"lifecycle\"") {
                Stage::Final
            } else {
                Stage::Checkpoint
            };
        }
        let at = usize::from(self.stage == Stage::Final);
        let result = if !self.prefix[at] {
            self.prefix[at] = true;
            Ok(buffer.len().min(17))
        } else if !self.interrupted[at] {
            self.interrupted[at] = true;
            Err(io::ErrorKind::Interrupted)
        } else if self.fault == Some(self.stage) && !self.failed {
            self.failed = true;
            Err(io::ErrorKind::BrokenPipe)
        } else {
            Ok(buffer.len())
        };
        self.attempts.push(Attempt {
            stage: self.stage,
            requested: buffer.to_vec(),
            result,
        });
        match result {
            Ok(count) => {
                self.bytes.extend_from_slice(&buffer[..count]);
                Ok(count)
            }
            Err(kind) => Err(io::Error::from(kind)),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        let result = if self.fault == Some(Stage::Flush) && self.stage == Stage::Final {
            self.failed = true;
            Err(io::ErrorKind::BrokenPipe)
        } else {
            Ok(0)
        };
        self.attempts.push(Attempt {
            stage: Stage::Flush,
            requested: vec![],
            result,
        });
        result.map(|_| ()).map_err(io::Error::from)
    }
}
fn receipt_failed(kind: io::ErrorKind) -> SoakFailure {
    let error = ReceiptError::of(&io::Error::from(kind));
    SoakFailure::Receipt {
        error,
        withdrawn: None,
    }
}
fn receipt_failed_with(code: i32) -> SoakFailure {
    let error = ReceiptError::of(&io::Error::from_raw_os_error(code));
    SoakFailure::Receipt {
        error,
        withdrawn: None,
    }
}
fn prior(name: &str) -> Option<SoakFailure> {
    let op = ReadOp {
        slot: 7,
        generation: 19,
    };
    Some(match name {
        "none" => return None,
        "bytes" => SoakFailure::Bytes {
            key: 2,
            generation: 9,
        },
        "cancelled" => SoakFailure::Cancelled {
            run: 31,
            id: 37,
            op,
        },
        "stalled" => SoakFailure::Stalled {
            run: 31,
            id: 37,
            op,
            deadline: 41,
        },
        "missing" => SoakFailure::Missing {
            key: 2,
            generation: 9,
        },
        "read" => SoakFailure::Read {
            key: 2,
            status: ReadStatus::DeviceError,
        },
        "refused" => SoakFailure::Refused {
            key: 2,
            refusal: ReadRefusal::Lost,
        },
        "begin" => SoakFailure::Begin {
            key: 2,
            error: BeginError::Corrupt,
        },
        "fill" => SoakFailure::Fill {
            key: 2,
            cause: FillCause::Write,
        },
        "lookup" => SoakFailure::Lookup {
            key: 2,
            error: LookupError::ClockUnavailable,
        },
        "invalidate" => SoakFailure::Invalidate {
            key: 2,
            error: InvalidateError::Corrupt,
        },
        "credits" => SoakFailure::Credits {
            leases: 2,
            reported: Some(3),
        },
        "untracked" => SoakFailure::Untracked,
        "inconclusive" => SoakFailure::Inconclusive,
        "maintenance" => SoakFailure::Maintenance {
            contended: 1,
            clock_unavailable: true,
        },
        "interrupted" => SoakFailure::Interrupted,
        "receipt" => receipt_failed(io::ErrorKind::StorageFull),
        _ => panic!("unknown prior {name}"),
    })
}
fn exercise(stage: &str, first: &str) {
    let begun = Instant::now();
    let fault = match stage {
        "checkpoint" => Some(Stage::Checkpoint),
        "final" => Some(Stage::Final),
        "flush" => Some(Stage::Flush),
        "success" => None,
        _ => panic!("unknown {stage}"),
    };
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let config = SoakConfig {
        seed: 0x5eed,
        keys: NonZeroU8::new(4).unwrap(),
        body_cap: 100,
        capacity: 8,
        pressure: 2,
        cut_every: 8,
        patience: Duration::from_secs(1),
    };
    let mut soak = Soak::new(
        &storage,
        volume,
        storage.register().unwrap(),
        config,
        Writer::new(fault),
    );
    soak.device = Some(control);
    soak.step().unwrap();
    assert_eq!(
        soak.stepped, 1,
        "close checkpoint has a nonzero stepped window"
    );
    assert_eq!(soak.failure(), None, "workload setup completed");
    let first = prior(first);
    if let Some(first) = first {
        soak.fail(first);
        assert_eq!(soak.failure(), Some(first));
    }
    let ended = soak.close();
    let expected = first.or(fault.map(|_| receipt_failed(io::ErrorKind::BrokenPipe)));
    assert_eq!(
        ended.failure, expected,
        "Ended first-failure precedence oracle"
    );
    assert!(
        matches!(ended.closed, Closed::Drained(_)),
        "writer result preserves drained custody"
    );
    let writer = ended.receipt;
    assert_eq!(
        writer.failed,
        fault.is_some(),
        "intended writer stage reached"
    );
    let stages: Vec<_> = writer.attempts.iter().map(|call| call.stage).collect();
    assert_eq!(stages.first(), Some(&Stage::Checkpoint));
    assert!(stages.contains(&Stage::Final));
    let last = stages.iter().position(|&stage| stage == Stage::Final);
    let (cut, close) = stages.split_at(last.unwrap());
    let flushes = |of: &[Stage]| of.iter().filter(|&&stage| stage == Stage::Flush).count();
    assert_eq!(
        (flushes(cut), flushes(close)),
        (
            usize::from(fault != Some(Stage::Checkpoint)),
            usize::from(fault != Some(Stage::Final))
        ),
        "flush census: a failed line skips its flush; each line written whole is flushed once"
    );
    for stage in [Stage::Checkpoint, Stage::Final] {
        let calls: Vec<_> = writer
            .attempts
            .iter()
            .filter(|call| call.stage == stage)
            .collect();
        assert!(calls.len() >= 3);
        assert_eq!(calls[0].result, Ok(17), "partial write reached");
        assert_eq!(
            calls[1].result,
            Err(io::ErrorKind::Interrupted),
            "interrupted write reached"
        );
        assert_eq!(
            calls[1].requested,
            calls[0].requested[17..],
            "partial advances exact prefix"
        );
        assert_eq!(
            calls[2].requested, calls[1].requested,
            "Interrupted retries identical bytes"
        );
        let errors: Vec<_> = calls
            .iter()
            .filter(|call| call.result == Err(io::ErrorKind::BrokenPipe))
            .collect();
        assert_eq!(
            errors.len(),
            usize::from(fault == Some(stage)),
            "stage-tagged error census"
        );
    }
    let text = String::from_utf8(writer.bytes).unwrap();
    if matches!(fault, None | Some(Stage::Flush)) {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        assert_eq!(
            lines.len(),
            2,
            "write-fault-free close emits one checkpoint line then one final line: {text}"
        );
        for (line, lifecycle) in lines.iter().zip([false, true]) {
            assert!(
                line.starts_with("{\"envelope\"") && line.ends_with("}\n"),
                "complete receipt line: {line}"
            );
            assert_eq!(
                line.contains("\"lifecycle\""),
                lifecycle,
                "checkpoint precedes final: {line}"
            );
        }
    }
    if fault != Some(Stage::Final) {
        let final_line = text
            .lines()
            .find(|line| line.contains("\"lifecycle\""))
            .unwrap();
        let encoded = if fault == Some(Stage::Checkpoint) {
            first.or(Some(receipt_failed(io::ErrorKind::BrokenPipe)))
        } else {
            first
        };
        assert!(
            final_line.contains(&format!("\"failure\": \"{encoded:?}\"")),
            "final JSON is a pre-flush observation: {final_line}"
        );
    }
    assert!(begun.elapsed() < DEADLINE, "writer case missed deadline");
}
#[test]
fn checkpoint_writer_failure_selects_receipt() {
    exercise("checkpoint", "none");
}
#[test]
fn final_writer_failure_selects_receipt_and_skips_flush() {
    exercise("final", "none");
}
#[test]
fn flush_writer_failure_selects_receipt_in_returned_ended() {
    exercise("flush", "none");
}
#[test]
fn successful_partial_interrupted_writes_flush_once() {
    exercise("success", "none");
}
#[test]
fn checkpoint_writer_failure_preserves_every_prior_category() {
    for first in &REQUIRED_PRIORS[1..] {
        exercise("checkpoint", first);
    }
}
#[test]
fn final_writer_failure_preserves_every_prior_category() {
    for first in &REQUIRED_PRIORS[1..] {
        exercise("final", first);
    }
}
#[test]
fn flush_writer_failure_preserves_every_prior_category() {
    for first in &REQUIRED_PRIORS[1..] {
        exercise("flush", first);
    }
}
#[test]
fn successful_writer_preserves_every_prior_category() {
    for first in &REQUIRED_PRIORS[1..] {
        exercise("success", first);
    }
}
#[test]
fn every_frozen_writer_stage_and_prior_has_an_attempt_witness() {
    let mut witnessed = Vec::new();
    for stage in ["checkpoint", "final", "flush", "success"] {
        for first in [
            "none",
            "bytes",
            "cancelled",
            "stalled",
            "missing",
            "read",
            "refused",
            "begin",
            "fill",
            "lookup",
            "invalidate",
            "credits",
            "untracked",
            "inconclusive",
            "maintenance",
            "interrupted",
            "receipt",
        ] {
            exercise(stage, first);
            assert!(!witnessed.contains(&(stage, first)));
            witnessed.push((stage, first));
        }
    }
    assert_eq!(
        witnessed.len(),
        REQUIRED_STAGES.len() * REQUIRED_PRIORS.len()
    );
    for stage in REQUIRED_STAGES {
        for first in REQUIRED_PRIORS {
            assert!(witnessed.contains(&(stage, first)));
        }
    }
}

struct Slow {
    receipt: std::path::PathBuf,
    state: std::path::PathBuf,
}

impl Slow {
    fn new(name: &str) -> Self {
        let state = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), name, 0o700);
        let receipt = state.join("receipt");
        std::fs::write(&receipt, b"an earlier receipt").unwrap();
        Self { receipt, state }
    }

    fn opened(&self, mut stall: impl FnMut() + Send + 'static) -> Receipt {
        self.behind(move |attempt| {
            if attempt == output::Attempt::Part {
                stall();
            }
            Ok(())
        })
    }

    fn behind(
        &self,
        ahead: impl FnMut(output::Attempt) -> io::Result<()> + Send + 'static,
    ) -> Receipt {
        output::AHEAD.set(Some(Box::new(ahead)));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.receipt)
            .unwrap();
        Receipt::over(file, None, "{\"first\": true}\n".to_owned(), 6 * DEADLINE)
    }
}

type Slowed<'s, 'a> = Soak<'s, 'a, TestPlatform, crate::storage::owner_fixture::SimDisk, Receipt>;

fn slowed<T>(receipt: Receipt, patience: Duration, drive: impl FnOnce(Slowed<'_, '_>) -> T) -> T {
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let config = SoakConfig {
        seed: 0x5eed,
        keys: NonZeroU8::new(4).unwrap(),
        body_cap: 100,
        capacity: 8,
        pressure: 2,
        cut_every: 8,
        patience,
    };
    let mut soak = Soak::new(
        &storage,
        volume,
        storage.register().unwrap(),
        config,
        receipt,
    );
    soak.device = Some(control);
    let begun = Instant::now();
    while !soak.is_published(0) {
        assert!(
            begun.elapsed() < DEADLINE,
            "premise: a first fill publishes"
        );
        soak.fill(0).unwrap();
        soak.poll();
    }
    soak.fill(1).unwrap();
    soak.read(0).unwrap();
    assert_eq!(
        (soak.filling.is_some(), soak.reads.len(), soak.failure()),
        (true, 1, None),
        "premise: a fill and a read are at work"
    );
    drive(soak)
}

#[test]
fn a_receipt_that_stalls_past_a_fill_s_patience_ends_the_run_as_receipt_with_the_fill_and_the_read_done()
 {
    let slow = Slow::new("soak-receipt-stalled");
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let receipt = slow.opened(move || {
        let _ = gate.recv_timeout(6 * DEADLINE);
    });
    let begun = Instant::now();
    let (waited, cut, left, ended) = slowed(receipt, Duration::from_millis(500), |mut soak| {
        let begun = Instant::now();
        soak.checkpoint();
        let waited = begun.elapsed();
        let left = (soak.is_published(1), soak.reads.len(), soak.stalled);
        let cut = soak.failure();
        soak.stepped = 1;
        (waited, cut, left, soak.close().failure)
    });
    let ended_in = begun.elapsed();
    drop(release);
    std::fs::remove_dir_all(&slow.state).unwrap();
    let timed_out = receipt_failed(io::ErrorKind::TimedOut);
    assert_eq!(
        (cut, ended),
        (Some(timed_out), Some(timed_out)),
        "the soak gave the line up at its patience"
    );
    assert_eq!(
        left,
        (true, 0, 0),
        "(the fill published, reads at work, reads stalled) when the cut returned"
    );
    assert!(waited < DEADLINE, "{waited:?}");
    assert!(
        ended_in < 2 * DEADLINE,
        "the close waits for no line the cut gave up: {ended_in:?}"
    );
}

#[test]
fn a_receipt_whose_emptying_fails_for_good_keeps_the_earlier_run_s_bytes_and_the_run_exits_1_and_names_it()
 {
    let slow = Slow::new("soak-receipt-unemptied");
    let (tried, tries) = std::sync::mpsc::channel();
    let receipt = slow.behind(move |attempt| match attempt {
        output::Attempt::Kind => Ok(()),
        attempt => {
            let _ = tried.send(attempt);
            Err(io::Error::from_raw_os_error(libc::EIO))
        }
    });
    let (cut, ended) = slowed(receipt, DEADLINE, |mut soak| {
        soak.checkpoint();
        let cut = soak.failure();
        soak.stepped = 1;
        (cut, soak.close().failure)
    });
    let tries: Vec<_> = tries.iter().collect();
    let kept = std::fs::read(&slow.receipt).unwrap();
    std::fs::remove_dir_all(&slow.state).unwrap();
    let unemptied = receipt_failed_with(libc::EIO);
    assert_eq!(
        (cut, tries),
        (Some(unemptied), vec![output::Attempt::Emptying]),
        "the first cut fails, and neither it nor a later line tries again"
    );
    assert_eq!(kept, b"an earlier receipt");
    let shared = crate::failover::records::Reach::Shared;
    let refused = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        soak_status(
            Ok(ended.map(|failure| (failure, shared, None))),
            &slow.receipt
        ),
        (
            1,
            Some(format!(
                "kestrike-soak: Receipt {{ error: {refused}, withdrawn: None }}\n\
                 kestrike-soak: cause: a line of the receipt did not reach its file: {refused}\n\
                 kestrike-soak: remedy: the steps of RB-bind-volume, \"What the run leaves on the volume\", come first, \
                 ahead of a further run and ahead of giving the volume away. A further run starts only where they \
                 allow it: this run is no verdict on the volume: a line of its receipt is not confirmed, \
                 and the run ended at that line. Clear the cause the line above names: give the receipt's file \
                 system room, make the receipt writable, or give its pipe a reader that stays. Then, only where \
                 the steps of RB-bind-volume allow a further run, run again once \
                 this process has exited. Where the receipt is a file, give that run a receipt path of its own: a \
                 run at this path replaces what this run wrote, and it is refused while the file of this \
                 receipt's name with .partial behind it stands\n\
                 kestrike-soak: the receipt \"{}\" is not confirmed as this run's whole receipt. The lines this run \
                 wrote stand in the file of its name with .partial behind it where that file stands. A receipt \
                 that took its lines in place, or whose rename had begun, holds them itself",
                slow.receipt.as_os_str().as_bytes().escape_ascii()
            ))
        )
    );
}

#[test]
fn a_close_whose_cut_waits_on_a_slow_receipt_submits_and_publishes_no_fill() {
    let slow = Slow::new("soak-receipt-close");
    let receipt = slow.opened(|| std::thread::sleep(Duration::from_millis(300)));
    let writes = |control: &SimControl| control.accepted(Operation::Write);
    let (failure, ahead, behind) = slowed(receipt, DEADLINE, |mut soak| {
        soak.stepped = 1;
        let control = soak.device.clone().unwrap();
        let ahead = writes(&control);
        (soak.close().failure, ahead, writes(&control))
    });
    let written = std::fs::read_to_string(&slow.receipt).unwrap();
    std::fs::remove_dir_all(&slow.state).unwrap();
    let last = written.lines().last().unwrap();
    assert_eq!(failure, None, "{written}");
    assert_eq!(behind, ahead, "the close submits no write");
    assert!(last.contains("\"aborted_fill\": true"), "{written}");
}

#[test]
fn a_line_the_receipt_does_not_take_fails_the_run_though_its_flush_succeeds() {
    struct Refusing;
    impl Write for Refusing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::WouldBlock.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let storage = heap_storage_on(512 << 10, 64 << 10);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let Device { volume, control } = Device::new(&storage, &arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, SMOKE, Refusing);
    soak.device = Some(control);
    soak.checkpoint();
    assert_eq!(
        soak.failure(),
        Some(receipt_failed(io::ErrorKind::WouldBlock))
    );
}

#[test]
fn a_receipt_that_takes_each_line_late_but_in_time_fails_no_fill_and_no_read() {
    let slow = Slow::new("soak-receipt-late");
    let (stall, patience) = (Duration::from_millis(1200), Duration::from_secs(2));
    let receipt = slow.opened(move || std::thread::sleep(stall));
    let (waited, failure, published) = slowed(receipt, patience, |mut soak| {
        let begun = Instant::now();
        soak.checkpoint();
        soak.checkpoint();
        let waited = begun.elapsed();
        soak.poll();
        (waited, soak.failure(), soak.is_published(1))
    });
    let written = std::fs::read_to_string(&slow.receipt).unwrap();
    std::fs::remove_dir_all(&slow.state).unwrap();
    assert!(
        waited > patience,
        "premise: both cuts outlast the fill's patience: {waited:?}"
    );
    assert_eq!((failure, published), (None, true));
    assert_eq!(written.lines().count(), 3, "{written}");
}

#[test]
fn a_line_of_the_soak_at_its_widest_counters_fits_the_receipt_s_limit() {
    let widest = |failure| {
        let storage = heap_storage_on(512 << 10, 64 << 10);
        let arena = arena_on(TestPlatform::heap(4096), 16, 8);
        let Device { volume, control } = Device::new(&storage, &arena);
        let reader = storage.register().unwrap();
        let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
        soak.device = Some(control);
        soak.failure = failure;
        soak.settled = u32::MAX;
        soak.window = u64::MAX - 1;
        for count in [
            &mut soak.refused,
            &mut soak.cancelled,
            &mut soak.stalled,
            &mut soak.missing,
            &mut soak.fills_published,
            &mut soak.reads_compared,
        ] {
            *count = u64::MAX;
        }
        String::from_utf8(soak.close().receipt).unwrap()
    };
    let error = crate::storage::store::StoreError::AttemptsExhausted;
    let store = SoakFailure::Records {
        class: (&error).into(),
        error,
    };
    let of_the_record_basis = ", \"paused_turns\": , \"closed_reads\": , \"closures\": ".len() + 60;
    let ids = SMOKE.capacity * (20 + ", ".len());
    for failure in (REQUIRED_PRIORS.map(prior).into_iter()).chain([Some(store)]) {
        let text = widest(failure);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        assert_eq!(lines.len(), 2, "{text}");
        let widths = (lines[0].len() + ids, lines[1].len() + of_the_record_basis);
        assert!(
            widths.0 <= receipt::LINE_LIMIT / 2 && widths.1 <= receipt::LINE_LIMIT / 2,
            "{widths:?}: {text}"
        );
    }
}
