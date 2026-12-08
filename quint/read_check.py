"""Check the finite volume read model: safety, a reachability witness per outcome, directed runs and one mutation per invariant clause.

The base instance is a record of three commands on a volume that reads one command ahead. The deep instance is a
record of nine commands on a volume that reads seven ahead, the most a volume attaches with, so the read holds
eight commands and a ninth waits for room.
"""

CONSTANTS = {"BOUND": "10", "COMMANDS": "3", "AHEAD": "1"}
DEEP = {"COMMANDS": "9", "AHEAD": "7"}
WITNESSES = ("witnessComplete", "witnessAheadFirst", "witnessKeptIssued", "witnessMerged", "witnessExhausted", "witnessStaleGrant",
             "witnessStaleCancel", "witnessCancelledTwoOut", "witnessDrainedAfterCancel", "witnessCurrentFailed",
             "witnessAheadFailed", "witnessFailedAheadWaits")
DEEP_WITNESSES = ("witnessHeldFull", "witnessCancelledFull", "witnessHandedFull", "witnessComplete")
TWO = ["admit", "grant"]
# The admission and seven grants: eight commands outstanding.
EIGHT = ["admit"] + ["grant"] * 7
RUNS = {
    "read-run-complete": (TWO + ["terminal(1, true)", "grant", "terminal(2, true)", "terminal(3, true)"],
                          "witnessComplete and drained and st.chunks == 3"),
    "read-run-ahead-first": (TWO + ["grant", "terminal(2, true)", "terminal(1, true)", "terminal(3, true)"],
                             "witnessComplete and drained"),
    "read-run-cancel-two-out": (TWO + ["cancel", "terminal(1, true)", "terminal(2, true)"],
                                "witnessDrainedAfterCancel and st.chunks == 0"),
    "read-run-failed-ahead": (TWO + ["terminal(2, false)", "terminal(1, true)"],
                              'witnessAheadFailed and st.ev.handed == List(1) and drained'),
}
DEEP_RUNS = {
    "read-deep-run-complete": (EIGHT + ["terminal(1, true)", "grant"] + [f"terminal({k}, true)" for k in range(2, 10)],
                               "witnessComplete and drained and st.chunks == 9"),
    "read-deep-run-handed-full": (EIGHT + ["grant"] + [f"terminal({k}, true)" for k in range(8, 0, -1)],
                                  "witnessHandedFull and st.ev.issued == 1 and st.cmds == Set(9) and st.chunks == 8"),
    "read-deep-run-cancel-full": (EIGHT + ["cancel"] + [f"terminal({k}, true)" for k in range(1, 9)],
                                  "witnessDrainedAfterCancel and st.chunks == 0"),
    "read-deep-run-failed-ahead": (EIGHT + ["terminal(5, false)"] + [f"terminal({k}, true)" for k in range(1, 5)],
                                   "witnessAheadFailed and st.ev.handed == List(4) and st.cmds == Set(6, 7, 8)"),
    # The terminal of command 1 hands off commands 1 and 2 and meets the failure of command 3: the kept grant issues
    # command 9 at the first hand-off, so the read ends with that command outstanding.
    "read-deep-run-kept-failed-ahead": (EIGHT + ["grant", "terminal(3, false)", "terminal(2, true)", "terminal(1, true)"],
                                        "witnessAheadFailed and st.ev.handed == List(1, 2) and st.ev.issued == 1 "
                                        "and st.cmds == Set(4, 5, 6, 7, 8, 9)"),
}
# The free scheduler's step bound for the deep instance.
DEEP_BOUND = "18"
HELD_GRANT = ("else if (st.issued - st.chunks < 1 + AHEAD) {...st, issued: st.issued + 1",
              "else if (st.issued - st.chunks < 2 + AHEAD) {...st, issued: st.issued + 1")
HELD_KEPT = ("s.kept and s.issued < COMMANDS and s.issued - s.chunks < 1 + AHEAD)",
             "s.kept and s.issued < COMMANDS and s.issued - s.chunks < 2 + AHEAD)")
MUTANTS = {
    "HeldBound-third-command": ("HeldBound", TWO + ["grant"], HELD_GRANT),
    "HeldBound-kept-grant-early": ("HeldBound", TWO + ["grant", "terminal(2, true)"], HELD_KEPT),
    "OneDone-second-done": ("OneDone", TWO + ["cancel", "cancel"],
        ('st\' = if (st.phase == "done") {...st, ev: event("cancel", 0, true, "Stale")}\n      else {...st, phase: "done", dones',
         'st\' = {...st, phase: "done", dones')),
    "OneDone-chunk-after-done": ("OneDone", TWO + ["cancel", "terminal(1, true)"],
        ('    if (s.phase != "reading") s\n    else if (s.done.contains(s.chunks + 1))', '    if (s.done.contains(s.chunks + 1))')),
    "ChunksVerified-ahead-before-current": ("ChunksVerified", TWO + ["terminal(2, true)"],
        ("else if (s.done.contains(s.chunks + 1))", "else if (s.done.contains(s.chunks + 1) or s.done.contains(s.chunks + 2))")),
    "ChunksVerified-failed-command": ("ChunksVerified", ["admit", "terminal(1, false)"],
        ("done: if (ok) st.done.union(Set(k)) else st.done,\n      failed: if (ok) st.failed else st.failed.union(Set(k)),",
         "done: if (ok) st.done.union(Set(k)) else st.done,\n      failed: st.failed, chunks: if (ok) st.chunks else st.chunks + 1,")),
}


