//! [`runner`] pairs each declared case with the result and log the judge credits, and [`Run`]
//! writes one run's evidence from them.
//!
//! This module generates each log from the case declaration and the registry pin.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use kestrike_tools::environ::Environ;
use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::judge_quint::{model_digests, model_files, with_judge};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::{
    CaseFields, Command as Form, DISPATCH, Expected, REPLAY_TRACES, model_actions,
};

pub(super) const REGISTRY: &str = "verification/quint/expected.json";
pub(super) const QUINT: &str = "/made/quint/node_modules/.bin/quint";
pub(super) const ZERO: &str = "0000000000000000000000000000000000000000";
pub(super) const GITHUB: [(&str, &str); 2] = [("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3")];
pub(super) const HOST: [(&str, &str); 1] = [("QUINT_HOST_RUN", "host-20261204T112307Z-9f2c61ab")];
const STARTED: &str = "2026-12-04T11:24:07+00:00";

pub(super) fn top() -> &'static Path {
    static TOP: OnceLock<PathBuf> = OnceLock::new();
    TOP.get_or_init(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the checkout's top resolves")
    })
}

pub(super) struct Made {
    pub name: String,
    pub shard: usize,
    pub form: Form,
    pub violation: bool,
    pub port: Option<u16>,
    /// The registry's entry of the case, as JSON text.
    pub pin: String,
    /// The command's words after the first as JSON text, with `<case>` for the case's directory.
    command: String,
    /// The result's members after `inputs`, as JSON text with a leading comma.
    pub tail: String,
    pub log: String,
    pub inputs: Vec<(String, String)>,
    /// The `inputs` member of the case's result: each input's SHA-256 by its file's name.
    digests: String,
    /// The exact count of states the case declares for its violation's trace.
    pub trace: Option<usize>,
    /// The count of states that the case's violating trace exceeds.
    pub after: Option<usize>,
    /// The member of the case's bounds that states what the case ran under, with its name, as JSON text.
    pub stated: String,
}

/// The replay of the joins' projection `captureSuffix`, and what its result states of its five traces.
pub(super) const JOINED: &str = "join-replay-capture-suffix";
pub(super) const JOINED_BOUNDS: &str = r#""trace_bounds": {"witnessLostMidPass": {"BOUND": 11}, "witnessRefusedInPass": {"BOUND": 12}, "witnessReuseAfterDurable": {"BOUND": 25}, "witnessSavedExcluded": {"BOUND": 18}, "witnessSavedKept": {"BOUND": 16}}"#;

pub(super) struct Runner {
    /// The cases in the runner's order.
    pub cases: Vec<Made>,
    pub registry: Object,
    pub registry_sha256: String,
    /// The `models` member of the checkout's identity record, as JSON text.
    models: String,
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds no {key}"))
}

pub(super) fn object<'a>(value: &'a Value, of: &str) -> &'a Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{of} is no object: {other:?}"),
    }
}

pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("{other:?} is no text"),
    }
}

pub(super) fn declared(tool: &str, key: &str) -> String {
    text(member(object(member(&runner().registry, tool), tool), key))
}

/// A case's shard is the parity of the last byte of its name's SHA-256.
pub(crate) fn shard_of(name: &str) -> usize {
    let odd = ['1', '3', '5', '7', '9', 'b', 'd', 'f'];
    usize::from(hexdigest(name.as_bytes()).ends_with(odd))
}

fn count(value: &Integer) -> usize {
    value.to_string().parse().expect("a count")
}

/// The words of `argv` between the flag `flag` and the next flag.
fn behind<'a>(argv: &'a [String], flag: &str) -> &'a [String] {
    let at = argv.iter().position(|word| word == flag);
    let from = at.unwrap_or_else(|| panic!("the command holds no {flag}")) + 1;
    let len = argv[from..]
        .iter()
        .take_while(|word| !word.starts_with("--"));
    &argv[from..from + len.count()]
}

