//! The summaries of the lanes the test selection judges, and of the fuzz lanes. Each reads the
//! declared inventory from the tool `select-tests` and the lane's selection report, and prints
//! the selection's verdict with the counts the lane's own lines state.

use std::ffi::OsStr;

use super::envelopes::{asan, qemu};
use super::loom;
use super::report::{Summary, at, escaped, line, red};
use super::values::{Number, at_most, holds, members_of, shown, sorted_items, sum};
use crate::json::{Integer, Object, Value};
use crate::python::{self, same, truthy, type_name};
use crate::selector::{Line, Pattern, STARTED};
use crate::text::{Text, newlines, text};
use crate::tools::json_field::document::{
    Stop, backslashed, get, iterate, join, member, members, parse, string,
};

/// The title of a lane the selection judges.
fn title(lane: &str, module: &Text) -> Text {
    Text::from(match lane {
        "loom" => return text!("Loom ", module),
        "miri" => "Miri ownership corpus",
        "sweep" => "Miri weak-memory sweep",
        "long-run" => "Long-run gate",
        "campaigns" => "Worker campaigns",
        "search" => "ServeCore search, pull-request bound",
        "search-nightly" => "ServeCore search, nightly bounds",
        "asan" => "Address-sanitized library tests",
        "qemu" => "Guest binder in a disposable QEMU guest",
        "isa-x86-64" => "x86-64 architecture qualification",
        "isa-aarch64" => "AArch64 architecture qualification",
        _ => "Workspace suite",
    })
}

/// `selection` is what the report of a run of `lane` names as its selection: the build condition and,
/// for a lane that has one, the module.
fn selection(lane: &str, module: &Text) -> (Text, Option<Text>) {
    match lane {
        "asan" | "miri" | "qemu" => (Text::from(lane), None),
        "sweep" => (Text::from("miri-sweep"), None),
        "workspace" => (Text::from("ordinary"), None),
        "loom" => (Text::from(lane), Some(module.clone())),
        _ => (Text::from("qualified"), Some(Text::from(lane))),
    }
}

/// `another_selection` returns the sentence that names the selection of `report` and the one of
/// `lane`, where they differ. Two lanes that keep their reports under one name are told apart by this
/// alone. A name that the report does not state is not compared. The report's names stand as [`escaped`]
/// gives them.
fn another_selection(report: &Value, lane: &str, module: &Text) -> Option<Text> {
    let Value::Object(report) = report else {
        return None;
    };
    let stated = |key: &str| match report.get(key) {
        Some(Value::String(name)) => Some(name.clone()),
        _ => None,
    };
    let (cfg, module) = selection(lane, module);
    let (stated_cfg, stated_module) = (stated("cfg"), stated("module"));
    let same = stated_cfg.as_ref().is_none_or(|stated| *stated == cfg)
        && (stated_module.is_none() || stated_module == module);
    let named = |names: [Option<Text>; 2]| {
        let names: Vec<Text> = names.into_iter().flatten().collect();
        Text::join(" ", &names)
    };
    (!same).then(|| {
        let held = [stated_cfg, stated_module].map(|name| Some(escaped(name?.as_bytes())));
        let held = named(held);
        let asked = named([Some(cfg), module]);
        text!(
            "the report is of the selection ",
            held,
            ", and the summary of ",
            asked,
            " was asked for"
        )
    })
}

/// `value.get(key)` where it is true, as `value.get(key) or {}` leaves an object to read.
pub(super) fn true_member<'v>(value: &'v Value, key: &str) -> Result<Option<&'v Value>, Stop> {
    Ok(get(value, key)?.filter(|found| truthy(found)))
}

/// `inner.get(key)` as a line shows it, where an absent `inner` is an empty object.
pub(super) fn within(inner: Option<&Value>, key: &str) -> Result<Text, Stop> {
    Ok(shown(match inner {
        Some(inner) => get(inner, key)?,
        None => None,
    }))
}

/// `counts.get(key, 0)` as a line shows it, where an absent `counts` is an empty object.
pub(super) fn count(counts: Option<&Value>, key: &str) -> Result<Text, Stop> {
    let found = match counts {
        Some(counts) => get(counts, key)?,
        None => None,
    };
    Ok(found.map_or_else(|| Text::from("0"), |found| shown(Some(found))))
}

