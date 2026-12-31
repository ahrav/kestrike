//! [`reports`] checks that `lost` and a previously obtained loss word agree before and after `fault`. After `stop`
//! returns `Stopped`, it checks that both the original word and a newly obtained word report loss. [`unlatched`]
//! checks the [`Kind::NoLatch`] contract. `Kind::check` names `reports` for latching drivers and wrappers and
//! `unlatched` for `NoLatch`.

use super::sim::{QuiesceMode, SimControl, SimDisk, sim};
use super::{Disk, QuiesceStatus};
use crate::oracle::guard_tests::{ends_in_name, is_identifier, literal_tokens, workspace};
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

/// `fault` must return with the device loss latched in `disk`. Each `stop` call makes one stop attempt.
pub(crate) struct Subject<'a, D> {
    disk: D,
    fault: Box<dyn FnOnce(&mut D) + 'a>,
    stop: Box<dyn FnMut(&mut D) -> QuiesceStatus + 'a>,
}

impl<'a, D: Disk + 'a> Subject<'a, D> {
    pub(crate) fn new(
        disk: D,
        fault: impl FnOnce(&mut D) + 'a,
        stop: impl FnMut(&mut D) -> QuiesceStatus + 'a,
    ) -> Self {
        Self {
            disk,
            fault: Box::new(fault),
            stop: Box::new(stop),
        }
    }

    /// `fault` marks `control`'s simulated device gone even when `disk` wraps that device. `stop` quiesces `disk`
    /// under `QuiesceMode::Reset`.
    pub(crate) fn simulated(disk: D, control: SimControl) -> Self {
        let device = control.clone();
        Self::new(
            disk,
            move |_| device.set_gone(),
            move |disk| {
                control.set_quiesce(QuiesceMode::Reset);
                disk.quiesce()
            },
        )
    }
}

/// `reports` checks two values from `make`. `reports` controls the order of each value's `lost` and `loss_word`
/// calls. On the first value, `lost` and the word from `loss_word` must read clear before `fault`. On the second
/// value, `lost` must read clear before `fault` and must report loss after `fault` before the first `loss_word`
/// call. On each value, the first word must report loss after `fault`. A new word, `lost`, and a word obtained
/// after that `lost` query must then report loss in that order. `stop` must return `Stopped` within four calls, and
/// a word obtained after each `Pending` answer of its first three calls must report loss. The first word and a word
/// obtained after `Stopped` must report loss.
///
/// # Panics
///
/// `reports` panics if a value violates the loss-word contract or its `stop` fails to reach `Stopped` within four
/// calls.
pub(crate) fn reports<'a, D: Disk + 'a>(mut make: impl FnMut() -> Subject<'a, D>) {
    pairs(make(), false);
    pairs(make(), true);
}

