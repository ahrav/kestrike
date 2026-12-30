//! The library case scans the cache crate's Rust sources with [`scan::library`]. It compares only
//! starts from sources outside [`CELL`] against [`LEFT`].

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::rows::START_FORM;
use super::scan::{self, Start};
use super::{CELL, cell, library, walk};

/// A row holds a source's path relative to the library's sources, a token, the count of
/// uncredited starts of that token in the source, and the reason for them.
type Row = (&'static str, &'static str, usize, &'static str);

type Found = Vec<(String, Start)>;

const BIND_TOOL: &str = "a case of the bind tool's own test executable, where no case of the \
    library runs";
const WORKER: &str = "the simulation worker, the root of the test executable `sim_worker`, which \
    takes no harness and runs no case of the cell";
const INCLUDED: &str = "the file it names is a Rust source under the library's directory, which \
    the walk reads";
const SPAWNER: &str = "the spawner's own module, which the spawner's case holds to its imports \
    and its one guarded start";
const GUARD: &str = "takes the guard, reads the count it guards and frees it in one statement";
const SHARED: &str = "`unshare(CLONE_FS)` leaves the thread on the process's descriptor table";
const OWN_START: &str = "calls `SysfsKernel::spawn` of this file, whose start has its own row";
const FILTER: &str = "names the call's number in a row of a seccomp filter and makes no call \
    with it";
const BINDING: &str = "a binding of the case named `fork`, which starts no process";
const DECLARED: &str = "an `extern` declaration of a C function that starts no process";
const SIM_FORK: &str = "calls `spawn` of `sim/fork.rs`, whose fork has its own row";
const OWN_TABLE: &str = "`CLOSE_RANGE_UNSHARE` gives the thread a descriptor table of its own \
    and closes every descriptor above 2 in it in the one call";
const THREADS: &str = "names a thread's start as a function value in the determinism lint's \
    plants";
const KEPT: &str = "imports `Kept` and `forget_payload`, which keep a thread's handle and start \
    no process";

const LEFT: &[Row] = &[
    ("bin/kestrike-bind.rs", ".spawn()", 2, BIND_TOOL),
    (
        "bind/fixture.rs",
        "spawn_quiet",
        1,
        "the guard's own definition",
    ),
    ("bind/fixture.rs", "unshare", 1, SHARED),
    ("bind/fixture_tests.rs", "spawn_quiet", 2, GUARD),
    (
        "bind/fixture_tests.rs",
        "syscall",
        1,
        "passes `SYS_pidfd_send_signal` through a binding of its number; the call starts no \
         process",
    ),
    (
        "bind/host.rs",
        ".spawn()",
        2,
        "production code: the bind tool starts each tool of the host in `spawn`, and in \
         `spawn_holding` a tool that keeps the caller's open file. The scan reads no caller of \
         either; `stand_ins` of `interrupted_listing_tests.rs` starts through the first under \
         the guard, `Torn::start` of that file starts through it in the one-case child of each \
         case that reads a listing again, and the two cases of `route_step_lock_tests.rs` that \
         start through the second run in a one-case child. The namespace cases of \
         `network_tests.rs` reach it where a route is replayed, in the one-case child that \
         `spawn_namespace` starts. The ignored release case of `group_hardware_tests.rs` \
         reaches it where its binding holds an ENI with routes to replay, alone in its process \
         where the hardware lane or the module's documented command runs it",
    ),
    ("bind/host.rs", "spawn", 3, OWN_START),
    (
        "bind/host.rs",
        "status",
        1,
        "`group::status` reads a VFIO group's flags and starts no process",
    ),
    ("bind/identity_tests.rs", "SYS_clone", 1, FILTER),
    ("bind/identity_tests.rs", "SYS_clone3", 1, FILTER),
    ("bind/identity_tests.rs", "fork", 2, BINDING),
    ("bind/joined_threads_tests.rs", "SYS_clone", 1, FILTER),
    ("bind/joined_threads_tests.rs", "SYS_clone3", 1, FILTER),
    ("bind/lock.rs", "kept_threads", 1, KEPT),
    (
        "bind/supervise/child.rs",
        ".spawn()",
        1,
        "production code: the supervising shell starts its one child in `launch`. The scan \
         reads no caller of it; each case of `supervise/tests.rs` that launches runs in a \
         one-case child",
    ),
    (
        "bind/supervise/exercise.rs",
        ".spawn()",
        1,
        "production code: `ran` starts the bind command that a lab exercise's start is \
         given, and no case of the cell. The scan reads no caller of it; the one case of \
         `supervise/tests.rs` that runs a command through it runs in a one-case child",
    ),
    (
        "bind/tool.rs",
        "syscall",
        1,
        "production code: `raw` makes the call whose number its caller passes, and the scan \
         reads a start's `SYS_` name where a caller writes it",
    ),
    ("bind/walk.rs", "unshare", 1, SHARED),
    ("bind/walk/task_change_tests.rs", "fork", 6, BINDING),
    ("cell_unit.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    ("exact_child.rs", "kept_threads", 3, SPAWNER),
    ("exact_child.rs", "struct ExactChild", 1, SPAWNER),
    ("exact_child_tests.rs", "SYS_clone3", 1, FILTER),
    (
        "failover/detect_route_replay_tests.rs",
        "path = \"../restart/mod.rs\"",
        1,
        INCLUDED,
    ),
    (
        "failover/report/status/build.rs",
        "path = \"../status_build_tests.rs\"",
        1,
        INCLUDED,
    ),
    (
        "failover/report/status/mod.rs",
        "path = \"../status_tests.rs\"",
        1,
        INCLUDED,
    ),
    (
        "failover/rollout/mod.rs",
        "path = \"../rollout_tests/mod.rs\"",
        1,
        INCLUDED,
    ),
    (
        "failover/rollout_tests/gate.rs",
        "type Command",
        1,
        "`Command` is the rollout's command type here, and the alias is of a function that \
         returns one",
    ),
    (
        "failover/zone_loop/mod.rs",
        "path = \"../zone_loop_tests/mod.rs\"",
        1,
        INCLUDED,
    ),
    ("failover_unit.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    ("host/config_tests.rs", "SYS_close_range", 1, OWN_TABLE),
    ("host/config_tests.rs", "syscall", 1, OWN_TABLE),
    ("lib.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    ("mod.rs", "mod exact_child", 1, SPAWNER),
    ("native/env.rs", "__fpending", 1, DECLARED),
    ("native/env.rs", "flockfile", 1, DECLARED),
    ("native/env.rs", "funlockfile", 1, DECLARED),
    ("native/env_init_tests.rs", "spdk_log", 1, DECLARED),
    ("native/env_tests.rs", "flockfile", 1, DECLARED),
    ("native/env_tests.rs", "ftrylockfile", 1, DECLARED),
    ("native/env_tests.rs", "funlockfile", 1, DECLARED),
    ("native/handoff.rs", "kept_threads", 1, KEPT),
    (
        "native/hosted.rs",
        ".status()",
        1,
        "production code: the hosted launcher's stop step runs its operator's words",
    ),
    ("native/hosted.rs", "kept_threads", 1, KEPT),
    ("native/hosted/words.rs", "kept_threads", 1, KEPT),
    ("native/log.rs", "fopencookie", 1, DECLARED),
    (
        "native/pin_tests.rs",
        ".output()",
        1,
        "the ignored privileged case of the pin reads the boot's lines through `dmesg`, alone \
         in its process where its documented command runs it by its exact name",
    ),
    (
        "native/pin_tests.rs",
        ".status()",
        1,
        "the two ignored privileged cases of the pin set a card's rings through `ethtool`, each \
         alone in its process where its documented command runs it by its exact name",
    ),
    ("native/pin_tests.rs", "rte_malloc", 1, DECLARED),
    (
        "net/geometry.rs",
        "include!(\"geometry_kani_bands.rs\")",
        1,
        INCLUDED,
    ),
    ("net/world_tests/branch.rs", "spawn", 1, SIM_FORK),
    ("net/world_tests/suffix.rs", "spawn", 1, SIM_FORK),
    ("net_unit.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    (
        "sim/fork.rs",
        "SYS_close_range",
        1,
        "the forked child closes its own descriptors above its report with no flag, so the call \
         copies no table",
    ),
    (
        "sim/fork.rs",
        "fork",
        1,
        "the simulation's fork, which `eligible` admits in a process of one thread alone",
    ),
    ("sim/fork_tests.rs", "SYS_close_range", 2, FILTER),
    (
        "sim/fuzz.rs",
        "LLVMFuzzerRunDriver",
        1,
        "an `extern` declaration of libFuzzer's driver, which the fuzz executable calls",
    ),
    ("sim/lint_tests.rs", "spawn", 2, THREADS),
    (
        "storage/record/layout.rs",
        "include!(\"layout_kani_bands.rs\")",
        1,
        INCLUDED,
    ),
    (
        "storage/volume/read.rs",
        "include!(\"read_kani_bands.rs\")",
        1,
        INCLUDED,
    ),
    ("storage_unit.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    ("worker.rs", ".output()", 11, WORKER),
    ("worker.rs", ".spawn()", 2, WORKER),
    ("worker.rs", "include!(\"mod.rs\")", 1, INCLUDED),
    ("worker.rs", "include!(\"worker_contract.rs\")", 1, INCLUDED),
];

/// `surveyed` returns the name of each source under `directory` and the [`scan::library`] starts
/// of the sources outside [`CELL`], both in [`walk`] order. The calling thread reads the sources.
/// At most one scoped thread per available processor scans them, each taking the next unscanned
/// source in turn. `surveyed` reports the first scan error in [`walk`] order.
fn surveyed(directory: &Path) -> Result<(Vec<String>, Found), String> {
    let mut sources = Vec::new();
    walk(directory, directory, &mut |named, text| {
        let text = (!named.starts_with(CELL)).then(|| text.to_owned());
        sources.push((named.to_owned(), text));
        Ok(())
    })?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let scanned = || {
        let mut read = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            match sources.get(at) {
                Some((_, Some(text))) => read.push((at, scan::library(text))),
                Some((_, None)) => {}
                None => return read,
            }
        }
    };
    let mut read: Vec<(usize, Result<Vec<Start>, String>)> = std::thread::scope(|scope| {
        let running: Vec<_> = (0..threads.min(sources.len()))
            .map(|_| scope.spawn(scanned))
            .collect();
        let joined = running.into_iter().map(|part| part.join());
        joined
            .flat_map(|part| part.unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    read.sort_by_key(|(at, _)| *at);
    let mut found = Vec::new();
    for (at, read) in read {
        let named = &sources[at].0;
        let read = read.map_err(|error| format!("{named}:{error}"))?;
        found.extend(read.into_iter().map(|start| (named.clone(), start)));
    }
    let names = sources.into_iter().map(|(named, _)| named).collect();
    Ok((names, found))
}

/// `left` groups the uncredited starts of `found` by source and token. It passes when each group
/// has exactly one row with the group's count and each row has a group. A row with an empty
/// reason fails.
fn left(found: &[(String, Start)], rows: &[Row]) -> Result<(), String> {
    let mut groups: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for (path, start) in found {
        if start.credit.is_none() {
            let group = groups.entry((path, &start.token)).or_default();
            group.push(start.line);
        }
    }
    let mut differing = Vec::new();
    for (at, (path, token, count, reason)) in rows.iter().enumerate() {
        let mut earlier = rows[..at].iter();
        if earlier.any(|row| (row.0, row.1) == (*path, *token)) {
            differing.push(format!("{path} {token}: a second row"));
            continue;
        }
        if reason.is_empty() {
            differing.push(format!("{path} {token}: a row with no reason"));
        }
        match groups.remove(&(*path, *token)) {
            Some(lines) if lines.len() == *count => {}
            Some(lines) => differing.push(format!(
                "{path} {token}: {} starts at lines {lines:?}, and the row holds {count}",
                lines.len()
            )),
            None => differing.push(format!(
                "{path} {token}: no start, and the row holds {count}"
            )),
        }
    }
    for ((path, token), lines) in groups {
        differing.push(format!(
            "{path} {token}: no row for the starts at lines {lines:?}"
        ));
    }
    if differing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "uncredited starts differ from LEFT: {differing:#?}"
    ))
}

fn included(path: &str, token: &str) -> Option<String> {
    let quoted = |rest: &str, close: &str| rest.strip_suffix(close).map(str::to_owned);
    let include = token.strip_prefix("include!(\"");
    let include = include.and_then(|rest| quoted(rest, "\")"));
    let attribute = token.strip_prefix("path = \"");
    let file = include.or_else(|| attribute.and_then(|rest| quoted(rest, "\"")))?;
    let mut steps: Vec<&str> = path.split('/').collect();
    steps.pop();
    for step in file.split('/') {
        match step {
            "" | "." => return None,
            ".." => drop(steps.pop()?),
            step => steps.push(step),
        }
    }
    Some(steps.join("/"))
}

fn unread(rows: &[Row], names: &[String]) -> Vec<String> {
    let unread = |row: &&Row| {
        let named = included(row.0, row.1);
        row.3 == INCLUDED && !named.is_some_and(|named| names.contains(&named))
    };
    let rows = rows.iter().filter(unread);
    rows.map(|row| format!("{} {}", row.0, row.1)).collect()
}

#[test]
fn every_process_start_in_the_library_s_sources_outside_the_cell_has_its_credit_or_its_row() {
    assert_eq!(
        library().join(CELL),
        cell(),
        "the directory this case leaves out is the one the cell's case reads"
    );
    let (names, found) = surveyed(&library()).unwrap_or_else(|error| panic!("{error}"));
    left(&found, LEFT).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(unread(LEFT, &names), Vec::<String>::new());
}

type Read = &'static [(usize, &'static str, Option<&'static str>)];

const SPAWNED: Option<&str> = Some("crate::exact_child");
const CHILD: Option<&str> = Some("child_only");

const READINGS: [(&str, Read, Read); 32] = [
    (
        "fn f(report: &Report) {\n    report.status();\n    Event::status(&report);\n}\n",
        &[(2, ".status()", None), (3, "status", None)],
        &[],
    ),
    (
        "use std::process::Command;\nfn f(c: &mut Command) {\n    c.status();\n    Command::status(c);\n}\n",
        &[(3, ".status()", None), (4, "status", None)],
        &[(3, ".status()", None), (4, "status", None)],
    ),
    (
        "use std::process::{Stdio};\nfn f() {\n    c.output();\n}\n",
        &[(3, ".output()", None)],
        &[(3, ".output()", None)],
    ),
    (
        "use std::process as p;\nfn f() {\n    c.spawn();\n}\n",
        &[(3, ".spawn()", None)],
        &[(3, ".spawn()", None)],
    ),
    (
        "use std::process::*;\nfn f() {\n    c.status();\n}\n",
        &[(3, ".status()", None)],
        &[(3, ".status()", None)],
    ),
    (
        "use crate::rollout::Command;\nfn f(gate: &Gate) -> Command {\n    gate.status()\n}\n",
        &[(3, ".status()", None)],
        &[],
    ),
    (
        "use std::process;\nfn f() {\n    process::exit(c.status());\n}\n",
        &[(3, ".status()", None)],
        &[],
    ),
    (
        "fn f(world: &World) {\n    world.fork();\n    waiting.unshare(slot);\n}\n",
        &[(2, "fork", None), (3, "unshare", None)],
        &[],
    ),
    (
        "fn f() {\n    for _ in 0..fork() {}\n}\n",
        &[(2, "fork", None)],
        &[(2, "fork", None)],
    ),
    (
        "fn fork() {}\nmod unshare;\nfn f() {\n    fork::spawn(deadline);\n}\n",
        &[
            (1, "fork", None),
            (2, "unshare", None),
            (4, "fork", None),
            (4, "spawn", None),
        ],
        &[(4, "spawn", None)],
    ),
    (
        "unsafe extern \"C\" {\n    fn fork() -> i32;\n}\n",
        &[(2, "fork", None)],
        &[(2, "fork", None)],
    ),
    (
        "use libc::fork;\nfn f() {\n    unsafe { libc::fork() };\n    fork();\n    let fork = 1;\n}\n",
        &[
            (1, "fork", None),
            (3, "fork", None),
            (4, "fork", None),
            (5, "fork", None),
        ],
        &[
            (1, "fork", None),
            (3, "fork", None),
            (4, "fork", None),
            (5, "fork", None),
        ],
    ),
    (
        "use kept_threads::Kept;\nfn f() {\n    kept_threads::forget_payload(x);\n    kept_threads::child::run(ID, D, body);\n}\n",
        &[
            (1, "kept_threads", None),
            (3, "kept_threads", None),
            (4, "kept_threads", None),
        ],
        &[(4, "kept_threads", None)],
    ),
    (
        "use kept_threads::{Kept, child};\nuse kept_threads as k;\nuse kept_threads::self::child;\nuse kept_threads::*;\n",
        &[
            (1, "kept_threads", None),
            (2, "kept_threads", None),
            (3, "kept_threads", None),
            (4, "kept_threads", None),
        ],
        &[
            (1, "kept_threads", None),
            (2, "kept_threads", None),
            (3, "kept_threads", None),
            (4, "kept_threads", None),
        ],
    ),
    (
        "fn f() {\n    exact_child::run(ID, D, || {});\n    let child = ExactChild::spawn(ID, &[]);\n    let other = ExactChild::spawn_under(\"env\", &[], ID, &[]);\n}\n",
        &[
            (2, "run", None),
            (3, "spawn", None),
            (4, "spawn_under", None),
        ],
        &[
            (2, "run", SPAWNED),
            (3, "spawn", SPAWNED),
            (4, "spawn_under", SPAWNED),
        ],
    ),
    (
        "fn f() {\n    let quiet = spawn_quiet();\n    exact_child::run(ID, D, || {});\n    drop(quiet);\n}\n",
        &[(3, "run", None)],
        &[(3, "run", None)],
    ),
    (
        "mod exact_child;\nstruct ExactChild;\nuse other::run as exact_child;\ntype ExactChild = Other;\n",
        &[],
        &[
            (1, "mod exact_child", None),
            (2, "struct ExactChild", None),
            (3, "as exact_child", None),
            (4, "type ExactChild", None),
        ],
    ),
    (
        "use std::process::Command;\nfn f(mut command: Command) {\n    crate::exact_child::child_only();\n    unsafe { libc::fork() };\n    let table = || unsafe { libc::unshare(libc::CLONE_FILES) };\n    command.spawn();\n}\n",
        &[
            (4, "fork", None),
            (5, "unshare", None),
            (6, ".spawn()", None),
        ],
        &[
            (4, "fork", CHILD),
            (5, "unshare", CHILD),
            (6, ".spawn()", CHILD),
        ],
    ),
    (
        "fn f() {\n    unsafe { libc::fork() };\n    crate::exact_child::child_only();\n}\n",
        &[(2, "fork", None)],
        &[(2, "fork", None)],
    ),
    (
        "fn f() {\n    if alone {\n        crate::exact_child::child_only();\n    }\n    unsafe { libc::fork() };\n}\n",
        &[(5, "fork", None)],
        &[(5, "fork", None)],
    ),
    (
        "fn f() {\n    exact_child::child_only();\n    unsafe { libc::fork() };\n}\n",
        &[(3, "fork", None)],
        &[(3, "fork", None)],
    ),
    (
        "fn f() {\n    crate::exact_child::child_only();\n    fn inner() {\n        unsafe { libc::fork() };\n    }\n}\n",
        &[(4, "fork", None)],
        &[(4, "fork", None)],
    ),
    (
        "fn f() {\n    crate::exact_child::child_only();\n    assert_eq!(unsafe { libc::fork() }, 0);\n}\n",
        &[(3, "fork", None)],
        &[(3, "fork", None)],
    ),
    (
        "fn f() {\n    #[cfg(test)]\n    crate::exact_child::child_only();\n    unsafe { libc::fork() };\n}\n",
        &[(4, "fork", None)],
        &[(4, "fork", None)],
    ),
    (
        "fn f() {\n    let g = || {\n        crate::exact_child::child_only();\n        unsafe { libc::fork() };\n    };\n    unsafe { libc::fork() };\n}\n",
        &[(4, "fork", None), (6, "fork", None)],
        &[(4, "fork", CHILD), (6, "fork", None)],
    ),
    (
        "fn f() {\n    crate::exact_child::child_only()\n}\nfn g() {\n    crate::exact_child::child_only(1);\n    unsafe { libc::fork() };\n}\n",
        &[(6, "fork", None)],
        &[(6, "fork", None)],
    ),
    (
        "fn f() {\n    crate::exact_child::run(ID, D, || {\n        unsafe { libc::fork() };\n    });\n    exact_child::run(ID, D, || unsafe { libc::unshare(0) });\n    unsafe { libc::fork() };\n}\n",
        &[
            (2, "run", SPAWNED),
            (3, "fork", None),
            (5, "run", None),
            (5, "unshare", None),
            (6, "fork", None),
        ],
        &[
            (2, "run", SPAWNED),
            (3, "fork", CHILD),
            (5, "run", SPAWNED),
            (5, "unshare", CHILD),
            (6, "fork", None),
        ],
    ),
    (
        "fn f() {\n    let body = || unsafe { libc::fork() };\n    exact_child::run(ID, D, body);\n    exact_child::run(ID, || unsafe { libc::fork() }, D);\n    ExactChild::spawn(ID, || unsafe { libc::fork() });\n}\n",
        &[
            (2, "fork", None),
            (3, "run", None),
            (4, "run", None),
            (4, "fork", None),
            (5, "spawn", None),
            (5, "fork", None),
        ],
        &[
            (2, "fork", None),
            (3, "run", SPAWNED),
            (4, "run", SPAWNED),
            (4, "fork", None),
            (5, "spawn", SPAWNED),
            (5, "fork", None),
        ],
    ),
    (
        "fn f() {\n    let quiet = spawn_quiet();\n    crate::exact_child::child_only();\n    command.spawn();\n    unsafe { libc::fork() };\n}\nuse std::process::Command;\n",
        &[(4, ".spawn()", Some("quiet")), (5, "fork", None)],
        &[(4, ".spawn()", Some("quiet")), (5, "fork", CHILD)],
    ),
    (
        "#[path = \"../other.rs\"]\nmod other;\ninclude!(\"bands.rs\");\n",
        &[(1, "path", None), (3, "include!", None)],
        &[
            (1, "path = \"../other.rs\"", None),
            (3, "include!(\"bands.rs\")", None),
        ],
    ),
    (
        "fn case() {\n    let _ = spawn_quiet();\n    command.spawn();\n}\n",
        &[(2, "let _ = spawn_quiet", None), (3, ".spawn()", None)],
        &[(2, "let _ = spawn_quiet", None)],
    ),
    (
        START_FORM,
        &[
            (2, "_spawn_guard", None),
            (4, "spawn_quiet", None),
            (6, "_spawn_guard", None),
            (10, ".spawn()", None),
            (14, "unshare", None),
        ],
        &[
            (2, "_spawn_guard", None),
            (4, "spawn_quiet", None),
            (6, "_spawn_guard", None),
            (14, "unshare", None),
        ],
    ),
];

fn placed(
    read: Result<Vec<Start>, String>,
) -> Result<Vec<(usize, String, Option<String>)>, String> {
    let placed = |start: Start| {
        let credit = start.credit.map(|credit| credit.to_string());
        (start.line, start.token, credit)
    };
    read.map(|read| read.into_iter().map(placed).collect())
}

#[test]
fn the_library_reading_passes_credits_and_names_its_own_shapes_and_reads_the_rest_as_the_cell_s() {
    let mut failed = Vec::new();
    for (row, (text, cell, library)) in READINGS.into_iter().enumerate() {
        let expected = |read: Read| {
            let owned = |(line, token, credit): &(usize, &str, Option<&str>)| {
                (*line, (*token).to_owned(), credit.map(str::to_owned))
            };
            Ok::<_, String>(read.iter().map(owned).collect::<Vec<_>>())
        };
        let read = [
            ("cell's", placed(scan::starts(text)), expected(cell)),
            ("library", placed(scan::library(text)), expected(library)),
        ];
        for (reading, read, expected) in read {
            if read != expected {
                failed.push(format!(
                    "row {}, the {reading} reading: {read:?}, expected {expected:?}",
                    row + 1
                ));
            }
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

fn start(path: &str, line: usize, token: &str, credit: Option<scan::Credit>) -> (String, Start) {
    let start = Start {
        line,
        function: String::new(),
        token: token.to_owned(),
        credit,
    };
    (path.to_owned(), start)
}

#[test]
fn the_rows_pass_only_where_each_uncredited_group_has_its_one_row_and_count_and_each_row_its_group()
{
    let found = [
        start("a.rs", 3, "fork", None),
        start("a.rs", 9, "fork", None),
        start("a.rs", 5, ".spawn()", Some(scan::Credit::Child)),
        start("b/c.rs", 7, "unshare", None),
    ];
    let held: [Row; 2] = [("a.rs", "fork", 2, "why"), ("b/c.rs", "unshare", 1, "why")];
    assert_eq!(left(&found, &held), Ok(()));
    let differing: [(&[Row], &str); 7] = [
        (
            &held[..1],
            "b/c.rs unshare: no row for the starts at lines [7]",
        ),
        (
            &[held[0], held[1], ("b/c.rs", "fork", 1, "why")],
            "b/c.rs fork: no start, and the row holds 1",
        ),
        (
            &[("a.rs", "fork", 1, "why"), held[1]],
            "a.rs fork: 2 starts at lines [3, 9], and the row holds 1",
        ),
        (&[held[0], held[1], held[0]], "a.rs fork: a second row"),
        (
            &[held[0], ("b/c.rs", "unshare", 1, "")],
            "b/c.rs unshare: a row with no reason",
        ),
        (
            &[held[0], held[1], ("a.rs", ".spawn()", 1, "why")],
            "a.rs .spawn(): no start, and the row holds 1",
        ),
        (
            &[("a.rs", "unshare", 2, "why"), held[1]],
            "a.rs unshare: no start, and the row holds 2",
        ),
    ];
    let mut failed = Vec::new();
    for (rows, expected) in differing {
        let read = left(&found, rows);
        let named = |error: &String| {
            error.starts_with("uncredited starts differ from LEFT: ") && error.contains(expected)
        };
        if !read.as_ref().is_err_and(named) {
            failed.push(format!("{rows:?}: {read:?}, expected {expected}"));
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

#[test]
fn a_row_of_an_included_file_names_a_source_the_walk_read() {
    let names = ["mod.rs", "a/b_tests.rs", "a/c/bands.rs"].map(str::to_owned);
    let read: [Row; 4] = [
        ("lib.rs", "include!(\"mod.rs\")", 1, INCLUDED),
        ("a/c/d.rs", "path = \"../b_tests.rs\"", 1, INCLUDED),
        ("a/c/d.rs", "include!(\"bands.rs\")", 1, INCLUDED),
        ("a/c/d.rs", "path = \"/etc/passwd\"", 1, "another reason"),
    ];
    assert_eq!(unread(&read, &names), Vec::<String>::new());
    let refused = [
        ("lib.rs", "include!(\"other.rs\")"),
        ("lib.rs", "path = \"../mod.rs\""),
        ("a/d.rs", "path = \"/mod.rs\""),
        ("a/d.rs", "path = \"./b_tests.rs\""),
        ("a/d.rs", "path = \"c//bands.rs\""),
        ("a/d.rs", "path = r\"b_tests.rs\""),
        ("a/d.rs", "include!(concat!(\"b_tests\", \".rs\"))"),
        ("a/d.rs", "include!"),
        ("a/d.rs", "fork"),
    ];
    let mut failed = Vec::new();
    for (path, token) in refused {
        let rows: [Row; 2] = [read[0], (path, token, 1, INCLUDED)];
        if unread(&rows, &names) != [format!("{path} {token}")] {
            failed.push(format!("{path} {token}: {:?}", included(path, token)));
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

#[test]
fn a_planted_tree_is_surveyed_in_the_walk_s_order_and_a_source_under_the_cell_s_directory_is_dropped()
 {
    use std::fs::{self, DirBuilder};
    use std::os::unix::fs::DirBuilderExt;
    let root = crate::scratch_support::scratch_root();
    let top = crate::pre_push_checks::push::fresh(root, "library-start-scan-");
    let mut made = DirBuilder::new();
    made.mode(0o700).recursive(true);
    let names: Vec<String> = (0..96)
        .map(|at| format!("d{}/s{at:02}.rs", at % 5))
        .collect();
    let planted = |at: usize| {
        format!(
            "{}fn f() {{\n    unsafe {{ libc::fork() }};\n}}\n",
            "\n".repeat(at)
        )
    };
    let written = names.iter().enumerate().try_for_each(|(at, name)| {
        made.create(top.join(name).parent().expect("a directory"))?;
        fs::write(top.join(name), planted(at))
    });
    let cell = top.join(CELL);
    let written = written.and_then(|()| made.create(&cell));
    let unparsed = "fn f() {\n    let = 1;\n}\n";
    let written = written.and_then(|()| fs::write(cell.join("held.rs"), unparsed));
    let read = written
        .map_err(|error| error.to_string())
        .and_then(|()| surveyed(&top));
    let broken = fs::write(top.join("d3/broken.rs"), unparsed);
    let broken = broken.and_then(|()| fs::write(top.join("d1/broken.rs"), unparsed));
    let refused = broken
        .map_err(|error| error.to_string())
        .and_then(|()| surveyed(&top));
    fs::remove_dir_all(&top).unwrap_or_else(|error| panic!("{}: {error}", top.display()));
    let (read_names, found) = read.unwrap_or_else(|error| panic!("{error}"));
    let mut sorted = names.clone();
    sorted.push(format!("{CELL}held.rs"));
    sorted.sort();
    assert_eq!(read_names, sorted);
    let line = |name: &str| {
        names
            .iter()
            .position(|planted| planted == name)
            .map_or(2, |at| at + 2)
    };
    let expected: Vec<(String, usize)> = sorted
        .iter()
        .map(|name| (name.clone(), line(name)))
        .collect();
    let placed = |found: &[(String, Start)]| -> Vec<(String, usize)> {
        let placed = found.iter().map(|(name, start)| (name.clone(), start.line));
        placed.collect()
    };
    let outside: Vec<(String, usize)> = expected
        .into_iter()
        .filter(|(name, _)| !name.starts_with(CELL))
        .collect();
    assert_eq!((found.len(), placed(&found)), (96, outside));
    let expected = "d1/broken.rs:2:9: expected one of: identifier, `::`";
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.starts_with(expected)),
        "{:?}",
        refused.map(|read| read.0)
    );
}