/// The names of `value`'s items, each in backquotes, with `, ` between each two.
pub(super) fn quoted(value: &Value, what: &str) -> Result<Text, Stop> {
    let items = iterate(value, what)?;
    let names: Vec<Text> = items
        .iter()
        .map(|name| text!("`", shown(Some(name)), "`"))
        .collect();
    Ok(Text::join(", ", &names))
}

/// Prints the summary of a fuzz lane or of a lane the selection judges.
///
/// # Errors
///
/// `summarized` ends with exit 1 behind a red heading where the tool `select-tests` gives no
/// inventory and where the report is of another lane's selection, and refuses, behind the lines it
/// printed, an inventory or a report of another
/// form than the lane's lines read.
pub(super) fn summarized(summary: &Summary<'_>, out: &mut String) -> Result<(), Stop> {
    let words = ["bash", "scripts/tool.sh", "select-tests", "inventory"].map(OsStr::new);
    let listed = (summary.host.run)(&words)?;
    if listed.code != 0 {
        let last = Text::from(listed.stderr.as_str()).splitlines().pop();
        let reason = last.unwrap_or_else(|| Text::from(format!("exit {}", listed.code).as_str()));
        let stated = match summary.failed() {
            Some(failure) => failure.clone(),
            None => text!("the declared inventory was not read: ", reason),
        };
        let heading = text!("### ", summary.lane, ": red\n- revision ", summary.revision);
        line(out, &text!(heading, "\n- reason: ", stated))?;
        return Err(Stop::exit(1, ""));
    }
    let inventory = parse(&listed.stdout, "the declared inventory")?;
    let lane = summary.lane.to_str().unwrap_or_default();
    if lane == "fuzz" || lane == "fuzz-smoke" {
        return fuzz(summary, &inventory, out);
    }
    let title = title(lane, &summary.module);
    let Some(report) = summary.load("report.json")? else {
        let selection = summary.load("selection.json")?;
        let selection = selection.as_ref().filter(|selection| truthy(selection));
        let verdict = match selection {
            Some(selection) => at(selection, "verdict")?,
            None => Text::from("not reached"),
        };
        let reason = summary.reason(selection, "the run was not judged")?;
        let rest = text!("listing ", verdict, "; run not judged; reason: ", reason);
        return line(out, &red(summary, &title, &rest));
    };
    if let Some(reason) = another_selection(&report, lane, &summary.module) {
        line(out, &red(summary, &title, &text!("reason: ", reason)))?;
        return Err(Stop::exit(1, ""));
    }
    // A failure behind a credited report makes the lane red; a refused report keeps its verdict.
    let failed_after_credit = summary.failure.is_some()
        && matches!(members(&report, &["verdict"])?, Value::String(verdict) if *verdict == "credited");
    let heading = if failed_after_credit {
        Text::from("red")
    } else {
        text!("selection ", at(&report, "verdict")?)
    };
    line(out, &text!("### ", title, ": ", heading))?;
    let baseline = at(&report, "baseline")?;
    line(
        out,
        &text!(
            "- revision ",
            summary.revision,
            "; census baseline ",
            baseline
        ),
    )?;
    if failed_after_credit {
        let failure = summary.failure.as_ref().expect("a failure stands");
        line(out, &text!("- reason: ", failure))?;
    }
    let targets = members(&report, &["targets"])?;
    let qualified = members(&inventory, &["qualified"]);
    if lane == "loom" {
        loom::lines(summary, &inventory, targets, out)?;
    } else if lane == "sweep" {
        sweep(summary, &inventory, targets, out)?;
    } else if holds(qualified?, lane)? {
        self::qualified(summary, &inventory, &report, targets, out)?;
    } else if lane == "asan" {
        asan(summary, targets, out)?;
    } else if lane == "qemu" {
        qemu(summary, &inventory, targets, out)?;
    } else if lane == "miri" {
        miri(summary, &inventory, targets, out)?;
    } else {
        workspace(summary, &inventory, targets, out)?;
    }
    let reason = members(&report, &["reason"])?;
    if truthy(reason) {
        line(out, &text!("- reason: ", shown(Some(reason))))?;
    }
    Ok(())
}

