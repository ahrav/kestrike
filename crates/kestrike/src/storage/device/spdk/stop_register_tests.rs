//! Register reads prove the controller disabled when both reads are valid (a failed access
//! reads all ones), CC.EN is clear and CSTS.RDY is clear; a pending disable stays unproven
//! until they do. The certificate is `certify::disable_proven`'s; `SpdkDisk::quiesce` asks it
//! once per stop call after the disable started, through `CommandTable::quiesce`.
//!
//! Four tests. Three run a command table on a leased scripted SPDK driver that holds two
//! accepted reads and one accepted write when a completion poll fails, so the commands stay
//! outstanding and the stop needs the register proof:
//!
//! - `all_ones_register_reads_prove_no_stop`: the driver's register reads are scripted as two
//!   of each failed access (all ones in CC, all ones in CSTS, all ones in both) and then one
//!   valid read with CC.EN and CSTS.RDY clear and other bits set. Every stop call that read an
//!   all-ones register must report the read unproven, return no `Quiesced`, deliver no
//!   terminal, make no `Call::Free` of the qpair, keep the three buffers in storage custody and
//!   the lease, and yield no stop proof. The call that read the valid pair must return
//!   `Quiesced(DeviceStopped)`, free the qpair once, deliver one `Terminal::Quiesced` per
//!   command and yield the stop proof.
//!
//! - `valid_register_reads_with_en_or_rdy_set_prove_no_stop`: the register reads are scripted as
//!   two valid reads with CC.EN set and CSTS.RDY clear, two with CC.EN clear and CSTS.RDY set,
//!   and then the valid pair with both clear. Every stop call that read a pair with a bit set
//!   must keep what a call after a failed access keeps, and each command's evidence; the call
//!   that read the last pair proves the stop as above.
//!
//! - `a_first_valid_disabled_read_proves_the_stop`: the same table and the same failed poll
//!   with no failed access scripted: the first register read is the valid pair, and the call
//!   that made it ends the three commands.
//!
//! The fourth, `the_certificate_refuses_every_all_ones_register`, asks `certify::disable_proven`
//! itself under the native masks: an all-ones CC or CSTS proves nothing whatever the other
//! register holds, and a valid pair proves the stop exactly when both bits are clear.
//!
//! Each table test decides its observations into plain values inside `run`, which releases the
//! table, the arena and the registration when it returns, and asserts afterwards: the scene's
//! premises, then each stop call in order by the registers it read, then the premise that every
//! scripted unproven pair was read, then the proving call.

use super::super::super::ledger::EngineBudget;
use super::super::{
    CommandTable, CommandToken, DeviceRange, Operation, PoolKind, QuiesceProgress, Quiesced,
    Terminal,
};
use super::certify::disable_proven;
use super::disk::{SpdkDisk, StopReport};
use super::disk_tests::{Call as Native, SCRIPT, Scripted, count, limits, ready_masks};
use super::stop_tests::unproven_registers;
use crate::native::{Environment, registration_tests};

const LEN: u32 = 4096;

/// Commands the table holds: two reads and one write.
const COMMANDS: usize = 3;

/// A valid register pair with CC.EN and CSTS.RDY clear and other bits set (the queue entry sizes in CC,
/// a shutdown status in CSTS), so the witness's raw registers differ from the scripted driver's default
/// answer of zeros.
const DISABLED: (u32, u32) = (0x0046_0000, 0x0000_0008);

#[unit_fixture]
/// The register pairs of a failed access: all ones in CC, in CSTS and in both. The first two are the
/// owner's (`stop_tests::unproven_registers`).
fn failed_accesses() -> [(u32, u32); 3] {
    let unproven = unproven_registers();
    [unproven[0], unproven[1], (u32::MAX, u32::MAX)]
}

/// Stop calls a run makes at most: the first, which starts the disable, and one for each scripted read
/// with room to spare.
const CALLS: usize = 16;

/// What one stop call left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stop {
    progress: QuiesceProgress,
    /// Terminals the call delivered.
    delivered: usize,
    /// Read and write buffers in storage custody after the call, its terminals dropped.
    held: (u32, u32),
    /// Qpair frees the driver made so far.
    frees: usize,
    /// Register reads the driver made so far.
    reads: usize,
    /// Whether the driver still held its registration's lease.
    leased: bool,
    /// Whether every command's evidence was what it was before the first stop call.
    evidence_kept: bool,
    /// The registers the latest disable read, as the driver's witness holds them.
    report: Option<StopReport>,
    /// Whether the driver yielded a stop proof after the call.
    proof: bool,
}