/// `query_first` checks that `lost` observes the latched loss independently of `loss_word`.
fn pairs<D: Disk>(subject: Subject<'_, D>, query_first: bool) {
    let Subject {
        mut disk,
        fault,
        mut stop,
    } = subject;
    let disk = &mut disk;
    let word = if query_first {
        assert!(!disk.lost(), "`lost` reads a loss ahead of the fault");
        fault(disk);
        assert!(
            disk.lost(),
            "a loss query ahead of a word read misses the loss"
        );
        disk.loss_word().expect("the loss query withdraws the word")
    } else {
        let word = disk.loss_word().expect("no loss word");
        assert!(!word.is_lost(), "the word reads a loss ahead of the fault");
        assert!(!disk.lost(), "`lost` reads a loss ahead of the fault");
        assert!(
            !word.is_lost(),
            "a loss query sets the word ahead of the fault"
        );
        fault(disk);
        word
    };
    assert!(word.is_lost(), "the word misses the loss");
    let fresh = disk.loss_word().expect("the fault withdraws the word");
    assert!(
        fresh.is_lost(),
        "a word taken behind the fault misses the loss"
    );
    assert!(disk.lost(), "`lost` misses the loss");
    let queried = disk.loss_word().expect("the loss query withdraws the word");
    assert!(
        queried.is_lost(),
        "a word taken behind the loss query misses the loss"
    );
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
    row!(Latching, "device/spdk/hardware_tests/gated/takeover/disk_tests.rs", "Handle"),
    row!(Wrapper, "volume/gate_fixture.rs", "Reserving", "device/loss_pairing.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/cell/cap.rs", "Capped", "device/spdk/hardware_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/relay.rs", "Sampled", "device/spdk/hardware_tests/gated/relay_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/relay.rs", "Relayed", "device/spdk/hardware_tests/gated/relay_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/hold.rs", "HoldAt", "device/spdk/hardware_tests/gated/hold_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/late.rs", "Late", "device/spdk/hardware_tests/gated/late_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/takeover/disk.rs", "Recorder", "device/spdk/hardware_tests/gated/takeover/disk_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/warm_cycle/bootstrap_deadline.rs", "Timing", "device/spdk/hardware_tests/warm_cycle/bootstrap_deadline_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/returned.rs", "Barred", "device/spdk/hardware_tests/gated/returned_tests.rs"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/returned_tests.rs", "Conflicting"),
    row!(Wrapper, "device/sim_tests.rs", "LateStore"),
    row!(Wrapper, "device/disk_contract_control_tests.rs", "Broken"),
    row!(Wrapper, "device/spdk/reach_tests.rs", "Recording<'_>"),
    row!(Wrapper, "device/table_tests.rs", "Recording"),
    row!(Wrapper, "device/table_tests.rs", "Silent"),
    row!(Wrapper, "device/table_charge_tests.rs", "Spent"),
    row!(Wrapper, "device/spdk/hardware_tests/fence_premise/tests/fencing.rs", "Preparing<'_>"),
    row!(Wrapper, "device/spdk/hardware_tests/fence_premise/tests/own_key.rs", "Ordered"),
    // Outside the storage tree: the soak's release and the owner's lent driver of the host-pair cases.
    Row { kind: Kind::Wrapper, file: "crates/kestrike/src/soak/release.rs", ty: "Releasing", case: "crates/kestrike/src/soak/release_tests.rs" },
    Row { kind: Kind::Wrapper, file: "crates/kestrike/src/net/host_pair_tests/lent.rs", ty: "Lent", case: "crates/kestrike/src/net/host_pair_tests/lent.rs" },
    row!(NoLatch, "device/spdk/hardware_tests/cell/shape.rs", "Dry", "device/spdk/hardware_tests.rs"),
    row!(NoLatch, "device/spdk/hardware_tests/gated/hold_tests.rs", "Unwinding"),
    row!(Wrapper, "device/spdk/hardware_tests/gated/late_completion/count.rs", "Timed", "device/spdk/hardware_tests/gated/late_completion_tests.rs"),
    row!(NoLatch, "device/spdk/hardware_tests/gated/late_completion_tests.rs", "Scripted"),
    row!(NoLatch, "device/table_charge_tests.rs", "Reserving"),
    row!(NoLatch, "device/refused_report_bytes_tests.rs", "Reporting"),
    row!(NoLatch, "device/reserved_completion_tests.rs", "Scripted"),
    row!(NoLatch, "device/table_tests.rs", "Panics"),
    row!(NoLatch, "device/table_tests.rs", "Services"),
    row!(NoLatch, "device/table_tests.rs", "Reports"),
    row!(NoLatch, "device/table_tests.rs", "Declares"),
];

/// `path` names the type after `Disk for`, `full` includes its generic arguments, and `defines` records whether the
/// `impl` body defines `fn lost` or `fn loss_word`.
struct Implementor<'t> {
    path: Vec<&'t str>,
    full: Vec<&'t str>,
    defines: bool,
    /// `concrete` marks a header where `impl` immediately precedes the trait path, so the header declares no
    /// generic parameters.
    concrete: bool,
}

fn raw(token: &str) -> bool {
    token.strip_prefix("r#").is_some_and(is_identifier)
}

fn is_name(token: &str) -> bool {
    is_identifier(token) || raw(token)
}