/// `targets.get(name, {})`: the counts of the target `name`, or `None` for an absent one.
pub(super) fn counts_of<'v>(targets: &'v Value, name: &Value) -> Result<Option<&'v Value>, Stop> {
    let targets = members_of(targets, "the targets")?;
    match name {
        Value::String(name) => Ok(targets.get_text(name)),
        Value::Array(_) | Value::Object(_) => Err(Stop::refused(format!(
            "a {} names no target",
            type_name(name)
        ))),
        _ => Ok(None),
    }
}

fn fuzz(summary: &Summary<'_>, inventory: &Value, out: &mut String) -> Result<(), Stop> {
    let smoke = if summary.lane == "fuzz-smoke" {
        " smoke"
    } else {
        ""
    };
    let title = text!("Frame, campaign and parser fuzz", smoke);
    let declared = member(members(inventory, &["qualified"])?, &summary.lane)?;
    let mut seconds: Vec<(Text, &Value)> = Vec::new();
    let rows = iterate(members(declared, &["rows"])?, "the lane's rows")?;
    for row in rows.iter() {
        let target = members(row, &["target"])?;
        if matches!(target, Value::Array(_) | Value::Object(_)) {
            return Err(Stop::refused(format!(
                "a {} names no target",
                type_name(target)
            )));
        }
        let declared = members(row, &["seconds"])?;
        if let Value::String(name) = target {
            seconds.retain(|(held, _)| held != name);
            seconds.push((name.clone(), declared));
        }
    }
    let loaded = summary.load("fuzz.json")?.filter(truthy);
    let empty = Value::Object(Object::new());
    let result = loaded.as_ref().unwrap_or(&empty);
    if !finished(summary, result)? {
        let reason = summary.failed().cloned();
        let reason = reason.unwrap_or_else(|| Text::from("the run did not finish"));
        return line(out, &red(summary, &title, &text!("reason: ", reason)));
    }
    let stable = (summary.host.env)("STABLE")
        .ok_or_else(|| Stop::refused("the environment holds no STABLE"))?;
    let mut toolchain = std::ffi::OsString::from("+");
    toolchain.push(stable);
    let words = [
        OsStr::new("cargo"),
        &toolchain,
        OsStr::new("fuzz"),
        OsStr::new("--version"),
    ];
    let version = Text::from((summary.host.run)(&words)?.stdout.as_str()).strip();
    line(out, &text!("### ", title, ": passed"))?;
    line(out, &text!("- revision ", summary.revision))?;
    let seeds = at(result, "seeds")?;
    let frame = seconds.iter().find(|(name, _)| *name == "frame");
    let (_, frame) = frame.ok_or_else(|| Stop::refused("no row declares the target frame"))?;
    let (runs, took) = (at(result, "runs")?, at(result, "seconds")?);
    let requested = text!(seeds, " seed files, ", shown(Some(frame)), " s requested, ");
    line(
        out,
        &text!(
            "- ",
            version,
            ", sanitizer address, ",
            requested,
            runs,
            " executions in ",
            took,
            " s"
        ),
    )?;
    line(
        out,
        &Text::from("- claims robustness only: parse never panics and accepted frames re-encode"),
    )?;
    let campaign = members(result, &["campaign"])?;
    let ran = text!(
        at(campaign, "runs")?,
        " runs in ",
        at(campaign, "seconds")?,
        " s"
    );
    line(
        out,
        &text!(
            "- campaign: instrumented worker, ",
            at(campaign, "seeds")?,
            " seeds each passed, wrong-byte control audited before its abort, ",
            ran,
            ", none failed, ",
            at(campaign, "nonseed_pass")?,
            " generated passes"
        ),
    )?;
    for (name, parser) in sorted_items(members(result, &["parsers"])?, "the parsers")? {
        let ran = text!(
            at(parser, "runs")?,
            " runs in ",
            at(parser, "seconds")?,
            " s"
        );
        line(
            out,
            &text!(
                "- ",
                name,
                ": instrumented worker, ",
                at(parser, "seeds")?,
                " seeds each passed, ",
                ran,
                ", none failed, ",
                at(parser, "nonseed_pass")?,
                " generated passes; the real path against its literal reference"
            ),
        )?;
    }
    Ok(())
}

