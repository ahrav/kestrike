//! [`reports`] checks that `lost` and a previously obtained loss word agree before and after `fault`. After `stop`
//! returns `Stopped`, it checks that both the original word and a newly obtained word report loss. [`unlatched`]
//! checks the [`Kind::NoLatch`] contract. `Kind::check` names `reports` for latching drivers and wrappers and
//! `unlatched` for `NoLatch`.

use super::sim::{QuiesceMode, SimControl, SimDisk, sim};
use super::{Disk, QuiesceStatus};
use crate::oracle::guard_tests::{is_identifier, tokens, workspace};
use crate::storage::volume::gate_fixture::{Reserving, reserving};

/// How a row's implementor answers a device loss.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The driver latches a loss and returns the latch's word from `loss_word`.
    Latching,
    /// The value forwards `lost` and `loss_word` to a driver with a loss latch.
    Wrapper,
    /// `lost` returns `false` and `loss_word` returns `None`.
    NoLatch,
}

impl Kind {
    fn check(self) -> &'static str {
        match self {
            Kind::Latching | Kind::Wrapper => "reports",
            Kind::NoLatch => "unlatched",
        }
    }
}

/// `reports` requires `lost` and the word obtained from `loss_word` to read clear before `fault` and lost after
/// `fault` returns. `stop` must return `Stopped` within four calls. Both the original word and a word obtained after
/// `Stopped` must report loss.
///
/// # Panics
///
/// `reports` panics if the disk violates the loss-word contract or `stop` fails to reach `Stopped` within four calls.
pub(crate) fn reports<D: Disk>(
    disk: &mut D,
    fault: impl FnOnce(&mut D),
    mut stop: impl FnMut(&mut D) -> QuiesceStatus,
) {
    let word = disk.loss_word().expect("no loss word");
    assert!(!word.is_lost(), "the word reads a loss ahead of the fault");
    assert!(!disk.lost(), "`lost` reads a loss ahead of the fault");
    fault(disk);
    assert!(word.is_lost(), "the word misses the loss");
    assert!(disk.lost(), "`lost` misses the loss");
    let mut status = stop(disk);
    for _ in 1..4 {
        if status != QuiesceStatus::Pending {
            break;
        }
        status = stop(disk);
    }
    assert!(
        status == QuiesceStatus::Stopped,
        "no proven stop: {status:?}"
    );
    let behind = disk.loss_word().expect("the stop withdraws the word");
    assert!(word.is_lost(), "the first word clears behind the stop");
    assert!(
        behind.is_lost(),
        "a word taken behind the stop misses the loss"
    );
}

/// `unlatched` checks the [`Kind::NoLatch`] contract.
pub(crate) fn unlatched<D: Disk>(disk: &D) {
    assert!(
        disk.loss_word().is_none(),
        "a driver with no latch hands out a loss word"
    );
    assert!(!disk.lost(), "a driver with no latch reports a loss");
}

/// `gone` faults the simulated device associated with `control`, even when the caller passes a wrapper.
pub(crate) fn gone<D>(control: &SimControl) -> impl FnOnce(&mut D) + '_ {
    move |_| control.set_gone()
}

pub(crate) fn reset<D: Disk>(control: &SimControl) -> impl FnMut(&mut D) -> QuiesceStatus + '_ {
    move |disk| {
        control.set_quiesce(QuiesceMode::Reset);
        disk.quiesce()
    }
}

/// Paths are relative to the workspace root.
struct Row {
    kind: Kind,
    file: &'static str,
    ty: &'static str,
    case: &'static str,
}

macro_rules! row {
    ($kind:ident, $file:literal, $ty:literal) => {
        row!($kind, $file, $ty, $file)
    };
    ($kind:ident, $file:literal, $ty:literal, $case:literal) => {
        Row {
            kind: Kind::$kind,
            file: concat!("crates/kestrike/src/storage/", $file),
            ty: $ty,
            case: concat!("crates/kestrike/src/storage/", $case),
        }
    };
}

