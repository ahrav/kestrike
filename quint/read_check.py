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
