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
/// A word obtained after `fault` or after each `Pending` answer of `stop` must report loss.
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
    assert!(
        !word.is_lost(),
        "a loss query sets the word ahead of the fault"
    );
    fault(disk);
    assert!(word.is_lost(), "the word misses the loss");
    let fresh = disk.loss_word().expect("the fault withdraws the word");
    assert!(
        fresh.is_lost(),
        "a word taken behind the fault misses the loss"
    );
    assert!(disk.lost(), "`lost` misses the loss");
    let mut status = stop(disk);
    for _ in 1..4 {
        if status != QuiesceStatus::Pending {
            break;
        }
        let pending = disk.loss_word().expect("a pending stop withdraws the word");
        assert!(
            pending.is_lost(),
            "a word taken behind a pending stop misses the loss"
        );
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
    row!(Wrapper, "device/spdk/reach_tests.rs", "Recording"),
    row!(Wrapper, "device/table_tests.rs", "Recording"),
    row!(Wrapper, "device/table_tests.rs", "Silent"),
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
    if !text.contains("Disk") {
        return Vec::new();
    }
    let tokens = tokens(text);
    let mut found = Vec::new();
    for at in 0..tokens.len().saturating_sub(2) {
        if tokens[at..at + 2] != ["Disk", "for"] {
            continue;
        }
        let (end, close) = if is_identifier(tokens[at + 2]) {
            let mut end = at + 3;
            while tokens.get(end) == Some(&"::")
                && tokens.get(end + 1).is_some_and(|t| is_identifier(t))
            {
                end += 2;
            }
            match tokens.get(end) {
                Some(&"<") => (end, angle_end(&tokens, end)),
                _ => (end, end),
            }
        } else {
            let end = outer(&tokens, at + 2, |t| matches!(t, "{" | "where"));
            (end, end)
        };
        let open = outer(&tokens, close, |t| t == "{");
        let mut depth = 0usize;
        let mut defines = false;
        for (i, &token) in tokens.iter().enumerate().skip(open) {
            match token {
                "{" => depth += 1,
                "}" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                "fn" if depth == 1 => {
                    defines |= matches!(tokens.get(i + 1), Some(&("lost" | "loss_word")));
                }
                _ => {}
            }
        }
        found.push(Implementor {
            path: tokens[at + 2..end].concat(),
            full: tokens[at + 2..close].concat(),
            defines,
        });
    }
    found
}

/// `outer` returns the index of the first token at or after `from` that `stop` accepts, skipping each `<>`, `()`,
/// `[]` and `{}` group the scan opens, or `tokens.len()` if the scan exhausts `tokens`.
fn outer(tokens: &[&str], from: usize, stop: impl Fn(&str) -> bool) -> usize {
    let mut at = from;
    while at < tokens.len() {
        if stop(tokens[at]) {
            return at;
        }
        at = match tokens[at] {
            "<" => angle_end(tokens, at),
            "(" | "[" | "{" => bracket_end(tokens, at),
            _ => at + 1,
        };
    }
    tokens.len()
}