#[rustfmt::skip]
const ROWS: &[Row] = &[
    row!(Latching, "device/sim.rs", "SimDisk", "device/loss_pairing.rs"),
    row!(Latching, "device/spdk/disk.rs", "SpdkDisk", "device/spdk/disk_tests.rs"),
    row!(Wrapper, "volume/gate_fixture.rs", "Reserving", "device/loss_pairing.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/cell/cap.rs", "Capped", "device/spdk/hardware_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/relay.rs", "Sampled", "device/spdk/hardware_tests/gated/relay_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/relay.rs", "Relayed", "device/spdk/hardware_tests/gated/relay_tests.rs"),
    row!(Wrapper, "device/sim_tests.rs", "LateStore"),
    row!(Wrapper, "device/disk_contract_control_tests.rs", "Broken"),
    row!(NoLatch, "device/spdk/hardware_tests/cell/shape.rs", "Dry", "device/spdk/hardware_tests.rs"),
    row!(NoLatch, "device/table_charge_tests.rs", "Reserving"),
    row!(NoLatch, "device/refused_report_bytes_tests.rs", "Reporting"),
    row!(NoLatch, "device/reserved_completion_tests.rs", "Scripted"),
    row!(NoLatch, "device/table_tests.rs", "Panics"),
    row!(NoLatch, "device/table_tests.rs", "Services"),
    row!(NoLatch, "device/table_tests.rs", "Reports"),
    row!(NoLatch, "device/table_tests.rs", "Unwinds"),
    row!(NoLatch, "device/table_tests.rs", "Declares"),
];

/// `path` names the type after `Disk for`, `full` includes its generic arguments, and `defines` records whether the
/// `impl` body defines `fn lost` or `fn loss_word`.
struct Implementor {
    path: String,
    full: String,
    defines: bool,
}

/// The implementors in `text`, one for each token `Disk` followed by `for` and a type path.
fn implementors(text: &str) -> Vec<Implementor> {
    let tokens = tokens(text);
    let mut found = Vec::new();
    for at in 0..tokens.len().saturating_sub(2) {
        if tokens[at..at + 2] != ["Disk", "for"] {
            continue;
        }
        let mut end = at + 3;
        let close = if is_identifier(tokens[at + 2]) {
            while tokens.get(end) == Some(&"::")
                && tokens.get(end + 1).is_some_and(|t| is_identifier(t))
            {
                end += 2;
            }
            match tokens.get(end) {
                Some(&"<") => closing(&tokens, end, "<", ">"),
                _ => end,
            }
        } else {
            let rest = at + 2..tokens.len();
            end = rest
                .clone()
                .find(|&i| matches!(tokens[i], "{" | "where"))
                .unwrap_or(rest.end);
            end
        };
        let open = (close..tokens.len())
            .find(|&i| tokens[i] == "{")
            .unwrap_or(tokens.len());
        let body = &tokens[open..closing(&tokens, open, "{", "}")];
        found.push(Implementor {
            path: tokens[at + 2..end].concat(),
            full: tokens[at + 2..close].concat(),
            defines: body
                .windows(2)
                .any(|pair| pair[0] == "fn" && matches!(pair[1], "lost" | "loss_word")),
        });
    }
    found
}

/// `closing` returns the index immediately after the `shut` matching the `open` at `from`, or `tokens.len()` if the
/// scan exhausts `tokens`.
fn closing(tokens: &[&str], from: usize, open: &str, shut: &str) -> usize {
    let mut depth = 0usize;
    for (at, &token) in tokens.iter().enumerate().skip(from) {
        if token == open {
            depth += 1;
        } else if token == shut {
            depth = depth.saturating_sub(1);
        }
        if depth == 0 {
            return at + 1;
        }
    }
    tokens.len()
}

/// `calls` requires a token after `ty`: a trailing `::` makes `ty` a prefix of a longer path and disqualifies the
/// match.
fn calls(text: &str, check: &str, ty: &str) -> bool {
    let found = tokens(text);
    let want: Vec<&str> = [check, "::", "<"].into_iter().chain(tokens(ty)).collect();
    (0..found.len().saturating_sub(want.len()))
        .any(|at| found[at..at + want.len()] == want[..] && found[at + want.len()] != "::")
}

fn row_of<'r>(rows: &'r [Row], file: &str, key: &str) -> Option<&'r Row> {
    rows.iter()
        .find(|row| row.file == file && tokens(row.ty).concat() == key)
}