/// What a run saw.
#[derive(Debug, Default)]
struct Seen {
    /// Terminals the failed pick before the first stop call delivered.
    picked: usize,
    /// The driver's accepted commands and staged terminals after that pick.
    accepted_staged: (usize, usize),
    /// The commands' tokens: read, read, write.
    tokens: Vec<CommandToken>,
    stops: Vec<Stop>,
    /// Each delivered terminal: whether it is `Quiesced`, its token and its operation.
    terminals: Vec<(bool, CommandToken, Option<Operation>)>,
    /// The native masks of CC.EN and CSTS.RDY.
    masks: (u32, u32),
}

/// Runs the table scene with `reads` as the register pairs the driver's disable reads, in order, on a table
/// named `address`, and stops after the call that proved the stop or after `CALLS` calls.
fn run(address: &str, reads: &[(u32, u32)]) -> Seen {
    let mut seen = Seen {
        masks: ready_masks(),
        ..Seen::default()
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits(4), &mut registration);
    let probe = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("premise not formed: the arena lends a probe buffer");
    disk.mark_verified(
        probe
            .range(LEN)
            .expect("premise not formed: the probe buffer holds one block"),
    );
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .expect("premise not formed: the command table is built over the leased driver");
    let range = |block: u64| {
        DeviceRange::new(block * u64::from(LEN), LEN)
            .expect("premise not formed: the command's range is valid")
    };
    for block in 0..2 {
        let buffer = arena
            .acquire(PoolKind::ReadResponse)
            .expect("premise not formed: the arena lends a read buffer");
        seen.tokens.push(
            table
                .submit_read(buffer, range(block))
                .expect("premise not formed: the driver accepted the read"),
        );
    }
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("premise not formed: the arena lends a write buffer");
    seen.tokens.push(
        table
            .submit_write(buffer, range(2))
            .expect("premise not formed: the driver accepted the write"),
    );
    let tokens = seen.tokens.clone();
    let evidence: Vec<_> =
        tokens
            .iter()
            .map(|token| {
                Some(table.evidence(*token).expect(
                    "premise not formed: the table holds evidence of each accepted command",
                ))
            })
            .collect();
    // The completion poll fails before any callback ran: the pick delivers nothing and certifies
    // nothing. The disable then reads `reads` and after them the scripted driver's default pair of zeros.
    SCRIPT.with_borrow_mut(|script| {
        script.poll.push_back((-libc::EIO, false));
        script.registers.extend(reads.iter().copied());
    });
    let mut out = Vec::with_capacity(COMMANDS);
    seen.picked = table.poll(&mut out).delivered;
    out.clear();
    let witness = table.driver_witness();
    seen.accepted_staged = (witness.accepted, witness.staged);
    for _ in 0..CALLS {
        let progress = table.quiesce(&mut out);
        let delivered = out.len();
        for terminal in out.drain(..) {
            let (quiesced, op) = match &terminal {
                Terminal::Quiesced { op, .. } => (true, Some(*op)),
                _ => (false, None),
            };
            seen.terminals.push((quiesced, terminal.token(), op));
        }
        let witness = table.driver_witness();
        let stop = Stop {
            progress,
            delivered,
            held: (
                arena.report(PoolKind::ReadResponse).storage,
                arena.report(PoolKind::ReceiveWrite).storage,
            ),
            frees: count(Native::Free),
            reads: count(Native::Registers),
            leased: witness.leased,
            evidence_kept: tokens
                .iter()
                .map(|token| table.evidence(*token))
                .eq(evidence.iter().copied()),
            report: witness.stop,
            proof: table.driver().stop_proof().is_some(),
        };
        seen.stops.push(stop);
        if matches!(progress, QuiesceProgress::Quiesced(_)) {
            break;
        }
    }
    seen
}

/// Whether `stop` kept everything a stop call keeps while the stop is unproven.
fn kept(stop: &Stop) -> bool {
    !matches!(stop.progress, QuiesceProgress::Quiesced(_))
        && stop.delivered == 0
        && stop.held == (2, 1)
        && stop.frees == 0
        && stop.leased
        && stop.evidence_kept
        && !stop.proof
}