/// `facts` returns the result's members after `inputs` and the log, for the case `f` with the
/// committed traces' `steps`, its argv `argv`, the pinned count `distinct`, the Connect replay's
/// `actions` and the SHA-256 `model` of its staged model.
fn facts(
    f: &CaseFields,
    steps: Option<&[Integer]>,
    argv: &[String],
    distinct: Option<u64>,
    actions: &[String],
    model: &str,
) -> (String, String) {
    let passed = "test result: ok. 1 passed;\n";
    match (f.command, steps) {
        (Form::Typecheck, _) => return (String::new(), "typecheck completed\n".into()),
        (Form::Replay, Some(_)) if f.expected == Expected::Violation => {
            let said = f.invariant.as_deref().expect("the control's words");
            let (trace, _) = said.split_once(':').expect("the control names a trace");
            let test = &behind(argv, "--exact")[0];
            return (
                format!(", \"model_sha256\": \"{model}\""),
                format!(
                    "quint-check: Quint reads the changed model {model} in {trace}\n\
                     thread '{test}' (7) panicked at a.rs:1:1:\n{said}\n\
                     test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered \
                     out; finished in 0.01s\n"
                ),
            );
        }
        (Form::Replay, Some(steps)) => {
            let (traces, sum) = (steps.len(), steps.iter().map(count).sum::<usize>());
            return (
                format!(", \"traces\": {traces}, \"actions\": {sum}"),
                format!("core replay: traces={traces} actions={sum} agreement=all\n{passed}"),
            );
        }
        (Form::Replay, None) => {
            let each = |form: fn(&String) -> String, by: &str| {
                actions.iter().map(form).collect::<Vec<_>>().join(by)
            };
            let per_action = each(|name| format!("\"{name}\": 3"), ", ");
            let reached = each(|name| format!("{name}:3"), ",");
            return (
                format!(
                    ", \"traces\": {REPLAY_TRACES}, \"actions\": 2050, \"longest\": 41, \
                     \"per_action\": {{{per_action}}}"
                ),
                format!(
                    "q1 connect replay: traces={REPLAY_TRACES} actions=2050 longest=41 \
                     per_action={reached} agreement=all\n{passed}"
                ),
            );
        }
        (Form::Simulate, _) => {
            let samples = &behind(argv, "--max-samples")[0];
            let witnesses = behind(argv, "--witnesses");
            let witnessed: Vec<String> = witnesses
                .iter()
                .map(|name| format!("\"{name}\": 1"))
                .collect();
            let lines: String = witnesses
                .iter()
                .map(|name| {
                    format!("{name} was witnessed in 1 trace(s) out of {samples} explored\n")
                })
                .collect();
            return (
                format!(
                    ", \"traces\": {samples}, \"lengths\": {{\"max\": 41, \"min\": 41, \
                     \"average\": 41.0}}, \"witnessed\": {{{}}}",
                    witnessed.join(", ")
                ),
                format!(
                    "[ok] No violation found\nTrace length statistics: max=41, min=41, \
                     average=41.0\n{lines}"
                ),
            );
        }
        (Form::Tlc, _) => {}
    }
    let passes = f.expected == Expected::Ok;
    let distinct = distinct.unwrap_or(7);
    let depth = match &f.depth {
        Some(depth) => depth.as_str().to_owned(),
        None if passes && !f.recipe.is_empty() => (f.recipe.len() + 1).to_string(),
        None => "5".to_owned(),
    };
    let generated = distinct + 10;
    let mut tail = format!(", \"states\": [{generated}, {distinct}, 0], \"depth\": {depth}");
    let mut log = format!(
        "{generated} states generated, {distinct} distinct states found, 0 states left on queue\n\
         The depth of the complete state graph search is {depth}\n"
    );
    if passes {
        log.push_str(
            "Model checking completed. No error has been found.\n[ok] No violation found\n",
        );
        return (tail, log);
    }
    let trace = match (&f.trace, &f.after) {
        (Some(trace), _) => count(trace),
        (None, _) if !f.mutations.is_empty() && !f.recipe.is_empty() => f.recipe.len() + 1,
        (None, after) => after.as_ref().map_or(4, |after| (count(after) + 1).max(4)),
    };
    tail.push_str(&format!(", \"trace\": {trace}"));
    let violated = match f.invariant.as_deref() {
        Some(invariant) if !invariant.is_empty() => "Invariant q_inv is violated.",
        _ => "Temporal property q_temporalProps was violated.",
    };
    log.push_str(&format!("Error: {violated}\n[violation] Found an issue\n"));
    log.extend((1..=trace).map(|at| format!("State {at}: fixture\n")));
    if f.lasso {
        tail.push_str(", \"lasso\": [3, 4]");
        log.push_str(LASSO);
    }
    (tail, log)
}

