//! The flush behind a run's last line. The driver hands the samples file its lines by a flush
//! behind the closing line of a run that closed, behind the failed line of a run that stopped at
//! one, and behind the last line of a run that stopped with neither: a writer that keeps every
//! byte until its flush holds the whole file behind each of those runs. A flush that fails ends
//! the run with the flush's error, in the place of the end it stood behind. A run that has a
//! writer of the load's progress makes its one wait for that writer behind the flush and ahead
//! of its return, whichever of the two ends it returns.

use std::io::{self, Write};

use super::support_tests::{Case, Change, ORIGIN_US, Rig};
use super::{Stop, driver};

/// A samples writer that keeps the bytes it takes and hands them to its file at a flush alone.
#[derive(Default)]
struct Kept {
    taken: Vec<u8>,
    file: Vec<u8>,
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.append(&mut self.taken);
        Ok(())
    }
}

/// A samples writer that takes every byte and whose flush fails.
#[derive(Default)]
struct Unflushed(Vec<u8>);

impl Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let kind = io::ErrorKind::StorageFull;
        Err(io::Error::new(kind, "the file takes no flush"))
    }
}

/// How a run ended, as one word: closed, or the variant of its stop.
fn end(ended: &Result<(), Stop>) -> &'static str {
    match ended {
        Ok(()) => "closed",
        Err(Stop::Failed { .. }) => "failed",
        Err(Stop::Client(_)) => "client",
        Err(Stop::Budget(_)) => "budget",
        Err(Stop::Asked(_)) => "asked",
        Err(Stop::Write(_)) => "write",
    }
}

