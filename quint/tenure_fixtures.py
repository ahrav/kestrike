"""Tenure model traces for the replay against `ServingAuthority` and the `Fencer` sequences: directed recipes.

Each trace is one `quint run --mbt` of `tenure.qnt` that follows one `RECIPES` entry of this file from the root the
entry names: `init`, the model's initial state, from which the first acquisition runs, or `reclaimInit`, whose owner
`h1` serves past the fencing boundary of its fresh activation at `E = 1` beside two enrolled standbys, from which the
restarts and the takeovers run. Every trace records under `#meta.tenure` the model's digest, its root and its recipe,
and the Rust replay refuses a trace whose digest differs from the model's. Generation refuses a trace whose states
equal another trace's and a recipe that names an action outside `ACTIONS`, the actions the replay maps to a Rust call.

    python3 quint/tenure_fixtures.py --quint QUINT --output DIRECTORY [--jobs N] [--timeout SECONDS]

Generation refuses a DIRECTORY that holds any entry. Each trace's Quint inputs stay in a working directory of its own
beside the trace, and only the top-level `*.itf.json` files belong in
`crates/kestrike/src/failover/tenure_replay_fixtures`.
"""

import argparse
import concurrent.futures
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace

SOURCE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("tenure_check", SOURCE / "tenure_check.py")
if _spec is None or _spec.loader is None:
    raise RuntimeError("cannot load tenure_check.py")
tenure_check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(tenure_check)

FIXTURES = "crates/kestrike/src/failover/tenure_replay_fixtures"
# The two roots a trace starts from, by the name its metadata records, and the model action that is each one.
ROOTS = {"fresh": "init", "serving": "reclaimInit"}
# The model actions the replay maps to a Rust call or to a write of its own; a recipe names no other.
ACTIONS = frozenset({
    "start", "decideAny", "decideOf", "reply", "timeout", "command", "observe", "freshReport", "freshWrite",
    "restartRecords", "restartReady", "restartReport1", "restartBump", "restartPreempt", "restartRegister",
    "restartReread", "restartLineagePreempt", "restartReport2", "restartDeviceFail", "takeoverStart",
    "takeoverReport1", "takeoverPreempt", "takeoverCrash", "nameStandby"})
SEED = 0x7e00
# `--timeout` defaults to `TIMEOUT` seconds per `quint run`.
TIMEOUT = 300


def _own(p, tail=("restartPreempt({p}, false)", "restartReport2({p})")):
    """Restart `p` of `h1` from its record read through its acknowledged bump, then `tail`."""
    return ['restartRecords("h1")', f"restartReady({p})", f"restartReport1({p})", f"restartBump({p})", "decideAny",
            f"reply({p})"] + [step.format(p=p) for step in tail]