def cases(Case):
    yield Case("read-typecheck", command="typecheck", family="read")
    yield Case("read-safety", invariant="safety", family="read")
    for witness in WITNESSES:
        yield Case(f"read-reach-{witness}", invariant="unreached", expected="violation", family="read",
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome) in RUNS.items():
        yield Case(name, invariant="runSafety", family="read", recipe=recipe, settings={"BOUND": str(len(recipe))},
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="read", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (invariant, recipe, mutation) in MUTANTS.items():
        yield Case(f"read-mutant-{name}", invariant=invariant, expected="violation", family="read", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, mutations=[mutation])
    yield Case("read-deep-safety", invariant="safety", family="read", settings={**DEEP, "BOUND": DEEP_BOUND})
    for witness in DEEP_WITNESSES:
        yield Case(f"read-deep-reach-{witness}", invariant="unreached", expected="violation", family="read",
                   settings={**DEEP, "BOUND": DEEP_BOUND}, extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome) in DEEP_RUNS.items():
        settings = {**DEEP, "BOUND": str(len(recipe))}
        yield Case(name, invariant="runSafety", family="read", recipe=recipe, settings=settings,
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="read", recipe=recipe,
                   settings=settings, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    deep_held = EIGHT + ["grant"]
    yield Case("read-deep-mutant-HeldBound-ninth-command", invariant="HeldBound", expected="violation", family="read",
               recipe=deep_held, settings={**DEEP, "BOUND": str(len(deep_held))}, mutations=[HELD_GRANT])


def inputs(case, source):
    text = (source / "read.qnt").read_text()
    for old, new in case.mutations:
        if text.count(old) != 1:
            raise ValueError(f"{case.name}: mutation target is not unique")
        text = text.replace(old, new)
    extra = case.extra
    if case.recipe:
        picks = {}
        for at, action in enumerate(case.recipe):
            picks.setdefault(action, []).append(str(at))
        extra += "  action recipe = any {\n" + "".join(
            f'    all {{ Set({", ".join(turns)}).contains(turn), {action} }},\n' for action, turns in picks.items()) + "  }\n"
    constants = ", ".join(f"{name} = {case.settings.get(name, default)}" for name, default in CONSTANTS.items())
    return {"read.qnt": text, "case.qnt": f'module readCase {{\n  import read({constants}).* from "./read"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "read.qnt"]
    return [quint, "verify", "case.qnt", "--main", "readCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])


FIXTURES = "crates/kestrike/src/storage/volume/read_replay_fixtures"
FIXTURE_RECIPES = {
    "complete": RUNS["read-run-complete"][0],
    "ahead_first": TWO + ["grant", "terminal(2, true)", "terminal(1, true)", "grant", "terminal(3, true)"],
    "kept_merged": TWO + ["grant", "grant", "terminal(1, true)", "terminal(2, true)", "grant", "terminal(3, true)", "grant", "cancel"],
    "cancel_two_out": TWO + ["cancel", "terminal(1, true)", "terminal(2, true)", "grant"],
    "cancel_after_chunk": TWO + ["terminal(1, true)", "cancel", "terminal(2, true)"],
    "failed_ahead": RUNS["read-run-failed-ahead"][0],
    "failed_ahead_kept": TWO + ["grant", "terminal(2, false)", "terminal(1, true)"],
    "failed_current": TWO + ["grant", "terminal(1, false)", "terminal(2, true)"],
    "failed_last": TWO + ["terminal(1, true)", "terminal(2, true)", "grant", "terminal(3, false)"],
    "failed_ahead_last": TWO + ["terminal(1, true)", "grant", "terminal(3, false)", "terminal(2, true)"],
    "newest_first_tail": TWO + ["terminal(1, true)", "grant", "terminal(3, true)", "terminal(2, true)"],
    "one_at_a_time": ["admit", "terminal(1, true)", "grant", "terminal(2, true)", "grant", "terminal(3, true)"],
    "failed_first": ["admit", "terminal(1, false)", "grant", "cancel"],
}
# Seeds of the committed traces of the model's own `step`, ten steps each.
FIXTURE_SEEDS = {"step_a": "0x3b01", "step_b": "0x3b08", "step_c": "0x3b09"}
STEPS = 10
# The deep instance's traces, replayed against an object of nine one-command extents on a volume that reads seven ahead.
DEEP_FIXTURES = "crates/kestrike/src/storage/sequence_replay_fixtures"
DEEP_FIXTURE_RECIPES = {
    "complete": DEEP_RUNS["read-deep-run-complete"][0],
    "handed_full": DEEP_RUNS["read-deep-run-handed-full"][0] + ["terminal(9, true)"],
    "cancel_full": DEEP_RUNS["read-deep-run-cancel-full"][0] + ["grant"],
    "failed_ahead": DEEP_RUNS["read-deep-run-failed-ahead"][0] + [f"terminal({k}, true)" for k in range(6, 9)],
    "failed_current": EIGHT + ["grant", "terminal(1, false)"] + [f"terminal({k}, true)" for k in range(2, 9)],
    "kept_merged": EIGHT + ["grant", "grant", "terminal(2, true)", "terminal(1, true)", "grant", "cancel"],
    "one_at_a_time": ["admit"] + [step for k in range(1, 10) for step in (f"terminal({k}, true)", "grant")],
    "failed_last": EIGHT + [f"terminal({k}, true)" for k in range(1, 9)] + ["grant", "terminal(9, false)"],
    "kept_failed_ahead": DEEP_RUNS["read-deep-run-kept-failed-ahead"][0] + [f"terminal({k}, true)" for k in range(4, 10)],
}
# Seeds of the deep instance's committed traces of `WALK`, which cancels only from step 18 on and fails one
# terminal in six, so a trace fills the read's eight commands before it ends.
DEEP_FIXTURE_SEEDS = {"walk_a": "0x3d08", "walk_b": "0x3d0f", "walk_c": "0x3d0a", "walk_d": "0x3d01"}
DEEP_STEPS = 24
WALK = """  action walk = {
    nondet k = 1.to(COMMANDS).oneOf()
    nondet roll = 1.to(6).oneOf()
    any {admit, grant, terminal(k, roll > 1), all {turn >= 18, cancel}}
  }
"""


def generate(quint, output, deep=False):
    """Write the committed traces of one instance: one per directed recipe and one per seed of `step`, each naming the
    model's digest and the instance's commands and read-ahead."""
    import hashlib
    import json
    import subprocess
    from pathlib import Path
    from types import SimpleNamespace
    source = Path(__file__).resolve().parent
    digest = hashlib.sha256((source / "read.qnt").read_bytes()).hexdigest()
    recipes, seeds, free, instance = (
        (DEEP_FIXTURE_RECIPES, DEEP_FIXTURE_SEEDS, DEEP_STEPS, DEEP) if deep else (FIXTURE_RECIPES, FIXTURE_SEEDS, STEPS, {}))
    plans = [(name, recipe, "0x3b00") for name, recipe in recipes.items()] + [(name, [], seed) for name, seed in seeds.items()]
    for name, recipe, seed in plans:
        steps = len(recipe) or free
        scheduler = "recipe" if recipe else "walk" if deep else "step"
        case = SimpleNamespace(name=name, mutations=[], extra=WALK if scheduler == "walk" else "", recipe=recipe,
                               settings={**instance, "BOUND": str(steps)})
        directory = output / name
        directory.mkdir(parents=True)
        for filename, text in inputs(case, source).items():
            (directory / filename).write_text(text)
        trace = output / (name + ".itf.json")
        subprocess.run([quint, "run", "case.qnt", "--main", "readCase", "--step", scheduler,
                        "--backend", "typescript", "--mbt", "--invariant", "safety", "--seed", seed, "--max-samples", "1",
                        "--max-steps", str(steps), "--n-traces", "1", "--out-itf", str(trace)],
                       cwd=directory, check=True, timeout=60)
        try:
            data = json.loads(trace.read_text())
        except (OSError, ValueError) as error:
            raise ValueError(f"{name}: the trace is unreadable: {error}") from error
        if len(data["states"]) != steps + 1:
            raise ValueError(f"{name}: the trace stopped before its final action")
        data["#meta"] = {"read": {"recipe": recipe, "seed": seed, "steps": steps, "model_sha256": digest,
                                  "commands": int(case.settings.get("COMMANDS", CONSTANTS["COMMANDS"])),
                                  "ahead": int(case.settings.get("AHEAD", CONSTANTS["AHEAD"]))}}
        trace.write_text(json.dumps(data, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    import argparse
    from pathlib import Path
    parser = argparse.ArgumentParser(description=generate.__doc__)
    parser.add_argument("--quint", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--deep", action="store_true", help="write the deep instance's traces")
    args = parser.parse_args()
    generate(args.quint, args.output.resolve(), args.deep)