/// The five ends the driver flushes behind, each as the rig that brings it about and the
/// saturation's row budget of its run: a run that closes; one that stops at a steady hit whose
/// last byte differs, with the failed line; one whose client reports an engine's admission
/// ahead of the run's start, which stops it on the client's interface with neither last line;
/// one whose saturation spends a budget of 256 requests, fewer than it would admit; and one
/// whose client names what asks the run to stop, from its third turn on.
fn ends(case: &Case) -> [(&'static str, Rig, u64); 5] {
    let hit = &case.steady[0];
    let differs = Rig::get(hit.key, 0, Change::Flip(hit.metadata + hit.body - 1));
    let early = Rig::put(case.load[0].key, 0, Change::Engine(ORIGIN_US - 1));
    let mut asking = Rig::default();
    asking.asks = Some(3);
    [
        ("closed", Rig::default(), u64::MAX),
        ("failed", differs, u64::MAX),
        ("client", early, u64::MAX),
        ("budget", Rig::default(), 256),
        ("asked", asking, u64::MAX),
    ]
}

/// The driver on `rig` with `budget` as its saturation's row budget, writing to `out`.
fn drive(case: &Case, rig: &mut Rig, budget: u64, out: impl Write) -> Result<(), Stop> {
    driver::drive_within(rig, &case.tape, false, None, out, budget)
}

/// A writer that hands its bytes on at a flush alone holds, behind each end of a run, the file
/// that a writer which keeps nothing back holds, and no byte it has not handed on. A driver
/// that left the flush out behind one of the five ends leaves that run's file short of its last
/// lines. The closing line and the failed line stand last in their files, and the three other
/// stops leave neither.
#[test]
fn each_end_of_a_run_hands_the_file_its_lines_by_a_flush_behind_the_last_one() {
    let case = Case::new();
    for ((what, mut rig, budget), (_, mut again, _)) in ends(&case).into_iter().zip(ends(&case)) {
        let mut whole = Vec::new();
        let ended = drive(&case, &mut rig, budget, &mut whole);
        assert_eq!(end(&ended), what, "{ended:?}");
        let text = String::from_utf8(whole).expect("the samples file is UTF-8");
        let last = text.lines().last().expect("the file holds a line");
        let lasts = ["{\"closed\":", "{\"failed\":"].map(|opening| last.starts_with(opening));
        assert_eq!(
            lasts,
            [what == "closed", what == "failed"],
            "{what}: {last}"
        );
        let mut kept = Kept::default();
        let flushed = drive(&case, &mut again, budget, &mut kept);
        assert_eq!(end(&flushed), what, "{flushed:?}");
        assert_eq!(String::from_utf8_lossy(&kept.file), text, "{what}");
        assert!(kept.taken.is_empty(), "{what}: bytes are kept back");
    }
}

/// A flush that fails ends the run with the flush's own error, whichever end it stood behind:
/// the run that closes otherwise and each of the four that stop. The writer holds every line
/// that run writes, so the stop names a file that holds its last line and may still be short.
/// A driver that dropped a flush's error returns the run's own end.
#[test]
fn a_flush_that_fails_ends_the_run_with_the_flush_s_error_whatever_end_it_stood_behind() {
    let case = Case::new();
    for ((what, mut rig, budget), (_, mut again, _)) in ends(&case).into_iter().zip(ends(&case)) {
        let mut whole = Vec::new();
        let ended = drive(&case, &mut rig, budget, &mut whole);
        assert_eq!(end(&ended), what, "{ended:?}");
        let mut unflushed = Unflushed::default();
        let ended = drive(&case, &mut again, budget, &mut unflushed);
        let Err(Stop::Write(error)) = ended else {
            panic!("{what}: the run gives {ended:?}");
        };
        let stated = (error.kind(), error.to_string());
        let flush = "the file takes no flush".to_owned();
        assert_eq!(stated, (io::ErrorKind::StorageFull, flush), "{what}");
        assert_eq!(unflushed.0, whole, "{what}");
    }
}

/// The flush and the wait behind a stop of a run whose writer of the load's progress lives. The
/// case starts its test executable again with a standard error that takes no byte, which the
/// library's cases do on Linux alone.
#[cfg(target_os = "linux")]
mod held {
    use std::collections::BTreeMap;
    use std::fs::OpenOptions;
    use std::io::{self, PipeReader, PipeWriter, Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::super::support_tests::{Case, File, WORKLOAD};
    use super::super::{Admission, Client, Decided, StandIn, Stop, driver};
    use super::{Kept, Unflushed};
    use crate::restart::{rerun, started_again};

    /// The count of ended fills that calls for the first line of a load's progress.
    const LINE: usize = 65_536;

    /// The fills that have ended where a run on [`Asking`] stops. A turn decides the three
    /// fills in flight, so the turn that decides fill 65,536 decides the two behind it.
    const ENDED: usize = 65_538;

    /// The timeout of the driver's one wait for the writer of the load's progress, which its
    /// file names `PROGRESS_END`.
    const WAIT: Duration = Duration::from_secs(1);

    /// The name [`Asking`] gives of what asks its run to stop.
    const ASKS: &str = "the case";

    /// The variable that names a start of this module's case to its child.
    const START: &str = "KESTRIKE_TOOLS_MEASURE_DRIVE_HELD_WRITER";

    /// The stand-in with a count of the decisions it has handed over. From the turn that takes
    /// that count to [`LINE`] on it names itself as what asks the run to stop, so the driver's
    /// first ask behind the hand-over of the load's first line of progress reads a stop.
    #[derive(Default)]
    struct Asking {
        inner: StandIn,
        decided: usize,
    }

    impl Client for Asking {
        fn get(&mut self, token: u64, key: u64) -> Admission {
            self.inner.get(token, key)
        }

        fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
            self.inner.put(token, key, metadata, body)
        }

        fn poll(&mut self, decided: &mut Vec<Decided>) {
            let ahead = decided.len();
            self.inner.poll(decided);
            self.decided += decided.len() - ahead;
        }

        fn members(&self) -> BTreeMap<String, u64> {
            self.inner.members()
        }

        fn now_us(&self) -> u64 {
            self.inner.now_us()
        }

        fn unix_us(&self) -> u64 {
            self.inner.unix_us()
        }

        fn asked_to_stop(&self) -> Option<&'static str> {
            (self.decided >= LINE).then_some(ASKS)
        }
    }

    /// A samples writer over `out` that keeps the instant of the last flush it was asked for.
    struct Stamped<W> {
        out: W,
        flushed: Option<Instant>,
    }

    impl<W: Write> Write for Stamped<W> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.out.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushed = Some(Instant::now());
            self.out.flush()
        }
    }

    /// Runs the driver on a new [`Asking`] over the tape of `case`, writing to `out`. Returns
    /// how the run ended, the writer, and the time from the last flush the run asked of the
    /// writer to the run's return.
    fn stopped<W: Write>(case: &Case, out: W) -> (Result<(), Stop>, W, Duration) {
        let mut out = Stamped { out, flushed: None };
        let mut client = Asking::default();
        let ended = driver::drive(&mut client, &case.tape, false, None, &mut out);
        let flushed = out.flushed.expect("the run asked for a flush");
        (ended, out.out, flushed.elapsed())
    }

    /// The two ends of a pipe that is full to its last byte, with the count of the zero bytes
    /// it holds. Both ends block, so a write of one byte to it waits for a read. The bytes go
    /// in through a second open of the write end, the one descriptor that waits for no room.
    fn full_pipe() -> (PipeReader, PipeWriter, usize) {
        let (unread, full) = io::pipe().expect("the pipe is made");
        let again = format!("/proc/self/fd/{}", full.as_raw_fd());
        let mut filler = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(again)
            .expect("the write end opens again");
        let mut held = 0;
        for size in [4096, 1] {
            loop {
                match filler.write(&[0; 4096][..size]) {
                    Ok(taken) => held += taken,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => panic!("the pipe is filled: {error}"),
                }
            }
        }
        (unread, full, held)
    }

    /// A stop that is asked while standard error holds the writer of the load's progress ends
    /// the run as that stop, behind the flush of the samples file and one wait for the writer;
    /// and a refusal of that flush ends the run with the flush's error, behind the same wait.
    ///
    /// The case starts itself again as a child whose standard error is a pipe that the case
    /// filled to its last byte and reads only behind the child's end. The child drives a load
    /// of 70,000 planned fills twice on a client that asks for a stop from the turn on that
    /// decides fill 65,536. The run hands its one line of progress to its writer in that turn,
    /// and the pipe holds the writer inside the line's write, so the writer lives past the
    /// run's return. The driver's next ask still reads the stop: the run stops in the load
    /// with the rows of the 65,538 fills that had ended.
    ///
    /// The first run writes to a writer that hands its bytes on at a flush alone. It returns
    /// the stop that was asked, the writer holds no byte back, and the file holds the header,
    /// the load's opening line and those rows, by the keys of the tape's first fills in the
    /// tape's order. The second run writes to a writer whose flush fails. It returns the
    /// flush's error and not the stop, and its writer took the first run's file byte for byte.
    /// Each run returns no sooner than the wait's timeout behind its last flush: the writer
    /// cannot finish, so the wait runs to its end. Behind the child's end the pipe holds the
    /// case's own bytes and none of a run's.
    ///
    /// A driver that passed over the flush's error behind its wait for a writer, and returned
    /// the run's own end there, fails at the second run's end. One that left the flush out,
    /// or that made no wait for a writer that lives, fails at the first run, and one that
    /// waited with no bound is stopped at the limit of the child's start.
    #[test]
    fn behind_one_wait_for_its_held_progress_writer_a_run_returns_its_stop_or_its_refused_flush() {
        const NAME: &str = "behind_one_wait_for_its_held_progress_writer_a_run_returns_its_stop_or_its_refused_flush";
        if started_again(START).is_none() {
            let (mut unread, full, held) = full_pipe();
            let mut role = Command::new(std::env::current_exe().expect("the test executable"));
            let sink = full.as_raw_fd();
            // SAFETY: `pre_exec` runs the hook in the forked child ahead of `exec`. The hook
            // calls `dup2` alone, which is async-signal-safe, on a descriptor that the case
            // holds open across the start.
            unsafe {
                role.pre_exec(move || match libc::dup2(sink, libc::STDERR_FILENO) {
                    -1 => Err(io::Error::last_os_error()),
                    _ => Ok(()),
                });
            }
            rerun(role, module_path!(), NAME, START);
            // The child has ended and the case's own write end closes here, so the read ends
            // at the bytes the pipe holds.
            drop(full);
            let mut taken = Vec::new();
            unread.read_to_end(&mut taken).expect("the pipe reads");
            assert_eq!(taken.len(), held, "the pipe took no byte of the two runs");
            assert!(taken.iter().all(|byte| *byte == 0), "the pipe's bytes");
            return;
        }
        let (few, many) = (
            "\"population_objects\": 12,",
            "\"population_objects\": 70000,",
        );
        assert_eq!(WORKLOAD.matches(few).count(), 1, "{few} stands once");
        let case = Case::of(&WORKLOAD.replacen(few, many, 1));
        let planned: Vec<u64> = case.load.iter().map(|asked| asked.key).collect();
        assert_eq!(
            planned.len(),
            70_000,
            "the tape plans the population's fills"
        );

        let (asked, kept, waited) = stopped(&case, Kept::default());
        let said = asked.as_ref().map_err(ToString::to_string);
        assert_eq!(said, Err(format!("the run was asked to stop: {ASKS}")));
        assert!(matches!(asked, Err(Stop::Asked(ASKS))), "{asked:?}");
        assert!(kept.taken.is_empty(), "the asked stop: bytes are kept back");
        assert!(
            waited >= WAIT,
            "the asked stop: the run returned {waited:?} behind its flush"
        );
        let text = String::from_utf8(kept.file).expect("the samples file is UTF-8");
        let file = File::read(&text);
        let load = file.span("load");
        let shape = (file.lines.len(), file.spans.len(), file.edges.len());
        assert_eq!((shape, load.end_us), ((2 + ENDED, 1, 1), None));
        let written: Vec<u64> = load.rows.iter().map(|row| row.key).collect();
        assert!(
            written == planned[..ENDED],
            "the asked stop: the rows are those of the fills that had ended"
        );

        let (refused, unflushed, waited) = stopped(&case, Unflushed::default());
        let Err(Stop::Write(error)) = refused else {
            panic!("the refused flush: the run gives {refused:?}");
        };
        let stated = (error.kind(), error.to_string());
        let flush = "the file takes no flush".to_owned();
        assert_eq!(stated, (io::ErrorKind::StorageFull, flush));
        assert!(
            unflushed.0 == text.as_bytes(),
            "the refused flush: the writer took the lines of the stopped run"
        );
        assert!(
            waited >= WAIT,
            "the refused flush: the run returned {waited:?} behind its flush"
        );
    }
}