/// A loop from state 3 to state 4 whose last step is a mismatched confirm.
const LASSO: &str = "State 1: prefix\n\
    /\\ q1case_session_last = [ pendingDisplaced |-> TRUE, peer |-> \"c1\" ]\n\
    State 2: prefix\nState 3: retry\n\
    /\\ q1case_session_last = [ act |-> \"retry\", verdict |-> \"confirm\", peer |-> \"c1\" ]\n\
    State 4: mismatch\n\
    /\\ q1case_session_last = [ act |-> \"deliverToOwner\", kind |-> \"confirm\", verdict |-> \
    \"mismatch\", pendingForeign |-> TRUE, peer |-> \"c1\" ]\nBack to state 3\n";

pub(super) fn runner() -> &'static Runner {
    static RUNNER: OnceLock<Runner> = OnceLock::new();
    RUNNER.get_or_init(|| {
        let top = top();
        let registry = fs::read(top.join(REGISTRY)).expect("the registry reads");
        let registry_sha256 = hexdigest(&registry);
        let parsed = json::parse_unique(&String::from_utf8(registry).expect("UTF-8"));
        let Ok(Value::Object(registry)) = parsed else {
            panic!("the registry is no JSON object");
        };
        let environ: Environ = std::env::vars_os().collect();
        let files = model_files(top, &environ).expect("the checkout lists its model files");
        let digests = model_digests(top, &files).digests();
        let models = json::line(&Value::Object(with_judge(
            &digests.expect("each file reads"),
        )));
        let source = top.join("quint");
        let loaded = DISPATCH.load_cases(&source);
        let loaded = loaded.unwrap_or_else(|refusal| panic!("{refusal}"));
        let session = loaded.model("session").expect("the session model loads");
        let actions = model_actions(session, &source.join("session.qnt"));
        let actions = actions.unwrap_or_else(|refusal| panic!("{refusal}"));
        let pins = object(member(&registry, "cases"), "cases");
        let declared = kestrike_tools::judge_tlc::jar_registry(top).expect("the TLC registry");
        let declared = declared.jar.expect("the declared jar");
        let jar = format!(
            ", \"tools_jar\": {}",
            json::line(&Value::String(declared.sha256.as_str().into()))
        );
        let mut names: Vec<&str> = loaded
            .cases()
            .iter()
            .map(|c| c.fields().name.as_str())
            .collect();
        names.sort_unstable();
        let mut cases = Vec::new();
        for case in loaded.cases() {
            let f = case.fields();
            let rank = names
                .binary_search(&f.name.as_str())
                .expect("a listed name");
            let port = (f.command == Form::Tlc).then(|| 40_000 + rank as u16);
            let argv = loaded.command(case, OsStr::new(QUINT), Path::new("<case>"), port);
            let argv = argv.unwrap_or_else(|refusal| panic!("{refusal}"));
            let argv: Vec<String> = argv[1..]
                .iter()
                .map(|word| word.to_str().expect("a UTF-8 word").to_owned())
                .collect();
            let pin = member(pins, &f.name);
            let distinct = object(pin, "a pin")
                .get("distinct")
                .map(|count| match count {
                    Value::Integer(count) => count.to_string().parse::<u64>().expect("a count"),
                    other => panic!("{}: {other:?} is no count", f.name),
                });
            let steps = DISPATCH.replay_steps(case);
            let steps = steps.unwrap_or_else(|refusal| panic!("{refusal}"));
            let inputs = DISPATCH.inputs(case, &source);
            let inputs = inputs.unwrap_or_else(|refusal| panic!("{refusal}"));
            let model = hexdigest(inputs[0].1.as_bytes());
            let (mut tail, mut log) = facts(f, steps.as_deref(), &argv, distinct, &actions, &model);
            if f.temporal.is_some() {
                tail.push_str(&jar);
                log.insert_str(0, &format!("{}\n", declared.banner));
            }
            let digests: Vec<String> = inputs
                .iter()
                .map(|(file, text)| format!("\"{file}\": \"{}\"", hexdigest(text.as_bytes())))
                .collect();
            let stated = DISPATCH.stated(case);
            let (stands, stated) = stated.unwrap_or_else(|refusal| panic!("{refusal}"));
            let stated = json::line_sorted(&Value::Object(stated));
            let stated = match f.name.as_str() {
                JOINED => JOINED_BOUNDS.to_owned(),
                _ => format!("\"{stands}\": {stated}"),
            };
            let words = argv.iter().map(|word| Value::String(word.as_str().into()));
            cases.push(Made {
                name: f.name.clone(),
                shard: shard_of(&f.name),
                form: f.command,
                violation: f.expected == Expected::Violation,
                port,
                pin: json::line(pin),
                command: json::line(&Value::Array(words.collect())),
                tail,
                log,
                inputs,
                digests: digests.join(", "),
                trace: f.trace.as_ref().map(count),
                after: f.after.as_ref().map(count),
                stated,
            });
        }
        Runner {
            cases,
            registry,
            registry_sha256,
            models,
        }
    })
}

