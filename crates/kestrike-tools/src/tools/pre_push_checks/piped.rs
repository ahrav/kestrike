use std::ffi::OsStr;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::bounded_start::nonblocking;
use crate::selector::{Line, READ_BYTES, parse_summaries};
use crate::stream::{SLICE, Unbuffered, writable};
use crate::text::{Text, strip_str};

use super::cancel::{self, Unwaited};
use super::clock::Clock;
use super::selected::{listed, plain};
use super::{Exit, STREAM_FAILED};

const NAMED_CASES: usize = 3;

/// `PASS` bounds the bytes one [`Piped::pass`] reads, so its caller reads the signal record
/// between passes.
const PASS: usize = 1 << 20;

/// Each read of the pipe takes at most `CHUNK` bytes.
const CHUNK: usize = 1 << 16;

const SENT_WAIT: Duration = Duration::from_secs(1);

const UNWRITTEN: &str = "its output was not written to standard output";

/// `Kept` holds the parts of a row's output with a line [`parse_summaries`] reads, up to `bound`
/// bytes. A line feed ends a part; `failed` processes any trailing bytes as the final part.
/// [`parse_summaries`] passes over every line of a dropped part, so the kept parts give the
/// summaries of the whole output.
pub(super) struct Kept {
    bound: usize,
    parts: Text,
    open_line: Vec<u8>,
    case_started: bool,
    refusal: Option<String>,
}

impl Kept {
    pub(super) fn new(bound: usize) -> Self {
        Self {
            bound,
            parts: Text::new(),
            open_line: Vec::new(),
            case_started: false,
            refusal: None,
        }
    }

    /// The kept parts and the open line count against `bound`.
    pub(super) fn take(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.refusal.is_some() {
                return;
            }
            let held = self.parts.as_bytes().len() + self.open_line.len();
            if held.saturating_add(part.len()) > self.bound {
                self.refuse(self.over());
                return;
            }
            self.open_line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.end_part();
            }
        }
    }

    fn over(&self) -> String {
        format!(
            "its output holds more than {} bytes of test lines or in one line, so no failed case \
             is named",
            self.bound
        )
    }

    fn refuse(&mut self, why: String) {
        (self.parts, self.open_line) = (Text::new(), Vec::new());
        self.refusal.get_or_insert(why);
    }

    fn end_part(&mut self) {
        let decoded: usize = self
            .open_line
            .utf8_chunks()
            .map(|chunk| chunk.valid().len() + 3 * chunk.invalid().len())
            .sum();
        if self.parts.as_bytes().len().saturating_add(decoded) > self.bound {
            self.refuse(self.over());
            return;
        }
        let part = Text::from_os(OsStr::from_bytes(&self.open_line));
        self.open_line.clear();
        let mut read = false;
        for line in part.line_ranges() {
            let line = std::str::from_utf8(&part.as_bytes()[line]).map(strip_str);
            match line.map(|line| Line::read(line, self.case_started)) {
                Ok(Line::Passed) => continue,
                Ok(Line::Start(_)) => self.case_started = true,
                Ok(Line::Header(_) | Line::Outcome(..) | Line::Summary) => {
                    self.case_started = false;
                }
                Ok(Line::Verdict(_) | Line::Marker) | Err(_) => {}
            }
            read = true;
        }
        if read {
            self.parts.push_text(&part);
        }
    }

    pub(super) fn failed(mut self) -> String {
        self.end_part();
        if let Some(why) = self.refusal {
            return why;
        }
        let summaries = match parse_summaries(&self.parts) {
            Ok(summaries) => summaries,
            Err(error) => return format!("its output is no libtest report: {error}"),
        };
        let mut names = summaries
            .iter()
            .flat_map(|(_, summary)| summary.failed_names());
        let named: Vec<String> = names
            .by_ref()
            .take(NAMED_CASES)
            .map(|name| plain(name))
            .collect();
        if !named.is_empty() {
            format!("failed: {}", listed(&named, names.count()))
        } else if summaries.iter().all(|(_, summary)| summary.lines() == 0) {
            "its output holds no test summary".to_owned()
        } else {
            "its output names no failed case".to_owned()
        }
    }
}