_CAS = ['takeoverStart("h2")', "decideAny", "reply(2)"]
_TAKEN = _CAS + ["takeoverReport1(2)", "takeoverPreempt(2)", "restartReport2(2)"]
_WITHDRAWN = ['observe(1, "planned")']
# `h2`'s restart through Report #1, which shows `h1`'s recorded pair holding, and its lineage arm to Report #2.
_ARM_REPORT = ['restartRecords("h2")', "restartReady(3)", "restartReport1(3)"]
_ARM = tenure_check.arm(3)
_FRESH = ['start("h1")', "decideAny", "reply(1)", "freshReport(1)", "freshWrite(1)"]
# Each directed trace: its root and its recipe.
RECIPES = {
    "fresh_activates": ("fresh", _FRESH + ["command(1)", 'observe(1, "newerFence")']),
    "fresh_reply_lost": ("fresh", ['start("h1")', "decideAny", "timeout(1)"]),
    "fresh_timeout_then_commit": ("fresh", ['start("h1")', "timeout(1)", "decideAny"]),
    "takeover_reaches_fb": ("serving", _TAKEN + ["command(2)", "command(1)", 'observe(1, "laterTenure")',
                                                  "command(2)"]),
    "takeover_unnamed_refuses": ("serving", ['takeoverStart("h3")', 'takeoverStart("h2")', "decideAny", "reply(3)",
                                             "takeoverReport1(3)", "takeoverPreempt(3)", "restartReport2(3)"]),
    "takeover_stale_designation": ("serving", ['takeoverStart("h2")', 'nameStandby("h3")', "decideAny", "reply(2)"]),
    "takeover_reply_lost_then_arm": ("serving", ['takeoverStart("h2")', "decideAny", "timeout(2)"] + _ARM_REPORT
                                     + _ARM + ["command(3)"]),
    "takeover_crash_then_arm": ("serving", _CAS + ["takeoverCrash(2)"] + _ARM_REPORT + _ARM),
    "takeover_crash_registered_then_arm": ("serving", _CAS + ["takeoverReport1(2)", "takeoverCrash(2)"] + _ARM_REPORT
                                           + _ARM),
    "takeover_chain_recovers": ("serving", _CAS + ["takeoverCrash(2)", 'nameStandby("h3")', 'takeoverStart("h3")',
                                                   "decideAny", "reply(3)", "takeoverReport1(3)", "takeoverPreempt(3)",
                                                   "restartReport2(3)"]),
    "takeover_paused_refuses_later_holder": ("serving", _CAS + ['nameStandby("h3")', 'takeoverStart("h3")',
                                                                "decideAny", "reply(3)", "takeoverReport1(3)",
                                                                "takeoverPreempt(3)", "restartReport2(3)",
                                                                "takeoverReport1(2)"]),
    "arm_register_fails": ("serving", ['takeoverStart("h2")', "decideAny", "timeout(2)"] + _ARM_REPORT
                           + ["restartBump(3)", "decideAny", "reply(3)", "restartDeviceFail(3)"]),
    "arm_preempt_fails": ("serving", ['takeoverStart("h2")', "decideAny", "timeout(2)"] + _ARM_REPORT
                          + ["restartBump(3)", "decideAny", "reply(3)", "restartRegister(3)", "restartReread(3)",
                             "restartDeviceFail(3)"]),
    "restart_reaches_fb": ("serving", _WITHDRAWN + _own(2) + ["command(2)"]),
    "restart_ready_fails_then_rerun": ("serving", _WITHDRAWN + ['restartRecords("h1")', "restartDeviceFail(2)"]
                                       + _own(3)),
    "restart_report1_fails": ("serving", _WITHDRAWN + ['restartRecords("h1")', "restartReady(2)",
                                                       "restartDeviceFail(2)"]),
    "restart_preempt_fails_then_rerun": ("serving", _WITHDRAWN + _own(2, ("restartDeviceFail({p})",)) + _own(3)),
    "restart_report2_fails": ("serving", _WITHDRAWN + _own(2, ("restartPreempt({p}, false)",
                                                                "restartDeviceFail({p})"))),
    "restart_reply_lost_then_rerun": ("serving", _WITHDRAWN + _own(2, ())[:-1] + ["timeout(2)"] + _own(3)),
    "restart_timeout_then_commit": ("serving", _WITHDRAWN + _own(2, ())[:-2] + ["timeout(2)", "decideAny"]
                                    + _own(3)),
    "restart_wins_the_race": ("serving", _WITHDRAWN + ['restartRecords("h1")', "restartReady(2)",
                                                       "restartReport1(2)", 'takeoverStart("h2")', "restartBump(2)",
                                                       "decideOf(2)", "decideOf(3)", "reply(2)", "reply(3)",
                                                       "restartPreempt(2, false)", "restartReport2(2)"]),
    "takeover_wins_the_race": ("serving", _WITHDRAWN + ['restartRecords("h1")', "restartReady(2)",
                                                        "restartReport1(2)", 'takeoverStart("h2")', "restartBump(2)",
                                                        "decideOf(3)", "decideOf(2)", "reply(2)", "reply(3)",
                                                        "takeoverReport1(3)", "takeoverPreempt(3)",
                                                        "restartReport2(3)"]),
}


def executable(quint):
    """The absolute path of the Quint executable `quint` names: a path with a slash from the caller's directory, or a
    bare name on `PATH`."""
    if os.sep in quint:
        return str(Path(quint).resolve())
    found = shutil.which(quint)
    if found is None:
        raise ValueError(f"{quint}: no executable of that name on PATH")
    return os.path.abspath(found)


