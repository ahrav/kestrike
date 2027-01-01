//! The flush behind a run's last line. The driver hands the samples file its lines by a flush
//! behind the closing line of a run that closed, behind the failed line of a run that stopped at
//! one, and behind the last line of a run that stopped with neither: a writer that keeps every
//! byte until its flush holds the whole file behind each of those runs. A flush that fails ends
//! the run with the flush's error, in the place of the end it stood behind.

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