impl Runner {
    pub(super) fn case(&self, name: &str) -> &Made {
        let found = self.cases.iter().find(|case| case.name == name);
        found.unwrap_or_else(|| panic!("the runner lists no case {name}"))
    }

    /// The cases of `shard`, or every case, in the runner's order.
    pub(super) fn selected(&self, shard: Option<usize>) -> Vec<&Made> {
        let picked = |case: &&Made| shard.is_none_or(|shard| case.shard == shard);
        self.cases.iter().filter(picked).collect()
    }

    /// The names of `selected(shard)` in name order.
    pub(super) fn names(&self, shard: Option<usize>) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .selected(shard)
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        names.sort_unstable();
        names
    }

    /// The first case in name order that `picked` holds for.
    pub(super) fn first(&self, shard: Option<usize>, picked: impl Fn(&Made) -> bool) -> &Made {
        let names = self.names(shard);
        let found = names
            .iter()
            .map(|name| self.case(name))
            .find(|case| picked(case));
        found.expect("a case of the kind")
    }
}

impl Made {
    /// The case's result with `members` replacing or adding to its own; a `None` removes a member.
    /// The case's directory under `output` stands in the command as JSON text.
    pub(super) fn result(&self, output: &str, members: &[(&str, Option<&str>)]) -> String {
        let (expected, status) = match (self.violation, self.form) {
            (true, Form::Replay) => ("violation", 101),
            (true, _) => ("violation", 1),
            (false, _) => ("ok", 0),
        };
        let port = self.port.map_or("null".to_owned(), |port| port.to_string());
        let place = json::line(&Value::String(format!("{output}/{}", self.name).into()));
        // The judge reads the bounds of traces in the result, where it builds the constants of a case itself.
        let bounds = match self.stated.starts_with("\"trace_bounds\"") {
            true => format!(", {}", self.stated),
            false => String::new(),
        };
        let entry = format!(
            "{{\"case\": \"{}\", \"command\": {}, \"expected\": \"{expected}\", \"returncode\": \
             {status}, \"seconds\": 1.0, \"port\": {port}, \"inputs\": {{{}}}{bounds}{}}}",
            self.name,
            self.command.replace("<case>", &place[1..place.len() - 1]),
            self.digests,
            self.tail
        );
        edited(&entry, members)
    }
}

