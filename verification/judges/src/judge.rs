use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicI32;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::lanes::{self, BINDING, Lane, Plan};
use crate::phase::{self, Clock, Context, Phase, Sink, Status};
use crate::words::{self, Mode, Words};
use crate::{Judged, Verdict, ledger, receipt, refuse, scratch, tree, verdict};

const SOURCES: [(&str, &[u8]); 16] = [
    ("Cargo.lock", include_bytes!("../Cargo.lock")),
    ("Cargo.toml", include_bytes!("../Cargo.toml")),
    ("src/bin/loom.rs", include_bytes!("bin/loom.rs")),
    ("src/bin/workspace.rs", include_bytes!("bin/workspace.rs")),
    ("src/judge.rs", include_bytes!("judge.rs")),
    ("src/lanes.rs", include_bytes!("lanes.rs")),
    ("src/ledger.rs", include_bytes!("ledger.rs")),
    ("src/lib.rs", include_bytes!("lib.rs")),
    ("src/phase.rs", include_bytes!("phase.rs")),
    ("src/quint.rs", include_bytes!("quint.rs")),
    ("src/receipt.rs", include_bytes!("receipt.rs")),
    ("src/scratch.rs", include_bytes!("scratch.rs")),
    ("src/tlc.rs", include_bytes!("tlc.rs")),
    ("src/tree.rs", include_bytes!("tree.rs")),
    ("src/verdict.rs", include_bytes!("verdict.rs")),
    ("src/words.rs", include_bytes!("words.rs")),
];

fn judge_digest() -> String {
    let mut listed = String::new();
    for (path, bytes) in SOURCES {
        listed.push_str(&format!("{}  {path}\n", tree::sha256(bytes)));
    }
    tree::sha256(listed.as_bytes())
}

const LEDGER: &str = "verification/ledger.json";
const PROJECT: &str = "verification/project.yaml";

struct Prepared {
    words: Words,
    row: ledger::Row,
    plan: Plan,
    pins: BTreeMap<String, String>,
    target: receipt::Target,
    starts: BTreeMap<String, String>,
}

fn started(name: &str) -> Judged<String> {
    started_in(&std::env::var_os("PATH").unwrap_or_default(), name)
}

fn started_in(path: &std::ffi::OsStr, name: &str) -> Judged<String> {
    for dir in std::env::split_paths(path) {
        if !dir.is_absolute() {
            return Err(refuse(format!(
                "PATH holds the entry {:?}, which is not absolute",
                dir.display().to_string()
            )));
        }
        let candidate = dir.join(name);
        let named = std::ffi::CString::new(candidate.as_os_str().as_encoded_bytes())
            .map_err(|_| refuse(format!("{} holds a NUL byte", candidate.display())))?;
        let regular = std::fs::metadata(&candidate).is_ok_and(|meta| meta.is_file());
        // SAFETY: `named` is a NUL-terminated path that outlives the `access` call.
        let executable = regular && unsafe { libc::access(named.as_ptr(), libc::X_OK) } == 0;
        if executable {
            return Ok(tree::sha256(&ledger::read(&candidate)?));
        }
    }
    Err(refuse(format!("no {name} on PATH")))
}

fn prepare(lane: &Lane, root: &Path, args: Vec<OsString>) -> Judged<Prepared> {
    let words = words::parse(lane.selectors, args)?;
    let checkout = ledger::Root::open(root)?;
    let row = ledger::row(&checkout, LEDGER, &words.row)?;
    let launcher = format!("verification/judges/{}-judge", lane.name);
    let judged: Vec<&str> = row.judge().collect();
    let Some((first, rest)) = judged.split_first() else {
        return Err(refuse(format!("row {} has no judge words", words.row)));
    };
    if *first != launcher {
        let id = &words.row;
        return Err(refuse(format!(
            "row {id} names the judge {first}, not {launcher}"
        )));
    }
    if !rest.iter().eq(words.own.iter()) {
        let (own, id) = (words.own.join(" "), &words.row);
        return Err(refuse(format!(
            "the words `{own}` differ from row {id}'s judge words"
        )));
    }
    let plan = (lane.plan)(&words.selected)?;
    let tools: Vec<&str> = plan.probes.iter().map(|probe| probe.tool).collect();
    let pins = ledger::pins(&checkout, PROJECT, &tools)?;
    let target = receipt::target(root, &words.receipt)?;
    let mut starts = BTreeMap::new();
    if !matches!(words.mode, Mode::Replay(_)) {
        if words.mode == Mode::Mutant && row.mutant.is_none() {
            return Err(refuse(format!("row {} has no mutant", words.row)));
        }
        for probe in &plan.probes {
            if !starts.contains_key(&probe.argv[0]) {
                starts.insert(probe.argv[0].clone(), started(&probe.argv[0])?);
            }
        }
        receipt::reserve(&target)?;
    }
    Ok(Prepared {
        words,
        row,
        plan,
        pins,
        target,
        starts,
    })
}