/// Whether the fuzz record `result` shows a finished run: no failure stands, the runs pass the
/// seeds and one, a campaign stands, and the parsers are `record` and `wire` alone.
fn finished(summary: &Summary<'_>, result: &Value) -> Result<bool, Stop> {
    if summary.failed().is_some() {
        return Ok(false);
    }
    let zero = Value::Integer(Integer::from(0u64));
    let runs = get(result, "runs")?.unwrap_or(&zero);
    let seeds = get(result, "seeds")?.unwrap_or(&zero);
    let one = Integer::from(1u64);
    // When `seeds` is 4,300 nines, `seeds + 1` exceeds the reader's digit limit. The bound
    // `runs <= seeds` includes every whole `runs` value the reader accepts.
    let past = match Number::of(seeds, "the seeds")? {
        Number::Whole(whole) => Value::Integer(Integer::sum([&whole, &one]).unwrap_or(whole)),
        real => real.plus(&Number::Whole(one))?.value(),
    };
    if at_most(runs, &past)? || !holds(result, "campaign")? {
        return Ok(false);
    }
    let parsers = match get(result, "parsers")? {
        Some(parsers) => iterate(parsers, "the parsers")?.into_owned(),
        None => Vec::new(),
    };
    let mut names: Vec<&Value> = Vec::new();
    for name in &parsers {
        if matches!(name, Value::Array(_) | Value::Object(_)) {
            return Err(Stop::refused(format!(
                "a {} names no parser",
                type_name(name)
            )));
        }
        if !names.iter().any(|held| same(held, name)) {
            names.push(name);
        }
    }
    let named = |word: &str| {
        names
            .iter()
            .any(|name| matches!(name, Value::String(text) if *text == word))
    };
    Ok(names.len() == 2 && named("record") && named("wire"))
}

fn sweep(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let declared = members(inventory, &["miri_sweep"])?;
    let counts = counts_of(targets, members(inventory, &["miri", "target"])?)?;
    let tests = members(declared, &["tests"])?;
    let kernels = python::len(tests)
        .ok_or_else(|| Stop::refused(format!("a {} of tests has no length", type_name(tests))))?;
    let seeds = at(declared, "seeds")?;
    let executed = count(counts, "executed")?;
    line(
        out,
        &text!(
            "- ",
            executed,
            " executions: ",
            kernels,
            " kernels over seeds 0..",
            seeds,
            " under -Zmiri-many-seeds with default weak-memory emulation and preemption"
        ),
    )?;
    line(out, &text!("- kernels: ", quoted(tests, "the tests")?))?;
    line(
        out,
        &Text::from(
            "- seeds are samples of schedules and weak-memory outcomes; SC-fence weakening evidence \
             belongs to the RC11 lanes, and the publication bracket's physical clock sample lies \
             outside these kernels",
        ),
    )?;
    line(
        out,
        &Text::from(
            "- open in this lane: removing the sequence bracket's Release fence went undetected \
             over all 64 seeds",
        ),
    )?;
    summary.pins(out)
}

