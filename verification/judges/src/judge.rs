use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::DirBuilder;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicI32;
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::lanes::{self, BINDING, Contract, Environ, Lane, Plan, Probe, Stream};
use crate::phase::{self, Clock, Context, Phase, Status};
use crate::words::{self, Mode, Words};
use crate::{Judged, Verdict, ledger, receipt, refuse, scratch, tlc, tools, tree, verdict};

const SOURCES: [(&str, &[u8]); 19] = [
    ("Cargo.lock", include_bytes!("../Cargo.lock")),
    ("Cargo.toml", include_bytes!("../Cargo.toml")),
    ("src/bin/loom.rs", include_bytes!("bin/loom.rs")),
    ("src/bin/quint.rs", include_bytes!("bin/quint.rs")),
    ("src/bin/tlc.rs", include_bytes!("bin/tlc.rs")),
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
    ("src/tools.rs", include_bytes!("tools.rs")),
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

pub(crate) const CONTRACT: Contract<'static> = Contract {
    ledger: LEDGER,
    project: PROJECT,
};

struct Prepared {
    words: Words,
    row: ledger::Row,
    plan: Plan,
    pins: BTreeMap<String, String>,
    target: receipt::Target,
    starts: BTreeMap<String, String>,
    located: BTreeMap<String, PathBuf>,
    path: Option<OsString>,
}

fn searched(plan: &Plan, inherited: Option<OsString>) -> Option<OsString> {
    match plan.env.iter().find(|(key, _)| key == "PATH") {
        Some((_, path)) => Some(OsString::from(path)),
        None => inherited,
    }
}

fn starts(plan: &Plan, path: Option<&OsStr>, artifacts: bool) -> Judged<BTreeMap<String, String>> {
    found(plan, path, artifacts).map(|(starts, _)| starts)
}

type Found = (BTreeMap<String, String>, BTreeMap<String, PathBuf>);

fn found(plan: &Plan, path: Option<&OsStr>, artifacts: bool) -> Judged<Found> {
    let tools = plan
        .probes
        .iter()
        .map(|probe| (probe.argv[0].as_str(), true));
    let files = plan
        .probes
        .iter()
        .filter(|_| artifacts)
        .filter_map(|probe| probe.artifact.as_ref())
        .map(|artifact| (artifact.path.as_str(), false));
    let (mut starts, mut located) = (BTreeMap::new(), BTreeMap::new());
    for (start, executable) in tools.chain(files) {
        if starts.contains_key(start) {
            continue;
        }
        if plan.located && !start.contains('/') {
            return Err(refuse(format!("no {start} on PATH")));
        }
        let entries = path.into_iter().flat_map(std::env::split_paths);
        let relative = entries.into_iter().find(|dir| !dir.is_absolute());
        if let (true, false, Some(dir)) = (executable, start.contains('/'), relative) {
            return Err(refuse(format!(
                "PATH holds the entry `{}`, which a phase searches below the copy for {start}",
                dir.display()
            )));
        }
        let found = tools::located(start, path, executable)?;
        starts.insert(start.to_owned(), tools::digest(&found)?);
        if executable {
            located.insert(start.to_owned(), found);
        }
    }
    for install in &plan.installs {
        let found = tools::located(&install.start, path, true)?;
        let first = tools::first_line(&found)?;
        if first != install.first {
            let (start, wanted) = (&install.start, install.first);
            return Err(refuse(format!(
                "{start} opens with `{first}`, not `{wanted}`"
            )));
        }
        let package = tools::package(&found)?;
        starts.insert(install.tool.to_owned(), tools::tree(&package)?);
    }
    Ok((starts, located))
}

fn bound(plan: &Plan, inputs: &Value) -> Judged<()> {
    for (path, read) in &plan.read {
        let held = inputs.get(path).and_then(Value::as_str);
        if held != Some(read.as_str()) {
            let held = held.unwrap_or("no such input");
            return Err(refuse(format!(
                "the plan read {path} at sha256 {read}; the copy's inputs hold {held}"
            )));
        }
    }
    Ok(())
}