/// `Piped` reads a row's standard output. A dedicated forwarder thread writes the row's bytes to
/// the tool's standard output. [`Piped::pass`] queues up to `PASS / CHUNK` chunks for the forwarder.
pub(super) struct Piped {
    pipe: PipeReader,
    kept: Kept,
    held: Option<Vec<u8>>,
    sender: Option<SyncSender<Vec<u8>>>,
    forwarder: Option<JoinHandle<Result<(), Exit>>>,
    /// The remaining read budget in bytes after the first call to [`Piped::drained`].
    last: Option<usize>,
    unread: bool,
    sent: Result<(), Exit>,
}

impl Piped {
    /// The returned `PipeWriter` supplies the row's standard output.
    pub(super) fn new() -> io::Result<(Self, PipeWriter)> {
        Self::with(written)
    }

    fn with(
        mut write: impl FnMut(&[u8]) -> Result<(), Exit> + Send + 'static,
    ) -> io::Result<(Self, PipeWriter)> {
        let (pipe, writer) = io::pipe()?;
        nonblocking(pipe.as_fd())?;
        let (sender, chunks) = mpsc::sync_channel::<Vec<u8>>(PASS / CHUNK);
        let forwarder = thread::Builder::new()
            .spawn(move || chunks.into_iter().try_for_each(|chunk| write(&chunk)))?;
        let piped = Self {
            pipe,
            kept: Kept::new(usize::try_from(READ_BYTES).unwrap_or(usize::MAX)),
            held: None,
            sender: Some(sender),
            forwarder: Some(forwarder),
            last: None,
            unread: false,
            sent: Ok(()),
        };
        Ok((piped, writer))
    }

    pub(super) fn pass(&mut self) -> io::Result<()> {
        let mut buffer = [0; CHUNK];
        let mut left = self.last.unwrap_or(PASS);
        let mut open = self.sender.is_some();
        while open && left > 0 && self.handed() {
            let room = buffer.len().min(left);
            match self.pipe.read(&mut buffer[..room]) {
                Ok(0) => open = false,
                Ok(count) => {
                    left -= count;
                    self.kept.take(&buffer[..count]);
                    self.held = Some(buffer[..count].to_vec());
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => open = false,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    (self.unread, self.held, self.sender) = (true, None, None);
                    self.kept
                        .refuse(format!("its output was not read: {error}"));
                    return Err(error);
                }
            }
        }
        if let Some(last) = &mut self.last {
            *last = left;
            if self.handed() && (left == 0 || !open) {
                self.sender = None;
            }
        }
        Ok(())
    }

    fn handed(&mut self) -> bool {
        let sent = match (self.held.take(), &self.sender) {
            (Some(chunk), Some(sender)) => sender.try_send(chunk),
            _ => Ok(()),
        };
        match sent {
            Err(TrySendError::Full(chunk)) => self.held = Some(chunk),
            Err(TrySendError::Disconnected(_)) => self.kept.refuse(UNWRITTEN.to_owned()),
            Ok(()) => {}
        }
        self.held.is_none()
    }

    pub(super) fn drained(&mut self) -> bool {
        self.last.get_or_insert(PASS);
        let written = |forwarder: &JoinHandle<_>| forwarder.is_finished();
        self.sender.is_none() && self.forwarder.as_ref().is_none_or(written)
    }

    pub(super) fn close(&mut self, clock: &mut impl Clock) {
        while !self.drained() {
            let _ = self.pass();
            if clock.elapsed() >= SENT_WAIT {
                break;
            }
            clock.pause(Duration::from_millis(1));
        }
        (self.held, self.sender) = (None, None);
        self.sent = match self.forwarder.take() {
            Some(forwarder) if forwarder.is_finished() => {
                forwarder.join().unwrap_or(Err(STREAM_FAILED))
            }
            Some(_) => Err(STREAM_FAILED),
            None => self.sent,
        };
    }