fn qualified(
    summary: &Summary<'_>,
    inventory: &Value,
    report: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let declared = member(members(inventory, &["qualified"])?, &summary.lane)?;
    let target = members(declared, &["target"])?;
    let counts = counts_of(targets, target)?;
    let side = if truthy(members(declared, &["ignored"])?) {
        "among the ignored cases of"
    } else {
        "in"
    };
    let rows = iterate(members(declared, &["rows"])?, "the lane's rows")?;
    let mut selected = 0usize;
    for row in rows.iter() {
        let tests = members(row, &["tests"])?;
        selected += python::len(tests).ok_or_else(|| {
            Stop::refused(format!("a {} of tests has no length", type_name(tests)))
        })?;
    }
    let executed = text!(
        count(counts, "executed")?,
        " of ",
        selected,
        " selected cases executed"
    );
    let place = text!(" by exact ID ", side, " ", shown(Some(target)), ", ");
    line(
        out,
        &text!(
            "- ",
            executed,
            place,
            count(counts, "filtered")?,
            " filtered out"
        ),
    )?;
    let judged = true_member(report, "rows")?;
    let judged = match judged {
        Some(judged) => iterate(judged, "the report's rows")?.into_owned(),
        None => Vec::new(),
    };
    if judged.is_empty() {
        // An unjudged lane prints each declared row as blocked, once every row is an object.
        for row in rows.iter() {
            members_of(row, "a declared row")?;
        }
        for row in rows.iter() {
            let named = text!("- row ", at(row, "id")?, " (", at(row, "kind")?, "): ");
            line(out, &text!(named, "blocked: the run was not judged"))?;
        }
    }
    for row in &judged {
        let named = text!("- row ", at(row, "id")?, " (", at(row, "kind")?, "): ");
        let verdict = if truthy(members(row, &["credited"])?) {
            Text::from("credited")
        } else {
            text!(
                "blocked: ",
                join("; ", members(row, &["reasons"])?, "the row's reasons")?
            )
        };
        line(out, &text!(named, verdict))?;
    }
    let mut patterns = Vec::new();
    for row in rows.iter() {
        if let Some(witnesses) = get(row, "witnesses")? {
            patterns.extend(iterate(witnesses, "the row's witnesses")?.into_owned());
        }
        if holds(row, "bound")? {
            patterns.push(members(row, &["bound"])?.clone());
        }
    }
    if let Some(run) = summary.record("run.txt")? {
        let run = newlines(String::from_utf8_lossy(&run).into_owned());
        for printed in Text::from(run.as_str()).splitlines() {
            let printed = printed.strip();
            // Without capture, libtest leaves a case's start line open, so the case's first output line
            // stands behind its name. What stands there on an outcome line is libtest's own verdict.
            let behind = printed
                .to_str()
                .filter(|line| !matches!(Line::read(line, false), Line::Outcome(..)))
                .and_then(|line| STARTED.captures(line)?.get(3))
                .map(|output| Text::from(output.as_str()));
            for read in std::iter::once(printed).chain(behind) {
                if matched(&patterns, &read)? {
                    line(out, &text!("- ", read))?;
                    break;
                }
            }
        }
    }
    let lane = summary.lane.to_str().unwrap_or_default();
    if lane.starts_with("isa-") {
        line(
            out,
            &Text::from(
                "- test-build execution counts on this host's CPU: a row's witness line names either its \
                 kernel's count and detected predicate, or the verdict its case read; release-build \
                 code and other CPUs are outside its evidence",
            ),
        )?;
    }
    if lane == "long-run" {
        line(
            out,
            &Text::from(
                "- fixed manifests under the workspace dev profile: the gate's seed and root in its \
                 churn and mixed lines, the scaled seeds and geometries, the warm and slot-reuse \
                 cycles' seeds, the fleet's roots and the suffix trees in their rows; other seeds, \
                 roots, geometries and trees are outside its evidence",
            ),
        )?;
    }
    summary.pins(out)
}