/// `edited` returns the JSON object `text` with each of `members` set to its JSON text, or removed
/// for `None`. It keeps every other member's text and order.
pub(super) fn edited(text: &str, members: &[(&str, Option<&str>)]) -> String {
    if members.is_empty() {
        return text.to_owned();
    }
    let Ok(Value::Object(parsed)) = json::parse_unique(text) else {
        panic!("{text} is no JSON object");
    };
    let mut parts: Vec<(String, String)> = parsed
        .iter()
        .map(|(key, value)| (key.to_string(), json::line(value)))
        .collect();
    for (key, value) in members {
        let held = parts.iter().position(|(name, _)| name == key);
        match (held, value) {
            (Some(at), Some(value)) => parts[at].1 = (*value).to_owned(),
            (Some(at), None) => drop(parts.remove(at)),
            (None, Some(value)) => parts.push(((*key).to_owned(), (*value).to_owned())),
            (None, None) => {}
        }
    }
    let members: Vec<String> = parts
        .iter()
        .map(|(key, value)| format!("\"{key}\": {value}"))
        .collect();
    format!("{{{}}}", members.join(", "))
}

/// `set` replaces the member at the dotted `path` of `value` with the JSON text `to`, or removes
/// it for `None`.
fn set(value: &mut Value, path: &str, to: Option<&str>) {
    let Value::Object(members) = value else {
        panic!("{path} leads through a value that is no object");
    };
    if let Some((first, rest)) = path.split_once('.') {
        let inner = members.get_mut(first);
        return set(inner.unwrap_or_else(|| panic!("no {first}")), rest, to);
    }
    let mut kept = Object::new();
    let mut found = false;
    for (key, held) in members.iter() {
        if key.to_str() != Some(path) {
            kept.insert(key.clone(), held.clone());
        } else if let Some(to) = to {
            found = true;
            kept.insert(key.clone(), json::parse(to).expect("JSON text"));
        }
    }
    if let (false, Some(to)) = (found, to) {
        kept.insert(path, json::parse(to).expect("JSON text"));
    }
    *members = kept;
}

pub(super) type Edit<'a> = (&'a str, Option<&'a str>);

fn with(text: &str, edits: &[Edit]) -> String {
    let mut value = json::parse_unique(text).expect("JSON text");
    for (path, to) in edits {
        set(&mut value, path, *to);
    }
    json::line(&value)
}

fn variable<'a>(run: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    run.iter()
        .find(|(held, _)| *held == name)
        .map(|(_, value)| *value)
}

fn quoted(value: Option<&str>) -> String {
    value.map_or("null".to_owned(), |value| format!("\"{value}\""))
}

pub(super) fn shard_name(index: usize, run: &[(&str, &str)]) -> String {
    let named = variable(run, "QUINT_HOST_RUN")
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let of = |name: &str| variable(run, name).expect("a GitHub run names both");
            format!("{}-{}", of("GITHUB_RUN_ID"), of("GITHUB_RUN_ATTEMPT"))
        });
    format!("quint-shard-{index}-{named}")
}