fn prepare(lane: &Lane, root: &Path, args: Vec<OsString>, env: &Environ) -> Judged<Prepared> {
    let words = words::parse(lane.selectors, args)?;
    let checkout = ledger::Root::open(root)?;
    let row = ledger::row(&checkout, CONTRACT.ledger, &words.row)?;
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
    let plan = (lane.plan)(&words.selected, root, &CONTRACT, env)?;
    let tools: Vec<&str> = plan
        .probes
        .iter()
        .map(|probe| probe.tool)
        .chain(plan.installs.iter().map(|install| install.tool))
        .collect();
    let pins = ledger::pins(&checkout, CONTRACT.project, &tools)?;
    let target = receipt::target(root, &words.receipt)?;
    let path = searched(&plan, env("PATH"));
    let (mut started, mut located) = (BTreeMap::new(), BTreeMap::new());
    if !matches!(words.mode, Mode::Replay(_)) {
        if words.mode == Mode::Mutant && row.mutant.is_none() {
            return Err(refuse(format!("row {} has no mutant", words.row)));
        }
        (started, located) = found(&plan, path.as_deref(), true)?;
        receipt::reserve(&target)?;
    }
    Ok(Prepared {
        words,
        row,
        plan,
        pins,
        target,
        starts: started,
        located,
        path,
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

/// Where a phase starts: below the copy's top, or in its own directory `<name>.dir` of the
/// evidence.
enum At<'a> {
    Copy(&'a str),
    Own,
}

type Live<'a> = dyn FnMut(&str, &[String], At, u64) -> Judged<()> + 'a;

fn own(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.dir"))
}

fn probed(probe: &Probe, dir: &Path, out: String, err: String) -> Judged<String> {
    match probe.stream {
        Stream::Out => Ok(out),
        Stream::Err => Ok(err),
        Stream::File(file) => ledger::text(&own(dir, probe.name).join(file)),
    }
}

fn decide(
    lane: &Lane,
    prepared: &Prepared,
    dir: &Path,
    starts: &Value,
    lines: &mut BTreeMap<String, String>,
    live: &mut Live,
) -> Judged<Verdict> {
    let plan = &prepared.plan;
    for probe in &plan.probes {
        let Some(artifact) = &probe.artifact else {
            continue;
        };
        let (declared, tool) = (&artifact.sha256, probe.tool);
        let found = starts.get(&artifact.path).and_then(Value::as_str);
        if found != Some(declared.as_str()) {
            let found = found.unwrap_or("unrecorded");
            return Err(refuse(format!(
                "drift: {tool} is declared at sha256 {declared}; its file holds {found}"
            )));
        }
    }
    for install in &plan.installs {
        let (tool, pin) = (install.tool, &prepared.pins[install.tool]);
        let found = starts.get(tool).and_then(Value::as_str);
        if found != Some(pin.as_str()) {
            let found = found.unwrap_or("unrecorded");
            return Err(refuse(format!(
                "drift: {tool} is pinned at sha256 {pin}; the installed package's tree holds \
                 {found}"
            )));
        }
    }
    for probe in &plan.probes {
        let at = match probe.stream {
            Stream::File(_) => At::Own,
            Stream::Out | Stream::Err => At::Copy(""),
        };
        live(probe.name, &probe.argv, at, lane.bounds.probe)?;
        let (code, out, err) = recorded(dir, probe.name)?;
        if code != 0 {
            let error = verdict::first_error(&err);
            return Err(refuse(format!(
                "the {} probe exited {code}: {error}",
                probe.name
            )));
        }
        let text = probed(probe, dir, out, err)?;
        let found = (probe.version)(&text);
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
    let mut stem = String::new();
    if let Some(binding) = &plan.binding {
        live(BINDING, &binding.argv, At::Copy(""), lane.bounds.probe)?;
        let (code, out, err) = recorded(dir, BINDING)?;
        if code != 0 {
            let error = verdict::first_error(&err);
            return Err(refuse(format!(
                "the {BINDING} probe exited {code}: {error}"
            )));
        }
        stem = lanes::bound(binding, &out)?;
    }
    if let Some(build) = &plan.build {
        live("build", build, At::Copy(plan.dir), lane.bounds.build)?;
        let (code, out, err) = recorded(dir, "build")?;
        plan.check.built(code, &out, &err)?;
    }
    live("run", &plan.run, At::Copy(plan.dir), lane.bounds.run)?;
    let (code, out, err) = recorded(dir, "run")?;
    Ok(plan.check.verdict(code, &out, &err, &stem))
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
    let staged = stage(&prepared.plan, scratch.path())?;
    for (logical, (_, digest)) in &staged {
        ran.starts[logical.as_str()] = json!(digest);
    }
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
            path: None,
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
    bound(&prepared.plan, &ran.inputs)?;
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
    prepared.plan.check.prepare(&copied.tree)?;
    copier.index(&copied.tree)?;
    if prepared.plan.binding.is_some() {
        unshaped(&copied.tree, &cargo_home())?;
    }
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
        path: prepared.path.as_deref(),
    };
    let dir = evidence.as_path();
    let clock = &mut ran.clock;
    let mut run = |name: &str, argv: &[String], at: At, seconds: u64| -> Judged<()> {
        let cwd = match at {
            At::Copy(below) => copied.tree.join(below),
            At::Own => {
                let cwd = own(dir, name);
                DirBuilder::new()
                    .mode(0o700)
                    .create(&cwd)
                    .map_err(|error| refuse(format!("{}: {error}", cwd.display())))?;
                cwd
            }
        };
        let argv: Vec<String> = argv
            .iter()
            .map(|word| staged.get(word).map_or(word, |(path, _)| path).clone())
            .collect();
        let program = prepared.located.get(&argv[0]).map(PathBuf::as_path);
        let step = Phase {
            name,
            argv: &argv,
            program,
            cwd: &cwd,
            env: &env,
            seconds,
            sink: prepared.plan.check.sink(),
        };
        phase::run(&step, &context, clock).map(|_| ())
    };
    let verdict = decide(lane, prepared, dir, &ran.starts, &mut ran.lines, &mut run)?;
    let after = starts(&prepared.plan, prepared.path.as_deref(), false)?;
    phase::write(
        &dir.join(ENDED),
        &format!("{}\n", json!({ "starts": after })),
    )?;
    unchanged(&prepared.plan, &ran.starts, &json!(after))?;
    Ok(verdict)
}

/// The file named by `ENDED` records the sha256 of each probe tool and install after the final
/// phase.
const ENDED: &str = "ended.json";

fn unchanged(plan: &Plan, before: &Value, after: &Value) -> Judged<()> {
    let tools = plan.probes.iter().map(|probe| probe.argv[0].as_str());
    for start in tools.chain(plan.installs.iter().map(|install| install.tool)) {
        let held = |starts: &Value| -> String {
            let held = starts.get(start).and_then(Value::as_str);
            held.unwrap_or("unrecorded").to_owned()
        };
        let (before, after) = (held(before), held(after));
        if before != after {
            return Err(refuse(format!(
                "drift: {start} held sha256 {before} before the phases and {after} after them"
            )));
        }
    }
    Ok(())
}

/// The phases start each artifact's staged copy, and the sha256 `stage` returns covers the bytes
/// it wrote to that copy. The JVM resolves a jar manifest's `Class-Path` beside the staged copy.
fn stage(plan: &Plan, scratch: &Path) -> Judged<BTreeMap<String, (String, String)>> {
    let mut staged = BTreeMap::new();
    for artifact in plan
        .probes
        .iter()
        .filter_map(|probe| probe.artifact.as_ref())
    {
        let dir = scratch.join(format!("artifact-{}", staged.len()));
        let fail = |error: std::io::Error| refuse(format!("{}: {error}", dir.display()));
        DirBuilder::new().mode(0o700).create(&dir).map_err(fail)?;
        let name = Path::new(&artifact.path)
            .file_name()
            .ok_or_else(|| refuse(format!("{} names no file", artifact.path)))?;
        let copy = dir.join(name);
        let digest = tools::copied(Path::new(&artifact.path), &copy)?;
        let copy = copy
            .into_os_string()
            .into_string()
            .map_err(|_| refuse("the scratch directory has no UTF-8 path"))?;
        tlc::class_path(&copy)?;
        staged.insert(artifact.path.clone(), (copy, digest));
    }
    Ok(staged)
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
    bound(&prepared.plan, inputs)?;
    let plan = &prepared.plan;
    let digested = plan.probes.iter().map(Probe::digested);
    let installed = plan.installs.iter().map(|install| install.tool);
    for key in digested.chain(installed) {
        let held = starts.get(key).and_then(Value::as_str);
        if !held.is_some_and(tools::sha256) {
            return Err(refuse(format!("the evidence records no sha256 of {key}")));
        }
    }
    let mut held = inputs.as_object().into_iter().flatten();
    if let Some((path, _)) = held.find(|(_, held)| !held.as_str().is_some_and(tools::sha256)) {
        return Err(refuse(format!(
            "the evidence records no sha256 of the input {path}"
        )));
    }
    ran.starts = starts.clone();
    copy_stops(dir, &INDEX)?;
    let (starts, lines) = (&ran.starts, &mut ran.lines);
    let verdict = decide(lane, prepared, dir, starts, lines, &mut |_, _, _, _| Ok(()))?;
    let ended = ledger::json(&dir.join(ENDED))
        .map_err(|_| refuse(format!("the evidence holds no readable {ENDED}")))?;
    unchanged(&prepared.plan, starts, &ended["starts"])?;
    Ok(verdict)
}

fn body(prepared: &Prepared, ran: &Ran, verdict: &Verdict) -> Value {
    let mut tools = serde_json::Map::new();
    for probe in &prepared.plan.probes {
        let tool = json!({
            "pin": prepared.pins[probe.tool],
            "line": ran.lines.get(probe.tool),
            "sha256": ran.starts.get(probe.digested()),
        });
        tools.insert(probe.tool.to_owned(), tool);
    }
    for install in &prepared.plan.installs {
        let tool = json!({
            "pin": prepared.pins[install.tool],
            "sha256": ran.starts.get(install.tool),
        });
        tools.insert(install.tool.to_owned(), tool);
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
    env: &Environ,
) -> i32 {
    let args: Vec<OsString> = args.into_iter().collect();
    let name = match args.get(1) {
        Some(launcher) => launcher.to_string_lossy().into_owned(),
        None => lane.name.to_owned(),
    };
    let prepared = root
        .canonicalize()
        .map_err(|error| refuse(format!("the root {}: {error}", root.display())))
        .and_then(|root| Ok((prepare(lane, &root, args, env)?, root)));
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

#[cfg(test)]
#[path = "judge_model_tests.rs"]
mod model_tests;