/// Whether one of `patterns`, each a regular expression of the inventory's grammar, is found in
/// `printed`. The patterns are tried in order up to the first that is found.
fn matched(patterns: &[Value], printed: &Text) -> Result<bool, Stop> {
    let Some(printed) = printed.to_str() else {
        return Ok(false);
    };
    for pattern in patterns {
        let pattern = string(pattern, "a witness pattern")?;
        let source = pattern.to_str().ok_or_else(|| {
            Stop::refused(format!(
                "the pattern {} holds a surrogate",
                backslashed(pattern)
            ))
        })?;
        let compiled = Pattern::compile(source)
            .map_err(|refusal| Stop::refused(format!("the pattern {source}: {refusal}")))?;
        let found = compiled
            .search(printed)
            .map_err(|exceeded| Stop::refused(format!("the pattern {source}: {exceeded}")))?;
        if found.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn miri(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let declared = members(inventory, &["miri"])?;
    let counts = counts_of(targets, members(declared, &["target"])?)?;
    let tests = members(declared, &["tests"])?;
    let selected = python::len(tests)
        .ok_or_else(|| Stop::refused(format!("a {} of tests has no length", type_name(tests))))?;
    let executed = text!(count(counts, "executed")?, " of ", selected);
    let ignores = count(counts, "interpreter_ignored")?;
    line(
        out,
        &text!(
            "- ",
            executed,
            " selected IDs executed at seed 0 on one test thread; ",
            ignores,
            " interpreter ignores reconciled against the registry"
        ),
    )?;
    line(out, &text!("- IDs: ", quoted(tests, "the tests")?))?;
    if let Some(controls) = summary.read("controls.txt")? {
        for row in Text::from(controls.as_str()).splitlines() {
            let row = row.to_str().expect("a file read as UTF-8");
            let mut fields = row.split('\t');
            let test = fields.next().unwrap_or_default();
            let (code, diagnostic) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""));
            let ended = text!(": exit ", code, ", diagnostic ", diagnostic);
            line(out, &text!("- control `", test, "`", ended))?;
        }
    }
    for limit in [
        "- detectors: Stacked Borrows aliasing (the default model), data races, weak memory and \
         leaks, all at their defaults, with isolation enabled; no detector is disabled",
        "- limit: one sampled schedule at seed 0; weak-memory emulation bounds store buffers and \
         is incomplete, so an SC-fence weakening can go undetected",
        "- limit: integer-to-pointer casts are accepted without warning across the run; the heap \
         test platform's unmap pointer, rebuilt from a stored address, is the known site, and \
         strict-provenance compatibility is unestablished",
        "- covers interpreted heap and simulated-device paths only",
        "- pins; the native pins are build-time inputs, not interpreted coverage:",
    ] {
        line(out, &Text::from(limit))?;
    }
    summary.pins(out)
}

fn workspace(
    summary: &Summary<'_>,
    inventory: &Value,
    targets: &Value,
    out: &mut String,
) -> Result<(), Stop> {
    let listed = members_of(targets, "the targets")?;
    let zero = Value::Integer(Integer::from(0u64));
    let mut ignored = Vec::new();
    let ordinary = members(inventory, &["ordinary"])?;
    for (name, declared) in members_of(ordinary, "the crates")?.iter() {
        let mut counts = Vec::new();
        let names = iterate(members(declared, &["targets"])?, "a crate's targets")?;
        for target in names.iter() {
            let found = match counts_of(targets, target)? {
                Some(found) => get(found, "observed_ignored")?,
                None => None,
            };
            counts.push(found.unwrap_or(&zero).clone());
        }
        let total = sum(&counts)?.value();
        ignored.push(text!(shown(Some(&total)), " ", name));
    }
    let mut executed = Vec::new();
    for (_, counts) in listed.iter() {
        executed.push(get(counts, "executed")?.unwrap_or(&zero));
    }
    let executed = sum(executed)?.value();
    let per_crate = Text::join(", ", &ignored);
    line(
        out,
        &text!(
            "- ",
            shown(Some(&executed)),
            " executed; ignored per crate: ",
            per_crate
        ),
    )?;
    for (target, counts) in sorted_items(targets, "the targets")? {
        let witnesses = get(counts, "witnesses")?;
        let modules = match witnesses {
            Some(witnesses) => true_member(witnesses, "executed_modules")?,
            None => None,
        };
        if let Some(modules) = modules {
            let executed = modules_of(modules)?;
            let controls = members(members(counts, &["witnesses"])?, &["controls"])?;
            let required = python::len(controls).ok_or_else(|| {
                Stop::refused(format!(
                    "a {} of controls has no length",
                    type_name(controls)
                ))
            })?;
            let named = text!("- ", target, " witnesses: ", required);
            let per_module =
                text!(" required controls executed; tests executed per required module: ");
            line(out, &text!(named, per_module, executed))?;
        }
    }
    summary.pins(out)
}

/// The members of `modules` in the order of their names, each as its name, a space and its
/// count, with `, ` between each two.
pub(super) fn modules_of(modules: &Value) -> Result<Text, Stop> {
    let listed: Vec<Text> = sorted_items(modules, "the executed modules")?
        .into_iter()
        .map(|(module, count)| text!(module, " ", shown(Some(count))))
        .collect();
    Ok(Text::join(", ", &listed))
}