/// `angle_end` returns the index after the first `>` that brings the `<>` depth back to zero, or `tokens.len()` if the
/// scan exhausts `tokens`. The scan skips each `()`, `[]` and `{}` group whole, and the `>` in `->` preserves the
/// depth.
fn angle_end(tokens: &[&str], from: usize) -> usize {
    let mut depth = 0usize;
    let mut at = from;
    while at < tokens.len() {
        match tokens[at] {
            "<" => depth += 1,
            ">" if at > 0 && tokens[at - 1] == "-" => {}
            ">" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            "(" | "[" | "{" => {
                at = bracket_end(tokens, at);
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    tokens.len()
}

/// `bracket_end` returns the index after the first closer that brings the shared `()`, `[]` and `{}` depth back to
/// zero, or `tokens.len()` if the scan exhausts `tokens`.
fn bracket_end(tokens: &[&str], from: usize) -> usize {
    let mut depth = 0usize;
    for (at, &token) in tokens.iter().enumerate().skip(from) {
        match token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// `calls` requires a token after `ty`: a trailing `::` makes `ty` a prefix of a longer path and disqualifies the
/// match.
fn calls(found: &[&str], check: &str, ty: &str, exact: bool) -> bool {
    let want: Vec<&str> = [check, "::", "<"].into_iter().chain(tokens(ty)).collect();
    (0..found.len().saturating_sub(want.len())).any(|at| {
        if found[at..at + want.len()] != want[..] {
            return false;
        }
        let mut next = at + want.len();
        if !exact && found[next] == "<" {
            next = angle_end(found, next);
        }
        if found.get(next) == Some(&",") {
            next += 1;
        }
        found.get(next) == Some(&">") && found.get(next + 1) == Some(&"(")
    })
}

impl Row {
    fn key(&self) -> String {
        tokens(self.ty).concat()
    }

    fn keyed(&self, file: &str, key: &str) -> bool {
        self.file == file && self.key() == key
    }
}

fn row_of<'r>(rows: &'r [Row], file: &str, key: &str) -> Option<&'r Row> {
    rows.iter().find(|row| row.keyed(file, key))
}

/// `findings` checks that each `Disk` implementor matches at least one row and each row matches an implementor by
/// `(row.file, row.ty)`.
fn findings(sources: &[(String, String)], rows: &[Row]) -> Vec<String> {
    let mut out = Vec::new();
    let mut keys: Vec<(&str, String, bool, bool)> = Vec::new();
    for (file, text) in sources {
        let found = implementors(text);
        for one in &found {
            let same_path = found.iter().filter(|other| other.path == one.path).count();
            let same_full = found.iter().filter(|other| other.full == one.full).count();
            let (key, exact) = match (same_path, same_full) {
                (1, _) => (&one.path, false),
                (_, 1) if row_of(rows, file, &one.full).is_some() => (&one.full, true),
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
            keys.push((file, key.clone(), one.defines, exact));
        }
    }
    let mut lexed: Vec<(&str, Vec<&str>)> = Vec::new();
    for row in rows {
        if !lexed.iter().any(|(case, _)| *case == row.case) {
            let text = sources.iter().find(|(at, _)| at == row.case);
            lexed.push((
                row.case,
                text.map_or_else(Vec::new, |(_, text)| tokens(text)),
            ));
        }
    }
    for row in rows {
        let (kind, file, ty, case) = (row.kind, row.file, row.ty, row.case);
        let (key, check) = (row.key(), kind.check());
        if rows.iter().filter(|other| other.keyed(file, &key)).count() > 1 {
            out.push(format!("{file}: the row of `{ty}` stands twice"));
        }
        let at = keys
            .iter()
            .find(|(at, found, ..)| *at == file && *found == key);
        match at {
            None => out.push(format!("{file}: the row of `{ty}` names no implementor")),
            Some(&(_, _, true, _)) if kind == Kind::NoLatch => out.push(format!(
                "{file}: the no-latch row of `{ty}` defines `fn lost` or `fn loss_word`"
            )),
            Some(_) => {}
        }
        let exact = at.is_some_and(|&(.., exact)| exact);
        let found = lexed
            .iter()
            .find(|(at, _)| *at == case)
            .map_or(&[][..], |(_, found)| &found[..]);
        if !calls(found, check, ty, exact) {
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

const QUIET: &str = "unsafe impl Disk for Quiet {}";

const PAIR: &str = "unsafe impl Disk for Pair<A, B> {} unsafe impl Disk for Pair<A, C> {} fn case() { unlatched::<Pair<A, B>>(); unlatched::<Pair<A, C>>(); }";

#[test]
fn an_implementor_with_no_row_fails_the_collecting_check() {
    let sources = planted(
        "unsafe impl Disk for Stray {} unsafe impl<D: Disk> Disk for &mut D where D: Disk {} unsafe impl<T: X> Disk for <T as X>::Y {} unsafe impl Disk for m::Quiet {}",
    );
    let found = findings(&sources, &[]);
    let want = [
        "a.rs: `&mutD` implements `Disk` and holds no row",
        "a.rs: `<TasX>::Y` implements `Disk` and holds no row",
        "a.rs: `Stray` implements `Disk` and holds no row",
        "a.rs: `m::Quiet` implements `Disk` and holds no row",
    ];
    assert_eq!(found, want);
    let text = format!("{QUIET} {CALL}");
    let sources = [planted(&text), vec![("b.rs".to_owned(), text.clone())]].concat();
    let found = findings(&sources, &[quiet("Quiet")]);
    assert_eq!(found, ["b.rs: `Quiet` implements `Disk` and holds no row"]);
}

#[test]
fn a_row_that_names_no_implementor_fails_the_collecting_check() {
    let found = findings(&planted(CALL), &[quiet("Quiet")]);
    assert_eq!(found, ["a.rs: the row of `Quiet` names no implementor"]);
    let other = ("b.rs".to_owned(), QUIET.to_owned());
    let found = findings(&[planted(CALL), vec![other]].concat(), &[quiet("Quiet")]);
    let want = [
        "a.rs: the row of `Quiet` names no implementor",
        "b.rs: `Quiet` implements `Disk` and holds no row",
    ];
    assert_eq!(found, want);
    let sources = planted(&format!("{QUIET} {CALL}"));
    let found = findings(&sources, &[quiet("Quiet"), quiet("Quiet")]);
    assert_eq!(found, ["a.rs: the row of `Quiet` stands twice"]);
    let sources = planted(PAIR);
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
    let want = "a.rs: the no-latch row of `Quiet` defines `fn lost` or `fn loss_word`";
    for method in [
        "fn lost(&self) -> bool { true }",
        "fn loss_word(&self) -> Option<W> { None }",
    ] {
        for text in [
            format!("unsafe impl Disk for Quiet {{ {method} }} {CALL}"),
            format!(
                "unsafe impl<const N: usize> Disk for Quiet where [(); {{ N }}]: Sized, F: Fn() -> u8 {{ {method} }} {CALL}"
            ),
            format!(
                "unsafe impl Disk for Quiet {{ fn other(&self) {{ if x {{ y() }} }} {method} }} {CALL}"
            ),
            format!(
                "unsafe impl Disk for Quiet {{ fn other(&self) {{ stringify! {{ - }} }} {method} }} {CALL}"
            ),
            format!(
                "unsafe impl<const A: usize, const B: usize> Disk for Quiet where Assert<{{ A < B }}>: Sized {{ {method} }} {CALL}"
            ),
            format!("unsafe impl Disk for Quiet where [(); 1 << 2]: Sized {{ {method} }} {CALL}"),
            format!(
                "unsafe impl Disk for Quiet where [(); {{ if 2 > 1 {{ 1 }} else {{ 0 }} }}]: Sized {{ {method} }} {CALL}"
            ),
            format!(
                "unsafe impl<const N: usize> Disk for Quiet where W: Pick<fn() -> u8, {{ N }}> {{ {method} }} {CALL}"
            ),
        ] {
            let found = findings(&planted(&text), &[quiet("Quiet")]);
            assert_eq!(found, [want], "{text}");
        }
        for text in [
            format!("unsafe impl Disk for Quiet {{ fn other(&self) {{ {method} }} }} {CALL}"),
            format!(
                "unsafe impl Disk for Quiet {{ fn other(&self) {{ if x {{ y() }} }} }} impl Quiet {{ {method} }} {CALL}"
            ),
            format!(
                "unsafe impl Disk for Quiet {{ fn other(&self) {{ stringify! {{ - }} }} }} impl Quiet {{ {method} }} {CALL}"
            ),
        ] {
            let found = findings(&planted(&text), &[quiet("Quiet")]);
            assert_eq!(found, Vec::<String>::new(), "{text}");
        }
    }
}

#[test]
fn a_row_whose_case_file_holds_no_call_fails_the_collecting_check() {
    let own = QUIET;
    for case in [
        "reports::<Quiet>();",
        "unlatched::<Other>();",
        "unlatched::<Quiet::Inner>();",
        "let _ = unlatched::<Quiet>;",
        "let _ = unlatched::<Quiet,>;",
        "unlatched::<Quiet, Other>();",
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
    let row = Row {
        case: "c.rs",
        ..quiet("Quiet")
    };
    let found = findings(&planted(&format!("{own} {CALL}")), &[row]);
    assert_eq!(
        found,
        ["c.rs: no call `unlatched::<Quiet>` for the row of a.rs"]
    );
    for case in [
        "unlatched::<Quiet,>();",
        "unlatched::<Quiet<A>,>();",
        "unlatched::<Quiet<{ 2 > 1 }>>();",
    ] {
        let found = findings(
            &planted(&format!("{own} fn case() {{ {case} }}")),
            &[quiet("Quiet")],
        );
        assert_eq!(found, Vec::<String>::new(), "{case}");
    }
}

#[test]
fn two_implementors_of_one_file_that_share_a_key_fail_the_collecting_check() {
    let sources = planted(PAIR);
    let found = findings(&sources, &[]);
    assert_eq!(found, ["a.rs: two implementors share the key `Pair`"]);
    let found = findings(&sources, &[quiet("Pair<A, B>"), quiet("Pair<A, C>")]);
    assert_eq!(found, Vec::<String>::new());
    let sources = planted(
        "unsafe impl Disk for Pair<fn() -> u8> {} unsafe impl Disk for Pair<Box<dyn Fn() -> u16>> {} fn case() { unlatched::<Pair<fn() -> u8>>(); unlatched::<Pair<Box<dyn Fn() -> u16>>>(); }",
    );
    let rows = [
        quiet("Pair<fn() -> u8>"),
        quiet("Pair<Box<dyn Fn() -> u16>>"),
    ];
    assert_eq!(findings(&sources, &rows), Vec::<String>::new());
    let sources = planted(
        "unsafe impl Disk for Wide<{ 1 << 4 }> {} unsafe impl Disk for Wide<{ 2 > 1 }> {} fn case() { unlatched::<Wide<{ 1 << 4 }>>(); unlatched::<Wide<{ 2 > 1 }>>(); }",
    );
    let rows = [quiet("Wide<{ 1 << 4 }>"), quiet("Wide<{ 2 > 1 }>")];
    assert_eq!(findings(&sources, &rows), Vec::<String>::new());
    let pair = "unsafe impl Disk for Pair {} unsafe impl Disk for Pair<B> {} fn case() { unlatched::<Pair<B>>(); }";
    let rows = [quiet("Pair"), quiet("Pair<B>")];
    let found = findings(&planted(pair), &rows);
    assert_eq!(
        found,
        ["a.rs: no call `unlatched::<Pair>` for the row of a.rs"]
    );
    let sources = planted(&format!("{pair} fn other() {{ unlatched::<Pair>(); }}"));
    assert_eq!(findings(&sources, &rows), Vec::<String>::new());
    let sources = planted(&format!("{QUIET} {QUIET} {CALL}"));
    let found = findings(&sources, &[quiet("Quiet")]);
    let want = [
        "a.rs: the row of `Quiet` names no implementor",
        "a.rs: two implementors share the key `Quiet`",
    ];
    assert_eq!(found, want);
}