def run(quint, directory, root, recipe, model, timeout):
    """Write the trace of `recipe` from `root` into the new directory `directory` and return it. The model copy Quint
    runs must have the SHA-256 `model`, and `timeout` bounds the run in seconds, or None for no bound."""
    outside = sorted({re.match(r"\w+", action)[0] for action in recipe} - ACTIONS)
    if outside:
        raise ValueError(f"{directory.name}: the recipe names {outside}, which the replay maps to no Rust call")
    # `tenure_check.inputs` writes the whole model text for a `typecheck` case; the trace records its digest.
    case = SimpleNamespace(name=directory.name, command="typecheck", mutations=[],
                           extra=f"  action caseInit = {ROOTS[root]}\n", recipe=recipe,
                           settings={"BOUND": str(len(recipe))})
    directory.mkdir(parents=True)
    for filename, text in tenure_check.inputs(case, SOURCE).items():
        (directory / filename).write_text(text)
    if hashlib.sha256((directory / "tenure.qnt").read_bytes()).hexdigest() != model:
        raise ValueError(f"{directory.name}: the model copy differs from the model whose digest the trace records")
    raw = directory / "quint.itf.json"
    subprocess.run([quint, "run", "case.qnt", "--main", "coreCase", "--init", "caseInit", "--step", "recipe",
                    "--backend", "typescript", "--mbt", "--invariant", "safety", "--seed", hex(SEED),
                    "--max-samples", "1", "--max-steps", str(len(recipe)), "--n-traces", "1", "--out-itf", str(raw)],
                   cwd=directory, check=True, timeout=timeout, stdout=subprocess.DEVNULL)
    try:
        data = json.loads(raw.read_text())
        if not isinstance(data["#meta"]["format"], str):
            raise ValueError("the ITF format is not a string")
        states = data["states"]
        if not isinstance(states, list) or not all(isinstance(state, dict) for state in states):
            raise ValueError("the states are not a list of objects")
    except (OSError, ValueError, KeyError, TypeError, RecursionError) as error:
        raise ValueError(f"{directory.name}: Quint wrote no readable trace: {error}") from error
    if len(states) != len(recipe) + 1:
        raise ValueError(f"{directory.name}: the trace stopped before its final action")
    return data


def fixtures():
    """Each committed trace: its model and the root, seed, recipe and step count it records under `#meta.tenure`."""
    return {name: ("tenure.qnt", {"root": root, "seed": hex(SEED), "recipe": recipe, "steps": len(recipe)})
            for name, (root, recipe) in RECIPES.items()}


def generate(quint, output, jobs=1, timeout=None):
    """Write every trace `fixtures` declares into `output`, `jobs` Quint runs at a time, each bounded by `timeout`
    seconds or by none for None. An `output` that holds any entry is refused before any run. Each trace is written
    in its working directory and then renamed over its name in `output`."""
    if output.exists() and any(output.iterdir()):
        raise ValueError("the output directory holds entries")
    quint = executable(quint)
    declared = fixtures()
    digest = hashlib.sha256((SOURCE / "tenure.qnt").read_bytes()).hexdigest()

    def one(name):
        _, metadata = declared[name]
        directory = output / name
        data = run(quint, directory, metadata["root"], metadata["recipe"], digest, timeout)
        data["#meta"] = {"format": data["#meta"]["format"], "tenure": {"model_sha256": digest, **metadata}}
        written = directory / (name + ".itf.json")
        written.write_text(json.dumps(data, separators=(",", ":")) + "\n")
        os.replace(written, output / (name + ".itf.json"))
        return name, json.dumps(data["states"], sort_keys=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
        states = dict(pool.map(one, declared))
    seen = {}
    for name, text in states.items():
        if text in seen:
            raise ValueError(f"{name}: its states equal those of {seen[text]}")
        seen[text] = name


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--quint", required=True, help="the Quint executable: a path, or a name on PATH")
    parser.add_argument("--output", type=Path, required=True,
                        help="a new or empty directory; each trace's working directory stays beside it")
    parser.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 1), help="Quint runs at a time")
    parser.add_argument("--timeout", type=int, default=TIMEOUT,
                        help="seconds one Quint run may take; 0 sets no bound, for a caller that bounds the whole run")
    args = parser.parse_args()
    if args.jobs < 1 or args.timeout < 0:
        parser.error("--jobs must be positive and --timeout must not be negative")
    generate(args.quint, args.output.resolve(), args.jobs, args.timeout or None)