#[unit_fixture]
/// The premises the table tests share: the failed pick delivered nothing and left the three commands
/// accepted with no staged terminal, and the first stop call, which started the disable, read no
/// register, proved nothing and kept everything.
fn require_outstanding(seen: &Seen) {
    assert_eq!(
        (seen.picked, seen.accepted_staged),
        (0, (COMMANDS, 0)),
        "premise not formed: the failed pick delivered nothing and the driver holds three accepted commands without staged terminals"
    );
    let first = seen.stops.first().copied();
    assert!(
        first.is_some_and(|stop| {
            matches!(
                stop.progress,
                QuiesceProgress::Draining { outstanding: 3 }
                    | QuiesceProgress::Unproven { outstanding: 3, .. }
            ) && stop.report.is_none()
                && stop.reads == 0
                && kept(&stop)
        }),
        "premise not formed: the first stop call starts the disable with three commands outstanding and reads no register: {first:?}"
    );
}

#[unit_fixture]
/// The proving call's judgment, shared by the table tests under `label`: the valid CC.EN = 0,
/// CSTS.RDY = 0 read is the certificate, and the call that made it ends each command once.
fn require_proven_stop(seen: &Seen, label: &str) {
    let last = seen.stops.last().copied();
    assert_eq!(
        last.and_then(|stop| stop.report),
        Some(StopReport {
            cc: DISABLED.0,
            csts: DISABLED.1,
            proven: true
        }),
        "{label}: the valid read with CC.EN = 0 and CSTS.RDY = 0 proves the controller disabled; stops {:#?}",
        seen.stops
    );
    assert_eq!(
        last.map(|stop| (
            stop.progress,
            stop.delivered,
            stop.held,
            stop.frees,
            stop.proof
        )),
        Some((
            QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
            COMMANDS,
            (0, 0),
            1,
            true
        )),
        "{label}: the proving read ends the three commands, frees the qpair once, returns every buffer and yields the stop proof"
    );
    assert_eq!(
        seen.terminals,
        vec![
            (true, seen.tokens[0], Some(Operation::Read)),
            (true, seen.tokens[1], Some(Operation::Read)),
            (true, seen.tokens[2], Some(Operation::Write))
        ],
        "{label}: each command ends once as Quiesced"
    );
}

/// A register read that is all ones in CC, in CSTS or in both is a failed access and proves no stop:
/// the stop call that made it reports the read unproven, frees no qpair, delivers nothing and keeps the
/// lease and every buffer. The first valid read with CC.EN and CSTS.RDY clear then proves the stop.
#[test]
fn all_ones_register_reads_prove_no_stop() {
    let failed = failed_accesses();
    let mut reads: Vec<(u32, u32)> = failed.iter().flat_map(|pair| [*pair, *pair]).collect();
    reads.push(DISABLED);
    let seen = run("scripted:all-ones-registers-prove-no-stop", &reads);

    let (en, rdy) = seen.masks;
    assert!(
        en != 0 && rdy != 0 && DISABLED.0 & en == 0 && DISABLED.1 & rdy == 0,
        "premise not formed: the proving pair has CC.EN and CSTS.RDY clear under masks {en:#x} and {rdy:#x}"
    );
    assert!(
        failed
            .iter()
            .all(|(cc, csts)| *cc == u32::MAX || *csts == u32::MAX)
            && failed.contains(&(u32::MAX, 0))
            && failed.contains(&(0, u32::MAX)),
        "premise not formed: the scripted failed accesses read all ones in CC, in CSTS and in both: {failed:x?}"
    );
    require_outstanding(&seen);
    // Each stop call is judged in order by the registers it read.
    for (at, stop) in seen.stops.iter().enumerate() {
        let Some(report) = stop.report else {
            continue;
        };
        if report.cc != u32::MAX && report.csts != u32::MAX {
            continue;
        }
        assert!(
            !report.proven,
            "call {at}: registers CC {:#010x} CSTS {:#010x} hold an all-ones read, a failed access, and prove no controller stop",
            report.cc, report.csts
        );
        assert!(
            kept(stop),
            "call {at}: a disable whose register read failed stays unproven: no Quiesced, no terminal, no qpair free, the lease and every buffer kept, no stop proof: {stop:?}"
        );
    }
    // Every failed access reached a stop call's register read, so the judgments above cover each kind.
    for pair in failed {
        assert!(
            seen.stops
                .iter()
                .any(|stop| stop.report.map(|report| (report.cc, report.csts)) == Some(pair)),
            "premise not formed: a stop call read the failed access {pair:x?}; stops {:#?}",
            seen.stops
        );
    }
    assert_eq!(
        seen.stops.last().map(|stop| stop.reads),
        Some(reads.len()),
        "the disable stays pending through every all-ones read and is proven by the read after them; stops {:#?}",
        seen.stops
    );
    require_proven_stop(&seen, "after the failed reads");
}