    pub(super) fn judged(&self, waited: Result<bool, Unwaited>) -> Result<bool, Unwaited> {
        match waited {
            Ok(_) | Err(Unwaited::Failed(_)) if self.unread => Ok(false),
            waited => waited,
        }
    }

    pub(super) fn sent(&self) -> Result<(), Exit> {
        self.sent
    }

    pub(super) fn failed(self) -> String {
        self.kept.failed()
    }
}

fn written(bytes: &[u8]) -> Result<(), Exit> {
    let stdout = io::stdout();
    for slice in bytes.chunks(SLICE) {
        let wait = || writable(stdout.as_fd(), cancel::check);
        sliced(slice, wait, |rest| Unbuffered(stdout.as_fd()).write(rest))?;
    }
    Ok(())
}

fn sliced(
    mut slice: &[u8],
    mut wait: impl FnMut() -> Result<(), Exit>,
    mut write: impl FnMut(&[u8]) -> io::Result<usize>,
) -> Result<(), Exit> {
    while !slice.is_empty() {
        wait()?;
        match write(slice) {
            Ok(0) => return Err(STREAM_FAILED),
            Ok(count) => slice = &slice[count..],
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                thread::sleep(Duration::from_millis(1));
                cancel::check()?;
            }
            Err(_) => return Err(STREAM_FAILED),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::{Arc, Mutex};

    use super::super::cancel::tests::serial;
    use super::*;

    const BOUND: usize = 1 << 20;

    struct Stepped(Duration);

    impl Clock for Stepped {
        fn elapsed(&self) -> Duration {
            self.0
        }

        fn pause(&mut self, span: Duration) {
            self.0 += span;
        }
    }

    struct Released(Duration, Option<mpsc::Sender<()>>);

    impl Clock for Released {
        fn elapsed(&self) -> Duration {
            self.0
        }

        fn pause(&mut self, span: Duration) {
            self.1 = None;
            thread::sleep(span);
            self.0 += span;
        }
    }

    fn bounded<T: Send + 'static>(case: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let _ = done.send(case());
        });
        result.recv_timeout(Duration::from_secs(10)).ok()
    }

    fn feeder(writer: &PipeWriter) -> File {
        File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
            .expect("the pipe's writing end opens again")
    }

    fn fed(mut pipe: &File, from: usize, most: usize) -> usize {
        let mut count = 0;
        while count < most {
            let block: Vec<u8> = (from + count..from + most)
                .take(4096)
                .map(|at| (at % 251) as u8)
                .collect();
            match pipe.write(&block) {
                Ok(wrote) => count += wrote,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => panic!("the pipe is fed: {error}"),
            }
        }
        count
    }

    fn drained(piped: &mut Piped) -> bool {
        (0..10_000).any(|_| {
            thread::sleep(Duration::from_millis(1));
            piped.pass().is_ok() && piped.drained()
        })
    }

    #[test]
    fn a_pass_returns_where_a_failed_write_left_the_pipe_readable_with_no_byte() {
        let (mut piped, writer) =
            Piped::with(|_| Ok(())).expect("the pipe and the forwarder start");
        // SAFETY: the kernel copies no byte from the unmapped address 8 and fails the write.
        let wrote = unsafe { libc::write(writer.as_raw_fd(), 8 as *const libc::c_void, 10) };
        let fault = io::Error::last_os_error().raw_os_error();
        assert_eq!((wrote, fault), (-1, Some(libc::EFAULT)));
        let passed = bounded(move || {
            let passed = piped.pass().is_ok();
            (piped, passed)
        });
        let released = fed(&feeder(&writer), 0, 1);
        let (mut piped, passed) = passed.expect("a pass returns while the pipe holds no byte");
        assert!(passed, "the pipe reads as idle");
        assert_eq!(released, 1);
        drop(writer);
        assert!(
            drained(&mut piped),
            "the forwarder ends behind the last chunk"
        );
        piped.close(&mut Stepped(Duration::ZERO));
        assert_eq!(piped.sent(), Ok(()));
    }

    #[test]
    fn a_failed_read_while_the_output_drains_is_the_error_of_the_next_pass() {
        let (mut piped, writer) =
            Piped::with(|_| Ok(())).expect("the pipe and the forwarder start");
        assert_eq!(fed(&feeder(&writer), 0, 1), 1);
        piped.pass().expect("the pipe reads while the row runs");
        let directory = File::open("/").expect("the root directory opens");
        piped.pipe = PipeReader::from(OwnedFd::from(directory));
        assert!(!piped.drained(), "the output drains behind the row's end");
        let error = piped
            .pass()
            .expect_err("the pass behind the drain's start reads the pipe");
        assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
        assert!(matches!(piped.judged(Ok(true)), Ok(false)));
    }

    #[test]
    fn close_hands_on_the_chunk_in_hand_once_the_channel_takes_it() {
        let (release, waiting) = mpsc::channel::<()>();
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        let write = move |bytes: &[u8]| {
            let _ = waiting.recv();
            sink.lock()
                .expect("the case holds no lock")
                .extend_from_slice(bytes);
            Ok(())
        };
        let (mut piped, writer) = Piped::with(write).expect("the pipe and the forwarder start");
        let pipe = feeder(&writer);
        let mut count = 0;
        for _ in 0..64 {
            if piped.held.is_some() {
                break;
            }
            count += fed(&pipe, count, CHUNK);
            piped.pass().expect("the pipe reads");
        }
        assert!(
            piped.held.is_some(),
            "a chunk stays in hand behind the full channel"
        );
        let mut clock = Released(Duration::ZERO, Some(release));
        piped.close(&mut clock);
        assert_eq!(piped.sent(), Ok(()));
        assert!(clock.0 < SENT_WAIT, "{:?}", clock.0);
        let written = written.lock().expect("the case holds no lock");
        let expected: Vec<u8> = (0..count).map(|at| (at % 251) as u8).collect();
        assert!(*written == expected, "{} of {count} bytes", written.len());
    }

    #[test]
    fn a_write_that_would_block_is_made_again_from_its_unwritten_rest() {
        let _serial = serial();
        let mut answers = [
            Ok(2),
            Err(io::ErrorKind::WouldBlock),
            Ok(1),
            Err(io::ErrorKind::Interrupted),
            Ok(3),
        ]
        .into_iter();
        let mut taken = Vec::new();
        let mut waits = 0;
        let write = |rest: &[u8]| match answers.next().expect("the slice is written by then") {
            Ok(count) => {
                taken.extend_from_slice(&rest[..count]);
                Ok(count)
            }
            Err(kind) => Err(io::Error::from(kind)),
        };
        let wait = || {
            waits += 1;
            Ok(())
        };
        assert_eq!(sliced(b"abcdef", wait, write), Ok(()));
        assert_eq!(taken, b"abcdef");
        assert_eq!(waits, 5);
        let broken = |_: &[u8]| Err(io::Error::from(io::ErrorKind::BrokenPipe));
        assert_eq!(sliced(b"a", || Ok(()), broken), Err(STREAM_FAILED));
        assert_eq!(sliced(b"a", || Ok(()), |_| Ok(0)), Err(STREAM_FAILED));
        assert_eq!(sliced(b"a", || Err(143), |_| Ok(1)), Err(143));
    }

    #[test]
    fn a_pass_returns_while_a_write_waits_and_reads_no_further_than_the_channel_takes() {
        let (release, waiting) = mpsc::channel::<()>();
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        let write = move |bytes: &[u8]| {
            let _ = waiting.recv();
            sink.lock()
                .expect("the case holds no lock")
                .extend_from_slice(bytes);
            Ok(())
        };
        let (mut piped, writer) = Piped::with(write).expect("the pipe and the forwarder start");
        let pipe = feeder(&writer);
        // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no memory of the caller.
        let capacity = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
        let capacity = usize::try_from(capacity).expect("the pipe states its capacity");
        let filled = bounded(move || {
            let mut count = 0;
            loop {
                let wrote = fed(&pipe, count, usize::MAX - count);
                count += wrote;
                piped.pass().expect("the pipe reads");
                if wrote == 0 {
                    return (piped, pipe, count);
                }
            }
        });
        let waited = written.lock().expect("the case holds no lock").len();
        drop(release);
        let (mut piped, pipe, count) = filled.expect("a pass returns while the write waits");
        assert_eq!(waited, 0, "the write waits for the case");
        assert!(
            count >= 18 * capacity.min(CHUNK),
            "the case fills the channel: {count}"
        );
        assert!(
            count <= PASS + 2 * CHUNK + capacity,
            "a pass reads no further than the channel, a chunk in hand and one in the write: {count}"
        );
        drop((pipe, writer));
        assert!(
            drained(&mut piped),
            "the forwarder ends behind the last chunk"
        );
        piped.close(&mut Stepped(Duration::ZERO));
        assert_eq!(piped.sent(), Ok(()));
        let written = written.lock().expect("the case holds no lock");
        let expected: Vec<u8> = (0..count).map(|at| (at % 251) as u8).collect();
        assert!(*written == expected, "{} of {count} bytes", written.len());
    }

    #[test]
    fn a_failed_write_is_kept_and_the_pipe_is_read_on() {
        let calls = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&calls);
        let write = move |_: &[u8]| {
            *counted.lock().expect("the case holds no lock") += 1;
            Err(STREAM_FAILED)
        };
        let (mut piped, writer) = Piped::with(write).expect("the pipe and the forwarder start");
        let pipe = feeder(&writer);
        let mut count = 0;
        for _ in 0..20_000 {
            if count == 3 * PASS {
                break;
            }
            count += fed(&pipe, count, 3 * PASS - count);
            piped.pass().expect("the pipe reads");
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(count, 3 * PASS, "the passes read the pipe on");
        drop((pipe, writer));
        assert!(
            drained(&mut piped),
            "the forwarder ends behind the last chunk"
        );
        piped.close(&mut Stepped(Duration::ZERO));
        assert_eq!(piped.sent(), Err(STREAM_FAILED));
        assert_eq!(*calls.lock().expect("the case holds no lock"), 1);
        assert!(
            piped.kept.parts.as_bytes().is_empty() && piped.kept.open_line.is_empty(),
            "the parts are kept no further behind the failed write"
        );
        assert_eq!(piped.failed(), UNWRITTEN);
    }

    #[test]
    fn close_returns_at_its_bound_while_a_write_waits() {
        let (release, waiting) = mpsc::channel::<()>();
        let write = move |_: &[u8]| {
            let _ = waiting.recv();
            Ok(())
        };
        let (mut piped, writer) = Piped::with(write).expect("the pipe and the forwarder start");
        assert_eq!(fed(&feeder(&writer), 0, 1), 1);
        let closed = bounded(move || {
            let mut clock = Stepped(Duration::ZERO);
            piped.close(&mut clock);
            (piped.sent(), clock.0)
        });
        drop(release);
        assert_eq!(closed, Some((Err(STREAM_FAILED), SENT_WAIT)));
    }

    #[test]
    fn a_failed_read_of_the_pipe_refuses_the_row_with_its_reason() {
        let failed = || Err(Unwaited::Failed(io::Error::other("the wait's own failure")));
        let (mut piped, _writer) =
            Piped::with(|_| Ok(())).expect("the pipe and the forwarder start");
        assert!(matches!(piped.judged(failed()), Err(Unwaited::Failed(_))));
        let directory = File::open("/").expect("the root directory opens");
        piped.pipe = PipeReader::from(OwnedFd::from(directory));
        let error = piped.pass().expect_err("a directory gives no byte");
        assert_eq!(error.raw_os_error(), Some(libc::EISDIR));
        assert!(
            piped.pass().is_ok(),
            "a later pass reads the pipe no further"
        );
        assert!(
            drained(&mut piped),
            "the forwarder ends behind the failed read"
        );
        assert!(matches!(piped.judged(failed()), Ok(false)));
        assert!(matches!(piped.judged(Ok(true)), Ok(false)));
        let cancelled = piped.judged(Err(Unwaited::Cancelled(143)));
        assert!(matches!(cancelled, Err(Unwaited::Cancelled(143))));
        let unstopped = Unwaited::Unstopped(143, io::Error::other("the stop's own failure"));
        assert!(matches!(
            piped.judged(Err(unstopped)),
            Err(Unwaited::Unstopped(143, _))
        ));
        piped.close(&mut Stepped(Duration::ZERO));
        assert_eq!(piped.failed(), format!("its output was not read: {error}"));
    }

    fn kept(output: &[u8], bound: usize, step: usize) -> Kept {
        let mut kept = Kept::new(bound);
        for bytes in output.chunks(step) {
            kept.take(bytes);
        }
        kept
    }

    fn failed(output: &str) -> String {
        let whole = kept(output.as_bytes(), BOUND, output.len().max(1)).failed();
        let bytewise = kept(output.as_bytes(), BOUND, 1).failed();
        assert_eq!(whole, bytewise, "{output:?}");
        whole
    }

    const TWO: &str = "running 3 tests\ntest a ... FAILED\ntest b ... ok\ntest c ... FAILED\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";

    #[test]
    fn a_row_s_output_names_its_failed_cases_or_what_the_text_lacks() {
        assert_eq!(failed(TWO), "failed: a, c");
        let second = TWO.replace("test a", "test d").replace("test c", "test e");
        assert_eq!(
            failed(&format!("{TWO}\n{second}")),
            "failed: a, c, d and 1 more"
        );
        let slow = "\nrunning 4 tests\ntest a::quick ... ok\ntest a::slow has been running for over 60 seconds\n\
             test a::broken - should panic ... FAILED\ntest a::skipped ... ignored, needs a device\n\
             test a::slow ... ok\n\nfailures:\n\n---- a::broken stdout ----\nnote: test did not panic as expected\n\n\
             failures:\n    a::broken\n\ntest result: FAILED. 2 passed; 1 failed; 1 ignored; 0 measured; 3 filtered out; finished in 61.02s\n\n";
        assert_eq!(failed(slow), "failed: a::broken");
        assert_eq!(
            failed("test a ... FAILED"),
            "failed: a",
            "a name stands without a summary or a line feed"
        );
        assert_eq!(
            failed("running 1 test\n"),
            "its output holds no test summary"
        );
        assert_eq!(failed(""), "its output holds no test summary");
        let passed = "running 1 test\ntest b ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(failed(passed), "its output names no failed case");
        assert_eq!(
            failed("running 1 test\nKilled\n"),
            "its output is no libtest report: cancel or timeout marker: 'Killed'"
        );
        assert_eq!(failed("test a\u{7}b ... FAILED\n"), "failed: 'a\\x07b'");
    }

    #[test]
    fn the_kept_parts_give_the_summaries_of_the_whole_output() {
        let noise = "a line of a case's own output\n".repeat(64);
        let outputs = [
            format!("{noise}{TWO}{noise}"),
            format!("{noise}test a ... {noise}FAILED\n{noise}ok\ntest b ... {noise}ok\n"),
            format!(
                "{noise}     Running unittests src/lib.rs (target/debug/deps/tools-0a1b)\n{TWO}"
            ),
            format!(
                "progress\rtest a ... FAILED\r\n{noise}test b ... ok\u{2028}test c ... FAILED\n"
            ),
            format!("test a ... FAILED\n{noise}test result: FAILED. many failed\n{TWO}"),
            format!("{noise}test a ... FAILED\n{noise}Terminated\n{TWO}"),
        ];
        for output in &outputs {
            for step in [1, 7, output.len()] {
                let mut kept = kept(output.as_bytes(), BOUND, step);
                kept.end_part();
                assert!(kept.refusal.is_none(), "{output:?}");
                assert!(kept.parts.as_bytes().len() < output.len(), "{output:?}");
                assert_eq!(
                    parse_summaries(&kept.parts),
                    parse_summaries(&Text::from(output.as_str())),
                    "{step}: {output:?}"
                );
            }
        }
        let invalid = [b"test a ... FAILED\n\xff\n".as_slice(), TWO.as_bytes()].concat();
        let whole = parse_summaries(&Text::from_os(OsStr::from_bytes(&invalid)));
        assert!(whole.is_err(), "{whole:?}");
        let mut kept = kept(&invalid, BOUND, 5);
        kept.end_part();
        assert_eq!(parse_summaries(&kept.parts), whole);
    }

    #[test]
    fn a_kept_part_counts_against_the_bound_by_the_bytes_the_parts_hold() {
        let bound = 64;
        let line = |bytes: usize| [vec![0xff; bytes], vec![b'\n']].concat();
        let mut at = kept(&line(21), bound, 4096);
        at.end_part();
        assert!(at.refusal.is_none(), "{:?}", at.refusal);
        assert_eq!(
            at.parts.as_bytes().len(),
            bound,
            "a byte that is no UTF-8 is kept as three"
        );
        assert!(at.failed().starts_with("its output is no libtest report: "));
        let past = kept(&line(22), bound, 4096);
        assert!(past.parts.as_bytes().is_empty());
        assert_eq!(
            past.failed(),
            "its output holds more than 64 bytes of test lines or in one line, so no failed case \
             is named"
        );
        let second = kept(&[line(10), line(10)].concat(), bound, 4096);
        assert_eq!(second.parts.as_bytes().len(), 62);
        let third = kept(&[line(10), line(11)].concat(), bound, 4096);
        assert!(third.refusal.is_some(), "the second part passes the bound");
    }

    #[test]
    fn the_bound_counts_the_kept_parts_and_the_open_line() {
        let bound = 2 * TWO.len();
        let over = format!(
            "its output holds more than {bound} bytes of test lines or in one line, so no failed \
             case is named"
        );
        let noise = "a line of a case's own output\n".repeat(16 * bound / 30);
        assert!(noise.len() > 15 * bound);
        let named = kept(format!("{noise}{TWO}{noise}").as_bytes(), bound, 4096);
        assert_eq!(named.failed(), "failed: a, c");
        let twice = kept(TWO.repeat(2).as_bytes(), bound, 4096);
        assert_eq!(twice.failed(), "failed: a, c, a and 1 more");
        let thrice = kept(TWO.repeat(3).as_bytes(), bound, 4096);
        assert_eq!(thrice.failed(), over);
        let unended = "x".repeat(bound + 1);
        assert_eq!(kept(unended.as_bytes(), bound, 4096).failed(), over);
        let at = "x".repeat(bound);
        assert_eq!(
            kept(at.as_bytes(), bound, 4096).failed(),
            "its output holds no test summary"
        );
        for step in [1, 7] {
            let past = kept(unended.as_bytes(), bound, step);
            assert!(
                past.refusal.is_some() && past.open_line.is_empty(),
                "{step}: a line fed in several calls is refused while it is open"
            );
            assert_eq!(past.failed(), over, "{step}");
            assert_eq!(
                kept(at.as_bytes(), bound, step).failed(),
                "its output holds no test summary",
                "{step}"
            );
        }
    }
}