/// The identity record of a single run, or of the shard `shard` under its run, with `edits`.
pub(super) fn identity(shard: Option<(usize, &[(&str, &str)])>, edits: &[Edit]) -> String {
    let runner = runner();
    let java = declared("java", "version");
    let tree = |tool: &str, files: usize| {
        format!(
            "{{\"sha256\": \"{}\", \"files\": {files}}}",
            declared(tool, "install")
        )
    };
    let shard = shard.map_or(String::new(), |(index, run)| {
        let named = match variable(run, "QUINT_HOST_RUN") {
            Some(host) => format!(
                "\"host\": {{\"QUINT_HOST_RUN\": \"{host}\"}}, \"registry\": \"{}\"",
                runner.registry_sha256
            ),
            None => {
                let pairs: Vec<String> = run
                    .iter()
                    .map(|(name, value)| format!("\"{name}\": \"{value}\""))
                    .collect();
                format!("\"ci\": {{{}}}", pairs.join(", "))
            }
        };
        format!(
            ", \"shard\": {{\"index\": {index}, {named}, \"output\": \"/producer/{index}/quint\", \
             \"executable\": \"{QUINT}\"}}"
        )
    });
    let text = format!(
        "{{\"java\": {{\"path\": \"/made/jdk/bin/java\", \"version\": \"openjdk version \
         \\\"{java}\\\" 2026-08-18 LTS\", \"install\": {}}}, \"node\": {{\"path\": \
         \"/made/node/bin/node\", \"version\": \"{}\", \"install\": {}}}, \"apalache\": {{\"path\": \
         \"/made/home/apalache-dist\", \"install\": {}}}, \"quint\": {{\"path\": \"{QUINT}\", \
         \"version\": \"{}\", \"apalache\": \"{}\", \"install\": {}}}, \"models\": {}{shard}}}",
        tree("java", 249),
        declared("node", "version"),
        tree("node", 4797),
        tree("apalache", 4),
        declared("quint", "version"),
        declared("apalache", "version"),
        tree("quint", 4678),
        runner.models
    );
    format!("{}\n", with(&text, edits))
}

/// The members of a results record ahead of its results, for a single run or a shard's `run`.
pub(super) fn head(run: Option<&[(&str, &str)]>, edits: &[Edit]) -> String {
    let run = run.map_or(String::new(), |run| {
        let of = |name: &str| quoted(variable(run, name));
        format!(
            ", \"date\": \"{STARTED}\", \"ci\": {{\"GITHUB_RUN_ID\": {}, \"GITHUB_RUN_ATTEMPT\": \
             {}}}, \"host\": {{\"QUINT_HOST_RUN\": {}}}",
            of("GITHUB_RUN_ID"),
            of("GITHUB_RUN_ATTEMPT"),
            of("QUINT_HOST_RUN")
        )
    });
    let text = format!(
        "{{\"quint\": \"{}\", \"runtime\": \"openjdk version \\\"{}\\\" 2026-08-18 LTS\\n\", \
         \"complete\": true, \"failure\": null, \"dirty\": [], \"revision\": \"{ZERO}\"{run}}}",
        declared("quint", "version"),
        declared("java", "version")
    );
    let edited = with(&text, edits);
    edited[1..edited.len() - 1].to_owned()
}

/// The lane's record of the runner's command, with the `--case` pairs of `shard` after it.
pub(super) fn argv(
    output: &str,
    workers: Option<u64>,
    shard: Option<usize>,
    program: &str,
) -> String {
    let declared = json::line(member(&runner().registry, "workers"));
    let workers = workers.map_or(declared, |workers| workers.to_string());
    let mut lines: Vec<String> = [
        program,
        "scripts/tool.sh",
        "quint-check",
        "--quint",
        QUINT,
        "--workers",
        &workers,
        "--output",
        output,
    ]
    .map(str::to_owned)
    .to_vec();
    if shard.is_some() {
        let names = runner().names(shard);
        lines.extend(
            names
                .iter()
                .flat_map(|name| ["--case".to_owned(), (*name).to_owned()]),
        );
    }
    format!("{}\n", lines.join("\n"))
}