/// `findings` checks that each `Disk` implementor matches at least one row and each row matches an implementor by
/// `(row.file, row.ty)`.
fn findings(sources: &[(String, String)], rows: &[Row]) -> Vec<String> {
    let mut out = Vec::new();
    let mut keys: Vec<(&str, String, bool)> = Vec::new();
    for (file, text) in sources {
        let found = implementors(text);
        for one in &found {
            let same_path = found.iter().filter(|other| other.path == one.path).count();
            let same_full = found.iter().filter(|other| other.full == one.full).count();
            let key = match (same_path, same_full) {
                (1, _) => &one.path,
                (_, 1) if row_of(rows, file, &one.full).is_some() => &one.full,
                _ => {
                    let path = &one.path;
                    out.push(format!("{file}: two implementors share the key `{path}`"));
                    continue;
                }
            };
            if row_of(rows, file, key).is_none() {
                out.push(format!(
                    "{file}: `{key}` implements `Disk` and holds no row"
                ));
            }
            keys.push((file, key.clone(), one.defines));
        }
    }
    for row in rows {
        let (kind, file, ty, case) = (row.kind, row.file, row.ty, row.case);
        let (key, check) = (tokens(ty).concat(), kind.check());
        if rows
            .iter()
            .filter(|other| other.file == file && tokens(other.ty).concat() == key)
            .count()
            > 1
        {
            out.push(format!("{file}: the row of `{ty}` stands twice"));
        }
        match keys
            .iter()
            .find(|(at, found, _)| *at == file && *found == key)
        {
            None => out.push(format!("{file}: the row of `{ty}` names no implementor")),
            Some(&(.., true)) if kind == Kind::NoLatch => out.push(format!(
                "{file}: the no-latch row of `{ty}` defines `fn lost` or `fn loss_word`"
            )),
            Some(_) => {}
        }
        let text = sources.iter().find(|(at, _)| at == case);
        if !text.is_some_and(|(_, text)| calls(text, check, ty)) {
            out.push(format!(
                "{case}: no call `{check}::<{ty}>` for the row of {file}"
            ));
        }
    }
    out.sort();
    out.dedup();
    out
}

#[test]
fn every_implementor_of_disk_holds_a_row_with_its_case() {
    assert_eq!(findings(workspace(), ROWS), Vec::<String>::new());
}

#[test]
fn the_simulated_device_s_word_reads_its_latched_loss_behind_a_reset_stop() {
    let (mut disk, control) = sim(super::sim_tests::config(37, super::sim::Mode::Direct));
    reports::<SimDisk>(&mut disk, gone(&control), reset(&control));
}

#[test]
fn the_reservation_double_forwards_its_simulated_device_s_loss_and_word() {
    let (disk, control) = sim(super::sim_tests::config(37, super::sim::Mode::Direct));
    let (mut disk, _registry) = reserving(disk);
    reports::<Reserving>(&mut disk, gone(&control), reset(&control));
}

fn planted(text: &str) -> Vec<(String, String)> {
    vec![("a.rs".to_owned(), text.to_owned())]
}

fn quiet(ty: &'static str) -> Row {
    Row {
        kind: Kind::NoLatch,
        file: "a.rs",
        ty,
        case: "a.rs",
    }
}

const CALL: &str = "fn case() { unlatched::<Quiet>(); }";

#[test]
fn an_implementor_with_no_row_fails_the_collecting_check() {
    let sources = planted(
        "unsafe impl Disk for Stray {} unsafe impl<D: Disk> Disk for &mut D where D: Disk {} unsafe impl Disk for m::Quiet {}",
    );
    let found = findings(&sources, &[]);
    let want = [
        "a.rs: `&mutD` implements `Disk` and holds no row",
        "a.rs: `Stray` implements `Disk` and holds no row",
        "a.rs: `m::Quiet` implements `Disk` and holds no row",
    ];
    assert_eq!(found, want);
    let text = format!("unsafe impl Disk for Quiet {{}} {CALL}");
    let sources = [planted(&text), vec![("b.rs".to_owned(), text.clone())]].concat();
    let found = findings(&sources, &[quiet("Quiet")]);
    assert_eq!(found, ["b.rs: `Quiet` implements `Disk` and holds no row"]);
}