fn names(tokens: &[&str]) -> bool {
    ends_in_name(tokens) || tokens.last().is_some_and(|last| raw(last))
}

fn invokes(ahead: &[&str], rest: &[&str]) -> bool {
    matches!(rest, ["!", "(" | "[" | "{", ..]) && names(ahead)
}

fn implementors(text: &str) -> Vec<Implementor<'_>> {
    if !text.contains("Disk") {
        return Vec::new();
    }
    let tokens = spelled(text);
    let mut found = Vec::new();
    for at in 0..tokens.len() {
        let ty = match &tokens[at..] {
            ["Disk" | "r#Disk", "for", _, ..] => at + 2,
            ["Disk" | "r#Disk", "<", ">", "for", _, ..] => at + 4,
            _ => continue,
        };
        let mut head = at;
        while head > 1 && tokens[head - 1] == "::" && names(&tokens[..head - 1]) {
            head -= 2;
        }
        head -= usize::from(tokens[..head].ends_with(&["::"]));
        let concrete = tokens[..head].ends_with(&["impl"]);
        let (end, close) = if is_name(tokens[ty]) {
            let mut end = ty + 1;
            while tokens.get(end) == Some(&"::") && tokens.get(end + 1).is_some_and(|t| is_name(t))
            {
                end += 2;
            }
            match tokens.get(end) {
                Some(&"<") => (end, angle_end(&tokens, end)),
                Some(&"!") => {
                    let input = bracket_end(&tokens, end + 1);
                    (input, input)
                }
                _ => (end, end),
            }
        } else {
            let end = outer(&tokens, ty, |t| matches!(t, "{" | "where"));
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
                    defines |= matches!(
                        tokens.get(i + 1),
                        Some(&("lost" | "loss_word" | "r#lost" | "r#loss_word"))
                    );
                }
                _ => {}
            }
        }
        found.push(Implementor {
            path: tokens[ty..end].to_vec(),
            full: tokens[ty..close].to_vec(),
            defines,
            concrete,
        });
    }
    found
}

/// `outer` returns the index of the first token at or after `from` that `stop` accepts, skipping each `<>`, `()`,
/// `[]` and `{}` group the scan opens, or `tokens.len()` if the scan exhausts `tokens`.
/// When `!` follows a name and precedes a `()`, `[]`, or `{}` group, `outer` resumes scanning after the group's
/// closing token.
fn outer(tokens: &[&str], from: usize, stop: impl Fn(&str) -> bool) -> usize {
    let mut at = from;
    while at < tokens.len() {
        if invokes(&tokens[..at], &tokens[at..]) {
            at = bracket_end(tokens, at + 1);
            continue;
        }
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

/// `calls` matches a call of `check` whose type argument is `ty`, with `check` as a bare name or directly after
/// `loss_pairing::`. When `exact` is false, the type argument may follow `ty` with one generic argument list.
/// When `!` follows a name and precedes a `()`, `[]`, or `{}` group, `calls` resumes scanning after the group's
/// closing token.
fn calls(found: &[&str], check: &str, ty: &[&str], exact: bool) -> bool {
    let mut at = 0;
    while at < found.len() {
        let ahead = &found[..at];
        if invokes(ahead, &found[at..]) {
            at = bracket_end(found, at + 1);
            continue;
        }
        let other = ahead.ends_with(&["."])
            || (ahead.ends_with(&["::"]) && !ahead.ends_with(&["loss_pairing", "::"]));
        if !other && found[at..].starts_with(&[check, "<"]) && found[at + 2..].starts_with(ty) {
            let mut next = at + 2 + ty.len();
            if !exact && found.get(next) == Some(&"<") {
                next = angle_end(found, next);
            }
            next += usize::from(found.get(next) == Some(&","));
            if found[next..].starts_with(&[">", "("]) {
                return true;
            }
        }
        at += 1;
    }
    false
}

fn spelled(source: &str) -> Vec<&str> {
    let mut tokens = literal_tokens(source);
    let (mut kept, mut input) = (0, 0);
    for at in 0..tokens.len() {
        if at >= input && invokes(&tokens[..kept], &tokens[at..]) {
            input = bracket_end(&tokens, at + 1);
        }
        if at < input || !tokens[at..].starts_with(&["::", "<"]) {
            tokens[kept] = tokens[at];
            kept += 1;
        }
    }
    tokens.truncate(kept);
    tokens
}

impl Row {
    fn keyed(&self, file: &str, key: &[&str]) -> bool {
        self.file == file && spelled(self.ty) == key
    }
}

fn row_of<'r>(rows: &'r [Row], file: &str, key: &[&str]) -> Option<&'r Row> {
    rows.iter().find(|row| row.keyed(file, key))
}