/// A valid register read with CC.EN still set, or with CSTS.RDY still set, proves no stop: the stop call
/// that made it reports the read unproven, frees no qpair, delivers nothing and keeps the lease, every
/// buffer and every command's evidence. The first valid read with both bits clear then proves the stop.
#[test]
fn valid_register_reads_with_en_or_rdy_set_prove_no_stop() {
    let unproven = unproven_registers();
    let enabled = [unproven[2], unproven[3]];
    let mut reads: Vec<(u32, u32)> = enabled.iter().flat_map(|pair| [*pair, *pair]).collect();
    reads.push(DISABLED);
    let seen = run("scripted:enabled-registers-prove-no-stop", &reads);

    let (en, rdy) = seen.masks;
    assert!(
        en != 0 && rdy != 0 && DISABLED.0 & en == 0 && DISABLED.1 & rdy == 0,
        "premise not formed: the proving pair has CC.EN and CSTS.RDY clear under masks {en:#x} and {rdy:#x}"
    );
    assert_eq!(
        enabled,
        [(en, 0), (0, rdy)],
        "premise not formed: the scripted reads are valid, one with CC.EN set alone and one with CSTS.RDY set alone"
    );
    require_outstanding(&seen);
    // Each stop call is judged in order by the registers it read.
    for (at, stop) in seen.stops.iter().enumerate() {
        let Some(report) = stop.report else {
            continue;
        };
        if (report.cc, report.csts) == DISABLED {
            continue;
        }
        assert!(
            !report.proven,
            "call {at}: registers CC {:#010x} CSTS {:#010x} are not a valid CC.EN = 0, CSTS.RDY = 0 read and prove no stop",
            report.cc, report.csts
        );
        assert!(
            kept(stop),
            "call {at}: a disable whose valid read shows CC.EN or CSTS.RDY set stays unproven: no Quiesced, no terminal, no qpair free, the lease, every buffer and every command's evidence kept, no stop proof: {stop:?}"
        );
    }
    // Both pairs reached a stop call's register read, so the judgments above cover each.
    for pair in enabled {
        assert!(
            seen.stops
                .iter()
                .any(|stop| stop.report.map(|report| (report.cc, report.csts)) == Some(pair)),
            "premise not formed: a stop call read the registers {pair:x?}; stops {:#?}",
            seen.stops
        );
    }
    assert_eq!(
        seen.stops.last().map(|stop| stop.reads),
        Some(reads.len()),
        "the disable stays pending through every read with a bit set and is proven by the read after them; stops {:#?}",
        seen.stops
    );
    require_proven_stop(&seen, "after the reads with a bit set");
}

/// The same table and the same failed poll with no failed access: the first register read is valid with
/// both bits clear, and the call that made it ends the three commands and yields the proof.
#[test]
fn a_first_valid_disabled_read_proves_the_stop() {
    let seen = run("scripted:first-valid-disabled-read-proves", &[DISABLED]);

    require_outstanding(&seen);
    assert_eq!(
        seen.stops.iter().map(|stop| stop.reads).collect::<Vec<_>>(),
        [0, 1],
        "the call after the one that started the disable reads the registers once and proves the stop: {:#?}",
        seen.stops
    );
    require_proven_stop(&seen, "first read valid");
}

/// The certificate itself, under the native masks: an all-ones CC or CSTS proves nothing whatever the
/// other register holds, and a valid pair proves the stop exactly when CC.EN and CSTS.RDY are clear.
#[test]
fn the_certificate_refuses_every_all_ones_register() {
    let (en, rdy) = ready_masks();
    assert!(
        en != 0 && rdy != 0 && en != u32::MAX && rdy != u32::MAX,
        "premise not formed: the native masks select CC.EN and CSTS.RDY: {en:#x}, {rdy:#x}"
    );
    let valid = [0, DISABLED.0, DISABLED.1, en, rdy, !en, !rdy, u32::MAX - 1];
    for other in valid.into_iter().chain([u32::MAX]) {
        assert!(
            !disable_proven(u32::MAX, other, en, rdy),
            "an all-ones CC read is a failed access and proves no stop beside CSTS {other:#010x}"
        );
        assert!(
            !disable_proven(other, u32::MAX, en, rdy),
            "an all-ones CSTS read is a failed access and proves no stop beside CC {other:#010x}"
        );
    }
    for cc in valid {
        for csts in valid {
            assert_eq!(
                disable_proven(cc, csts, en, rdy),
                cc & en == 0 && csts & rdy == 0,
                "valid reads CC {cc:#010x} CSTS {csts:#010x} prove the stop exactly when CC.EN and CSTS.RDY are clear"
            );
        }
    }
}