pub(super) fn make(path: &Path) {
    let made = DirBuilder::new().mode(0o755).create(path);
    made.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(super) fn put(path: &Path, text: &str) {
    let mut options = OpenOptions::new();
    let file = options.write(true).create_new(true).mode(0o644).open(path);
    let written = file.and_then(|mut file| file.write_all(text.as_bytes()));
    written.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// The files of one run: a single run's evidence or one shard's artifact. A `None` part is left
/// out, and `cases` counts the case directories made, in name order.
pub(super) struct Run {
    pub directory: PathBuf,
    select: Option<usize>,
    output: String,
    pub identity: Option<String>,
    pub pins: Option<String>,
    pub argv: Option<String>,
    pub exit: Option<String>,
    pub text: Option<String>,
    pub head: Option<String>,
    /// Each pair is a case's name and the result that stands in the place of its own.
    pub replace: Vec<(String, String)>,
    pub cases: Option<usize>,
    /// Each triple is a case, a file of its directory and the text the file holds.
    pub texts: Vec<(String, String, String)>,
    /// Each triple is a case, a file of its directory and the target the file links to.
    pub links: Vec<(String, String, String)>,
}

impl Run {
    pub(super) fn single(scratch: &Path) -> Self {
        let directory = scratch.join("evidence");
        let output = format!("{}/quint", directory.display());
        Self {
            identity: Some(identity(None, &[])),
            pins: Some("- quint\n".into()),
            argv: Some(argv(&output, None, None, "bash")),
            head: Some(head(None, &[])),
            ..Self::blank(directory, None, output)
        }
    }

    pub(super) fn shard(scratch: &Path, index: usize, run: &[(&str, &str)]) -> Self {
        let directory = scratch.join("evidence/shards").join(shard_name(index, run));
        let output = format!("/producer/{index}/quint");
        Self {
            identity: Some(identity(Some((index, run)), &[])),
            argv: Some(argv(&output, None, Some(index), "bash")),
            head: Some(head(Some(run), &[])),
            ..Self::blank(directory, Some(index), output)
        }
    }

    fn blank(directory: PathBuf, select: Option<usize>, output: String) -> Self {
        Self {
            directory,
            select,
            output,
            identity: None,
            pins: None,
            argv: None,
            exit: Some("0\n".into()),
            text: Some("All expected outcomes verified.\n".into()),
            head: None,
            replace: Vec::new(),
            cases: Some(0),
            texts: Vec::new(),
            links: Vec::new(),
        }
    }

    /// The run with a directory of every selected case.
    pub(super) fn whole(mut self) -> Self {
        self.cases = Some(usize::MAX);
        self
    }

    /// The case directories reach `name`, and `members` are edited into that case's result.
    pub(super) fn one(&mut self, name: &str, members: &[(&str, Option<&str>)]) {
        let runner = runner();
        let at = runner
            .names(self.select)
            .iter()
            .position(|held| *held == name);
        self.cases = Some(at.expect("a selected case") + 1);
        let result = runner.case(name).result(&self.output, members);
        self.replace.push((name.to_owned(), result));
    }

    /// `write` makes the run's directory and writes its files into it.
    pub(super) fn write(&self) {
        let runner = runner();
        make(&self.directory);
        for (name, part) in [
            ("identity.json", &self.identity),
            ("pins.txt", &self.pins),
            ("quint.argv", &self.argv),
            ("quint.exit", &self.exit),
            ("quint.txt", &self.text),
        ] {
            if let Some(text) = part {
                put(&self.directory.join(name), text);
            }
        }
        if let Some(head) = &self.head {
            let results: Vec<String> = runner
                .selected(self.select)
                .into_iter()
                .map(|case| {
                    let replaced = self.replace.iter().find(|(name, _)| *name == case.name);
                    replaced
                        .map_or_else(|| case.result(&self.output, &[]), |(_, text)| text.clone())
                })
                .collect();
            let record = format!("{{{head}, \"results\": [{}]}}\n", results.join(", "));
            put(&self.directory.join("results.json"), &record);
        }
        let Some(first) = self.cases else {
            return;
        };
        let quint = self.directory.join("quint");
        make(&quint);
        for name in runner.names(self.select).into_iter().take(first) {
            let case = runner.case(name);
            let directory = quint.join(name);
            make(&directory);
            let own =
                |held: &(String, String, String), file: &str| held.0 == name && held.1 == file;
            let files = case
                .inputs
                .iter()
                .map(|(file, text)| (file.as_str(), text.as_str()));
            for (file, text) in files.chain([("quint.log", case.log.as_str())]) {
                let path = directory.join(file);
                if let Some((_, _, target)) = self.links.iter().find(|held| own(held, file)) {
                    symlink(target, &path).expect("the link is made");
                } else {
                    let own_text = self.texts.iter().find(|held| own(held, file));
                    put(&path, own_text.map_or(text, |(_, _, text)| text));
                }
            }
        }
    }
}