#[test]
fn a_row_that_names_no_implementor_fails_the_collecting_check() {
    let found = findings(&planted(CALL), &[quiet("Quiet")]);
    assert_eq!(found, ["a.rs: the row of `Quiet` names no implementor"]);
    let other = (
        "b.rs".to_owned(),
        "unsafe impl Disk for Quiet {}".to_owned(),
    );
    let found = findings(&[planted(CALL), vec![other]].concat(), &[quiet("Quiet")]);
    let want = [
        "a.rs: the row of `Quiet` names no implementor",
        "b.rs: `Quiet` implements `Disk` and holds no row",
    ];
    assert_eq!(found, want);
    let sources = planted(&format!("unsafe impl Disk for Quiet {{}} {CALL}"));
    let found = findings(&sources, &[quiet("Quiet"), quiet("Quiet")]);
    assert_eq!(found, ["a.rs: the row of `Quiet` stands twice"]);
    let sources = planted(
        "unsafe impl Disk for Pair<A, B> {} unsafe impl Disk for Pair<A, C> {} fn case() { unlatched::<Pair<A, B>>(); unlatched::<Pair<A, C>>(); }",
    );
    let rows = [quiet("Pair<A, B>"), quiet("Pair<A,B>"), quiet("Pair<A, C>")];
    let found = findings(&sources, &rows);
    assert_eq!(
        found,
        [
            "a.rs: the row of `Pair<A, B>` stands twice",
            "a.rs: the row of `Pair<A,B>` stands twice"
        ]
    );
}

#[test]
fn a_no_latch_row_whose_impl_defines_lost_fails_the_collecting_check() {
    for method in [
        "fn lost(&self) -> bool { true }",
        "fn loss_word(&self) -> Option<W> { None }",
    ] {
        let sources = planted(&format!("unsafe impl Disk for Quiet {{ {method} }} {CALL}"));
        let found = findings(&sources, &[quiet("Quiet")]);
        let want = "a.rs: the no-latch row of `Quiet` defines `fn lost` or `fn loss_word`";
        assert_eq!(found, [want], "{method}");
    }
}

#[test]
fn a_row_whose_case_file_holds_no_call_fails_the_collecting_check() {
    let own = "unsafe impl Disk for Quiet {}";
    for case in [
        "reports::<Quiet>();",
        "unlatched::<Other>();",
        "unlatched::<Quiet::Inner>();",
    ] {
        let found = findings(
            &planted(&format!("{own} fn case() {{ {case} }}")),
            &[quiet("Quiet")],
        );
        assert_eq!(
            found,
            ["a.rs: no call `unlatched::<Quiet>` for the row of a.rs"],
            "{case}"
        );
    }
    let sources = [planted(own), vec![("b.rs".to_owned(), CALL.to_owned())]].concat();
    let found = findings(&sources, &[quiet("Quiet")]);
    assert_eq!(
        found,
        ["a.rs: no call `unlatched::<Quiet>` for the row of a.rs"]
    );
}

#[test]
fn two_implementors_of_one_file_that_share_a_key_fail_the_collecting_check() {
    let sources = planted(
        "unsafe impl Disk for Pair<A, B> {} unsafe impl Disk for Pair<A, C> {} fn case() { unlatched::<Pair<A, B>>(); unlatched::<Pair<A, C>>(); }",
    );
    let found = findings(&sources, &[]);
    assert_eq!(found, ["a.rs: two implementors share the key `Pair`"]);
    let found = findings(&sources, &[quiet("Pair<A, B>"), quiet("Pair<A, C>")]);
    assert_eq!(found, Vec::<String>::new());
    let sources = planted(&format!(
        "unsafe impl Disk for Quiet {{}} unsafe impl Disk for Quiet {{}} {CALL}"
    ));
    let found = findings(&sources, &[quiet("Quiet")]);
    let want = [
        "a.rs: the row of `Quiet` names no implementor",
        "a.rs: two implementors share the key `Quiet`",
    ];
    assert_eq!(found, want);
}