fn recorded(dir: &Path, name: &str) -> Judged<(i32, String, String)> {
    let unread = |_| refuse(format!("no readable record of the {name} phase"));
    let status = ledger::text(&phase::file(dir, name, "status")).map_err(unread)?;
    let status = Status::parse(&status).ok_or_else(|| {
        refuse(format!(
            "an unparsed status in the record of the {name} phase"
        ))
    })?;
    let code = verdict::ended(name, status)?;
    let stream = |suffix: &str| -> Judged<String> {
        let bytes = ledger::read(&phase::file(dir, name, suffix)).map_err(unread)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    Ok((code, stream("out")?, stream("err")?))
}

type Live<'a> = dyn FnMut(&str, &[String], u64) -> Judged<()> + 'a;

fn decide(
    lane: &Lane,
    prepared: &Prepared,
    dir: &Path,
    lines: &mut BTreeMap<String, String>,
    live: &mut Live,
) -> Judged<Verdict> {
    let plan = &prepared.plan;
    for probe in &plan.probes {
        live(probe.name, &probe.argv, lane.bounds.probe)?;
        let (code, out, err) = recorded(dir, probe.name)?;
        if code != 0 {
            let error = verdict::first_error(&err);
            return Err(refuse(format!(
                "the {} probe exited {code}: {error}",
                probe.name
            )));
        }
        let found = (probe.version)(&out);
        let (line, version) =
            found.ok_or_else(|| refuse(format!("unparsed {} probe output", probe.name)))?;
        lines.insert(probe.tool.to_owned(), line.to_owned());
        let pin = &prepared.pins[probe.tool];
        if version != pin {
            let (tool, name) = (probe.tool, probe.name);
            return Err(refuse(format!(
                "drift: {tool} is pinned at {pin}; {name} printed `{line}`"
            )));
        }
    }
    live(BINDING, &plan.binding.argv, lane.bounds.probe)?;
    let (code, out, err) = recorded(dir, BINDING)?;
    if code != 0 {
        let error = verdict::first_error(&err);
        return Err(refuse(format!(
            "the {BINDING} probe exited {code}: {error}"
        )));
    }
    let stem = lanes::bound(&plan.binding, &out)?;
    live("build", &plan.build, lane.bounds.build)?;
    let (code, _, err) = recorded(dir, "build")?;
    let killed = err.lines().any(|line| {
        let line = line.trim();
        line.starts_with("process didn't exit successfully: `")
            && line.ends_with("` (signal: 9, SIGKILL: kill)")
    });
    if code == 101 && killed {
        return Err(Verdict::new(
            crate::Outcome::Incomplete,
            "a process of the build phase was ended by a SIGKILL (137)",
        ));
    }
    if code != 0 {
        let error = verdict::first_error(&err);
        return Err(refuse(format!("the build failed, exit {code}: {error}")));
    }
    live("run", &plan.run, lane.bounds.run)?;
    let (code, out, err) = recorded(dir, "run")?;
    Ok(verdict::libtest(&out, &err, code, &stem, &plan.path))
}

struct Ran {
    inputs: Value,
    starts: Value,
    lines: BTreeMap<String, String>,
    clock: Clock,
}

/// `unshaped` rejects entries at paths Cargo searches for configuration when building in
/// `unshaped` rejects either `.cargo/config.toml` or `.cargo/config` in any ancestor of `tree`,
/// and either `config.toml` or `config` in `home`, the effective Cargo home. It also requires the
/// Cargo home to pass `scratch::owned`.
fn unshaped(tree: &Path, home: &Path) -> Judged<()> {
    let home = tree.join(home);
    scratch::owned(&home).map_err(|verdict| {
        refuse(format!(
            "{}; set CARGO_HOME to a directory of the grader's own",
            verdict.detail
        ))
    })?;
    let above = tree
        .ancestors()
        .skip(1)
        .flat_map(|dir| [dir.join(".cargo/config.toml"), dir.join(".cargo/config")]);
    let homed = [home.join("config.toml"), home.join("config")];
    for path in above.chain(homed) {
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(refuse(format!("{}: {error}", path.display()))),
            Ok(_) => {
                return Err(refuse(format!(
                    "the cargo configuration {} lies outside the copy",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn cargo_home() -> PathBuf {
    match std::env::var_os("CARGO_HOME") {
        Some(home) => PathBuf::from(home),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cargo"),
    }
}

const COPY: [&str; 3] = ["git-rev-parse", "git-ls-files", "copy"];

const INDEX: [&str; 2] = ["git-init", "git-add"];

fn copy_stops(dir: &Path, names: &[&str]) -> Judged<()> {
    for name in names {
        let Ok(text) = ledger::text(&phase::file(dir, name, "status")) else {
            continue;
        };
        if let Some(status) = Status::parse(&text) {
            verdict::ended(name, status)?;
        }
    }
    Ok(())
}

fn identity(prepared: &Prepared) -> Value {
    json!({
        "row": prepared.words.row,
        "mode": prepared.words.mode.name(),
        "command": prepared.plan.command(),
        "copy": copy_env(),
        "starts": json!(prepared.starts),
    })
}

fn copy_env() -> Value {
    let env: BTreeMap<&str, &str> = tree::GIT_ENV.into_iter().collect();
    json!({ "env": env })
}

fn same(prepared: &Prepared, record: &Value) -> Judged<()> {
    if record.get("row").and_then(Value::as_str) != Some(prepared.words.row.as_str()) {
        let id = &prepared.words.row;
        return Err(refuse(format!(
            "the evidence records another row than {id}"
        )));
    }
    if record.get("command") != Some(&prepared.plan.command()) {
        return Err(refuse(
            "the evidence records another command than the row's",
        ));
    }
    Ok(())
}

fn live(
    lane: &Lane,
    root: &Path,
    prepared: &Prepared,
    stop: &AtomicI32,
    ran: &mut Ran,
) -> Judged<Verdict> {
    let scratch = scratch::scratch(root)?;
    let evidence = prepared.target.evidence();
    crate::phase::write(
        &evidence.join("identity.json"),
        &format!("{}\n", identity(prepared)),
    )?;
    let copier = tree::Copier {
        context: Context {
            dir: &evidence,
            grace: lane.bounds.grace,
            stop,
        },
        scratch: scratch.path(),
        probe: lane.bounds.probe,
        until: Instant::now() + Duration::from_secs(lane.bounds.copy),
    };
    let copied = match copier.copy(root) {
        Ok(copied) => copied,
        Err(verdict) => {
            if let Some(code) = copier.stopped() {
                phase::write(
                    &phase::file(&evidence, "copy", "status"),
                    &Status::Sent(code).line(),
                )?;
            }
            return Err(verdict);
        }
    };
    ran.inputs = json!(copied.inputs);
    let record = json!({
        "row": prepared.words.row,
        "mode": prepared.words.mode.name(),
        "command": prepared.plan.command(),
        "copy": copy_env(),
        "inputs": ran.inputs,
        "starts": ran.starts,
    });
    receipt::record(&evidence, &record)?;
    if let (Mode::Mutant, Some(mutant)) = (&prepared.words.mode, &prepared.row.mutant) {
        tree::mutate(&copied.tree, mutant)?;
    }
    copier.index(&copied.tree)?;
    unshaped(&copied.tree, &cargo_home())?;
    let mut env = prepared.plan.env.clone();
    let target = copied.tree.join("target");
    let target = target
        .to_str()
        .ok_or_else(|| refuse(format!("{} is not UTF-8", target.display())))?;
    env.push(("CARGO_TARGET_DIR".to_owned(), target.to_owned()));
    let context = Context {
        dir: &evidence,
        grace: lane.bounds.grace,
        stop,
    };
    let clock = &mut ran.clock;
    let mut run = |name: &str, argv: &[String], seconds: u64| -> Judged<()> {
        let step = Phase {
            name,
            argv,
            cwd: &copied.tree,
            env: &env,
            seconds,
            sink: Sink::Pipe,
        };
        phase::run(&step, &context, clock).map(|_| ())
    };
    decide(lane, prepared, &evidence, &mut ran.lines, &mut run)
}

fn replay(lane: &Lane, prepared: &Prepared, dir: &Path, ran: &mut Ran) -> Judged<Verdict> {
    let recorded = dir.join("record.json");
    if std::fs::symlink_metadata(&recorded).is_err() {
        same(prepared, &ledger::json(&dir.join("identity.json"))?)?;
        copy_stops(dir, &COPY)?;
        return Err(refuse(
            "the evidence holds no record and no stop of its copy",
        ));
    }
    let record = ledger::json(&recorded)?;
    same(prepared, &record)?;
    let fields = (
        record.get("inputs"),
        record.get("starts"),
        record.get("mode").and_then(Value::as_str),
    );
    let (Some(inputs @ Value::Object(_)), Some(starts @ Value::Object(_)), Some("live" | "mutant")) =
        fields
    else {
        return Err(refuse(
            "the evidence record lacks its mode, inputs or starts",
        ));
    };
    ran.inputs = inputs.clone();
    ran.starts = starts.clone();
    copy_stops(dir, &INDEX)?;
    decide(lane, prepared, dir, &mut ran.lines, &mut |_, _, _| Ok(()))
}

fn body(prepared: &Prepared, ran: &Ran, verdict: &Verdict) -> Value {
    let mut tools = serde_json::Map::new();
    for probe in &prepared.plan.probes {
        let tool = json!({
            "pin": prepared.pins[probe.tool],
            "line": ran.lines.get(probe.tool),
            "sha256": ran.starts.get(&probe.argv[0]),
        });
        tools.insert(probe.tool.to_owned(), tool);
    }
    let run = match (ran.clock.first, ran.clock.last) {
        (Some((first, at)), Some(last)) => json!({
            "started": at.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs()),
            "seconds": last.saturating_duration_since(first).as_secs_f64(),
        }),
        _ => json!({ "started": null, "seconds": null }),
    };
    json!({
        "key": {
            "row": prepared.words.row,
            "mode": prepared.words.mode.name(),
            "command": prepared.plan.command(),
            "inputs": ran.inputs,
            "judge": judge_digest(),
            "tool": tools,
            "outcome": verdict.outcome.name(),
            "detail": verdict.detail,
        },
        "run": run,
    })
}

pub fn judge(
    lane: &Lane,
    root: &Path,
    args: impl IntoIterator<Item = OsString>,
    stop: &AtomicI32,
) -> i32 {
    let args: Vec<OsString> = args.into_iter().collect();
    let name = match args.get(1) {
        Some(launcher) => launcher.to_string_lossy().into_owned(),
        None => lane.name.to_owned(),
    };
    let prepared = root
        .canonicalize()
        .map_err(|error| refuse(format!("the root {}: {error}", root.display())))
        .and_then(|root| Ok((prepare(lane, &root, args)?, root)));
    let (prepared, root) = match prepared {
        Ok(prepared) => prepared,
        Err(verdict) => {
            eprintln!("{name}: refused: {}", verdict.detail);
            return verdict.outcome.code();
        }
    };
    let mut ran = Ran {
        inputs: json!({}),
        starts: json!(prepared.starts),
        lines: BTreeMap::new(),
        clock: Clock::default(),
    };
    let judged = panic::catch_unwind(AssertUnwindSafe(|| match &prepared.words.mode {
        Mode::Replay(dir) => replay(lane, &prepared, dir, &mut ran),
        _ => live(lane, &root, &prepared, stop, &mut ran),
    }));
    let verdict = match judged {
        Ok(Ok(verdict) | Err(verdict)) => verdict,
        Err(_) => refuse("the judge panicked"),
    };
    if let Err(failure) = receipt::publish(&prepared.target, &body(&prepared, &ran, &verdict)) {
        eprintln!("{name}: {}", failure.detail);
        return crate::Outcome::ToolFailure.code();
    }
    let (row, mode, outcome) = (
        &prepared.words.row,
        prepared.words.mode.name(),
        verdict.outcome,
    );
    let _ = writeln!(
        std::io::stdout(),
        "{name}: {row}: {mode}: {}: {}",
        outcome.name(),
        verdict.detail
    );
    outcome.code()
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