/// `findings` checks that each `Disk` implementor matches at least one row and each row matches an implementor by
/// `(row.file, row.ty)`.
fn findings(sources: &[(String, String)], rows: &[Row]) -> Vec<String> {
    let mut out = Vec::new();
    let mut keys: Vec<(&str, Vec<&str>, bool, bool)> = Vec::new();
    for (file, text) in sources {
        let found = implementors(text);
        for one in &found {
            let same_path = found.iter().filter(|other| other.path == one.path).count();
            let same_full = found.iter().filter(|other| other.full == one.full).count();
            let (key, exact) = match (same_path, same_full) {
                (1, _) if !one.concrete => (&one.path, false),
                (1, _) => (&one.full, true),
                (_, 1) if row_of(rows, file, &one.full).is_some() => (&one.full, true),
                _ => {
                    let path = one.path.join(" ");
                    out.push(format!("{file}: two implementors share the key `{path}`"));
                    continue;
                }
            };
            if row_of(rows, file, key).is_none() {
                let key = key.join(" ");
                out.push(format!(
                    "{file}: `{key}` implements `Disk` and holds no row"
                ));
            }
            keys.push((file, key.clone(), one.defines, exact));
        }
    }
    let mut cases: Vec<(&str, Vec<&str>)> = Vec::new();
    for row in rows {
        if !cases.iter().any(|(case, _)| *case == row.case) {
            let text = sources.iter().find(|(at, _)| at == row.case);
            cases.push((
                row.case,
                text.map_or_else(Vec::new, |(_, text)| spelled(text)),
            ));
        }
    }
    for row in rows {
        let (kind, file, ty, case) = (row.kind, row.file, row.ty, row.case);
        let (key, check) = (spelled(ty), kind.check());
        if rows.iter().filter(|other| other.keyed(file, &key)).count() > 1 {
            out.push(format!("{file}: the row of `{ty}` stands twice"));
        }
        let shares =
            |other: &&Row| other.file != file && other.case == case && other.kind.check() == check;
        if rows
            .iter()
            .filter(shares)
            .any(|other| spelled(other.ty) == key)
        {
            out.push(format!(
                "{case}: the rows of `{ty}` in two files share the call `{check}::<{ty}>`"
            ));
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
        let found = cases
            .iter()
            .find(|(at, _)| *at == case)
            .map_or(&[][..], |(_, found)| &found[..]);
        if !calls(found, check, &key, exact) {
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
    reports::<SimDisk>(|| {
        let (disk, control) = sim(super::sim_tests::config(37, super::sim::Mode::Direct));
        Subject::simulated(disk, control)
    });
}

#[test]
fn the_reservation_double_forwards_its_simulated_device_s_loss_and_word() {
    reports::<Reserving>(|| {
        let (disk, control) = sim(super::sim_tests::config(37, super::sim::Mode::Direct));
        Subject::simulated(reserving(disk).0, control)
    });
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
        "unsafe impl Disk for Stray {} unsafe impl<D: Disk> Disk for &mut D where D: Disk {} unsafe impl<T: X> Disk for <T as X>::Y {} unsafe impl Disk for m::Quiet {} unsafe impl r#Disk for Raw {} unsafe impl Disk for m::r#type {} unsafe impl Disk for Quiet! { Other } {}",
    );
    let found = findings(&sources, &[]);
    let want = [
        "a.rs: `& mut D` implements `Disk` and holds no row",
        "a.rs: `< T as X > :: Y` implements `Disk` and holds no row",
        "a.rs: `Quiet ! { Other }` implements `Disk` and holds no row",
        "a.rs: `Raw` implements `Disk` and holds no row",
        "a.rs: `Stray` implements `Disk` and holds no row",
        "a.rs: `m :: Quiet` implements `Disk` and holds no row",
        "a.rs: `m :: r#type` implements `Disk` and holds no row",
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
    let sources = planted(
        "unsafe impl Disk for Slot<{ N as usize }> {} unsafe impl Disk for Slot<0> {} fn case() { unlatched::<Slot<{ Nasusize }>>(); unlatched::<Slot<0>>(); }",
    );
    let found = findings(&sources, &[quiet("Slot<{ Nasusize }>"), quiet("Slot<0>")]);
    let want = [
        "a.rs: the row of `Slot<{ Nasusize }>` names no implementor",
        "a.rs: two implementors share the key `Slot`",
    ];
    assert_eq!(found, want);
    let sources = planted(
        "unsafe impl Disk for Quiet! { Other } {} unsafe impl Disk for self::Quiet {} fn case() { unlatched::<Quiet>(); unlatched::<self::Quiet>(); }",
    );
    let found = findings(&sources, &[quiet("Quiet"), quiet("self::Quiet")]);
    let want = [
        "a.rs: `Quiet ! { Other }` implements `Disk` and holds no row",
        "a.rs: the row of `Quiet` names no implementor",
    ];
    assert_eq!(found, want);
}

#[test]
fn a_no_latch_row_whose_impl_defines_lost_fails_the_collecting_check() {
    let want = "a.rs: the no-latch row of `Quiet` defines `fn lost` or `fn loss_word`";
    for method in [
        "fn lost(&self) -> bool { true }",
        "fn loss_word(&self) -> Option<W> { None }",
        "fn r#lost(&self) -> bool { true }",
        "fn r#loss_word(&self) -> Option<W> { None }",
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
        "unlatched::<Quiet<A>>();",
        "q.unlatched::<Quiet>();",
        "other::unlatched::<Quiet>();",
        "Other::unlatched::<Quiet>(&q);",
        "stringify!(unlatched::<Quiet>());",
        "stringify! { unlatched<Quiet>() };",
        "let Wrap::unlatched::<Quiet>(x) = y;",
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
    for (own, case) in [
        (own, "unlatched::<Quiet,>();"),
        (own, "loss_pairing::unlatched::<Quiet>();"),
        (own, "super::loss_pairing::unlatched::<Quiet>();"),
        (
            "unsafe impl<T> Disk for Quiet<T> {}",
            "unlatched::<Quiet<A>,>();",
        ),
        (
            "unsafe impl<const B: bool> Disk for Quiet<B> {}",
            "unlatched::<Quiet<{ 2 > 1 }>>();",
        ),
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

#[test]
fn an_implementor_written_with_an_empty_trait_argument_list_fails_the_collecting_check() {
    for header in ["Disk<>", "Disk::<>", "Disk < >"] {
        let sources = planted(&format!("unsafe impl {header} for Stray {{}}"));
        let found = findings(&sources, &[]);
        assert_eq!(
            found,
            ["a.rs: `Stray` implements `Disk` and holds no row"],
            "{header}"
        );
    }
    let sources = planted(&format!("unsafe impl Disk<> for Quiet {{}} {CALL}"));
    assert_eq!(findings(&sources, &[quiet("Quiet")]), Vec::<String>::new());
}

#[test]
fn a_turbofish_implementor_whose_arguments_no_row_names_fails_the_collecting_check() {
    let sources = planted(
        "unsafe impl Disk for Wide::<u16> {} unsafe impl Disk for Wide<u8> {} fn case() { unlatched::<Wide>(); unlatched::<Wide<u8>>(); }",
    );
    let found = findings(&sources, &[quiet("Wide"), quiet("Wide<u8>")]);
    let want = [
        "a.rs: the row of `Wide` names no implementor",
        "a.rs: two implementors share the key `Wide`",
    ];
    assert_eq!(found, want);
    let sources = planted(
        "unsafe impl Disk for Pair::<u8> {} unsafe impl Disk for Pair::<Box::<u16>> {} fn case() { unlatched::<Pair::<u8>>(); unlatched::<Pair<Box<u16>>>(); }",
    );
    let rows = [quiet("Pair::<u8>"), quiet("Pair<Box::<u16>>")];
    assert_eq!(findings(&sources, &rows), Vec::<String>::new());
    let rows = [quiet("Pair<u8>"), quiet("Pair::<Box<u16>>")];
    assert_eq!(findings(&sources, &rows), Vec::<String>::new());
    let found = findings(&sources, &[quiet("Pair<u8>"), quiet("Pair::<u8>")]);
    let want = [
        "a.rs: the row of `Pair::<u8>` stands twice",
        "a.rs: the row of `Pair<u8>` stands twice",
        "a.rs: two implementors share the key `Pair`",
    ];
    assert_eq!(found, want);
    let sources =
        planted("unsafe impl Disk for Quiet::<A> {} fn case() { unlatched::<Quiet::<A>>(); }");
    assert_eq!(
        findings(&sources, &[quiet("Quiet<A>")]),
        Vec::<String>::new()
    );
    let sources =
        planted("unsafe impl<A> Disk for Quiet::<A> {} fn case() { unlatched::<Quiet::<A>>(); }");
    assert_eq!(findings(&sources, &[quiet("Quiet")]), Vec::<String>::new());
    let sources = planted(
        "unsafe impl Disk for Pair<u8> {} unsafe impl Disk for Pair<u16> {} fn case() { unlatched::<Pair<u8>::<u16>>(); unlatched::<Pair<u16>>(); }",
    );
    let found = findings(&sources, &[quiet("Pair<u8>"), quiet("Pair<u16>")]);
    assert_eq!(
        found,
        ["a.rs: no call `unlatched::<Pair<u8>>` for the row of a.rs"]
    );
    let own = "Slot<{ width!(T<U>) }>";
    let source = |call: &str| {
        planted(&format!(
            "unsafe impl Disk for {own} {{}} unsafe impl Disk for Slot<0> {{}} fn case() {{ unlatched::<{call}>(); unlatched::<Slot<0>>(); }}"
        ))
    };
    let rows = [quiet(own), quiet("Slot<0>")];
    let found = findings(&source("Slot<{ width!(T::<U>) }>"), &rows);
    let want = format!("a.rs: no call `unlatched::<{own}>` for the row of a.rs");
    assert_eq!(found, [want]);
    assert_eq!(findings(&source(own), &rows), Vec::<String>::new());
}

#[test]
fn rows_of_two_files_that_one_call_serves_fail_the_collecting_check() {
    let sources = |a: &str, b: &str, case: &str| {
        [("a.rs", a), ("b.rs", b), ("c.rs", case)]
            .map(|(file, text)| (file.to_owned(), text.to_owned()))
            .to_vec()
    };
    let row = |file, ty| Row {
        file,
        case: "c.rs",
        ..quiet(ty)
    };
    let (a, b) = (
        "unsafe impl Disk for Pair<u8> {}",
        "unsafe impl Disk for Pair<u16> {}",
    );
    let one = "fn case() { unlatched::<Pair<u8>>(); }";
    let found = findings(
        &sources(a, b, one),
        &[row("a.rs", "Pair"), row("b.rs", "Pair")],
    );
    let want = [
        "a.rs: `Pair < u8 >` implements `Disk` and holds no row",
        "a.rs: the row of `Pair` names no implementor",
        "b.rs: `Pair < u16 >` implements `Disk` and holds no row",
        "b.rs: the row of `Pair` names no implementor",
        "c.rs: the rows of `Pair` in two files share the call `unlatched::<Pair>`",
    ];
    assert_eq!(found, want);
    let rows = [row("a.rs", "Pair<u8>"), row("b.rs", "Pair<u16>")];
    let found = findings(&sources(a, b, one), &rows);
    assert_eq!(
        found,
        ["c.rs: no call `unlatched::<Pair<u16>>` for the row of b.rs"]
    );
    let both = "fn case() { unlatched::<Pair<u8>>(); unlatched::<Pair<u16>>(); }";
    assert_eq!(findings(&sources(a, b, both), &rows), Vec::<String>::new());
    let (a, b) = (
        "unsafe impl<T> Disk for Pair<T, u8> {}",
        "unsafe impl<T> Disk for Pair<T, u16> {}",
    );
    let one = "fn case() { unlatched::<Pair<A, u8>>(); }";
    let found = findings(
        &sources(a, b, one),
        &[row("a.rs", "Pair"), row("b.rs", "Pair")],
    );
    assert_eq!(
        found,
        ["c.rs: the rows of `Pair` in two files share the call `unlatched::<Pair>`"]
    );
}

#[test]
fn a_no_latch_row_whose_impl_defines_lost_behind_a_braced_type_macro_fails_the_collecting_check() {
    for method in [
        "fn lost(&self) -> bool { true }",
        "fn loss_word(&self) -> Option<W> { None }",
    ] {
        for (ty, header) in [
            ("Quiet", "Quiet where m! {}: Sized"),
            ("Quiet", "Quiet where m! { - }: Sized"),
            ("Quiet", "Quiet where W: Pick<m! { > }>, n! { { } }: Sized"),
            ("Quiet", "Quiet where F: Fn() -> !"),
            ("Quiet", "Quiet where r#type! {}: Sized"),
            ("Quiet", "Quiet where r#match! { - }: Sized"),
            ("!", "!"),
            ("m! { u8 }", "m! { u8 }"),
            ("&m!{u8}", "&m! { u8 }"),
        ] {
            let text = format!(
                "unsafe impl Disk for {header} {{ {method} }} fn case() {{ unlatched::<{ty}>(); }}"
            );
            let found = findings(&planted(&text), &[quiet(ty)]);
            let want =
                format!("a.rs: the no-latch row of `{ty}` defines `fn lost` or `fn loss_word`");
            assert_eq!(found, [want], "{text}");
        }
        let text = format!(
            "unsafe impl Disk for Quiet where m! {{ {method} }}: Sized {{ }} impl Quiet {{ {method} }} {CALL}"
        );
        let found = findings(&planted(&text), &[quiet("Quiet")]);
        assert_eq!(found, Vec::<String>::new(), "{text}");
    }
}

#[test]
fn a_row_whose_case_file_calls_another_literal_fails_the_collecting_check() {
    for (own, other, call) in [
        ("Pair<'a'>", "Pair<B>", "Pair<'b'>"),
        ("Pair<'a'>", "Pair<'b'>", "Pair<'c'>"),
        ("Pair<b'a'>", "Pair<'a'>", "Pair<b'b'>"),
        ("Wide<{ \"a\".len() }>", "Wide<0>", "Wide<{ \"\".len() }>"),
        (
            "Wide<{ r\"a\".len() }>",
            "Wide<0>",
            "Wide<{ r\"b\".len() }>",
        ),
        ("Pair<{ 'a' < 'b' }>", "Pair<false>", "Pair<{ 'c' < 'b' }>"),
        ("Wide<{ !r#true }>", "Wide<0>", "Wide<{ !true }>"),
    ] {
        let rows = [quiet(own), quiet(other)];
        let source = |call: &str| {
            planted(&format!(
                "unsafe impl Disk for {own} {{}} unsafe impl Disk for {other} {{}} fn case() {{ unlatched::<{call}>(); unlatched::<{other}>(); }}"
            ))
        };
        let found = findings(&source(call), &rows);
        let want = format!("a.rs: no call `unlatched::<{own}>` for the row of a.rs");
        assert_eq!(found, [want], "{call}");
        assert_eq!(findings(&source(own), &rows), Vec::<String>::new(), "{own}");
    }
}
