"""Check the finite single-reach tenure model: types, safety over both initial records, a reachability witness per named history, the three-run history as a directed run, the step bound's premise and one mutation per invariant."""
import re
from pathlib import Path

CONSTANTS = {"BOUND": "22", "STARTS": "Set(0, 1)"}
WITNESSES = tuple(re.findall(r"(?m)^  val (witness\w+) =", (Path(__file__).resolve().parent / "mint.qnt").read_text()))
# From `E = 1`, the first restart stops with its bump pending, the store commits that bump behind the second
# restart's read, the store refuses the second restart's bump, and the third restart crosses under pre-bump 2,
# epoch 6. From `E = 0` the first two runs are fresh, and the third, a restart, crosses under pre-bump 1, epoch 4.
RUNS = {
    "mint-run-three-runs": (
        ["read(1)", "ready(1)", "issue(1)", "stop(1)", "read(2)", "ready(2)", "decide(1)", "issue(2)", "decide(2)",
         "deliver(2, 2)", "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        {"STARTS": "Set(1)"},
        'st.rec == {e: 3, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and st.incs.get(2).end == "Refused" and '
        "st.commits == Set((1, 1), (3, 2)) and st.acks == Set((3, 2)) and st.mints == Set((3, 6)) and "
        "st.crossings == Set((3, 6))"),
    "mint-run-three-runs-fresh": (
        ["read(1)", "issue(1)", "stop(1)", "read(2)", "decide(1)", "issue(2)", "decide(2)", "deliver(2, 2)",
         "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        {"STARTS": "Set(0)"},
        'st.rec == {e: 2, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and st.incs.get(2).end == "Refused" and '
        "st.commits == Set((1, 0), (3, 1)) and st.acks == Set((3, 1)) and st.mints == Set((3, 4)) and "
        "st.crossings == Set((3, 4))"),
}
# `after` is the step count of the history each mutant's violation follows. A restart that reads, becomes ready and
# mints takes 3 steps. Two crossings under one session take 13: seven of the committing slot and six of the adopting
# one (read, ready, issue, stop, mint, crossing). A restart that reads, becomes ready, issues and stops, whose bump
# the store then commits and whose delivered reply it mints under, takes 7. A restart's run from its read to its
# mint takes 6. A fresh run takes 4 steps from its read through its acknowledgment and crosses on step 5.
MUTANTS = {
    "mint-mutant-mint-from-the-read-phase": {
        "invariant": "MintAfterBump", "after": 3,
        "mutation": ('pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready',
                     'pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.phase == "read") and i.ready')},
    "mint-mutant-lost-reply-adopts-the-record": {
        "invariant": "NoEpochReuse", "after": 13,
        "mutation": ('    {...i, phase: "ended", end: if (i.phase == "issued") "Unknown" else "Stopped"}',
                     '    if (i.phase == "issued" and s.rec.e > i.e) {...i, phase: "acknowledged", e: s.rec.e - 1} '
                     'else {...i, phase: "ended", end: if (i.phase == "issued") "Unknown" else "Stopped"}')},
    "mint-mutant-late-reply-acknowledges": {
        "invariant": "EndedMintsNothing", "after": 7,
        "mutation": ('val accepted = target == slot and i.phase == "issued"',
                     'val accepted = target == slot and (i.phase == "issued" or i.end == "Unknown")')},
    "mint-mutant-epoch-off-the-rule": {
        "invariant": "InDomain", "after": 6,
        "mutation": ("pure def epoch(n: int): int = 2 * n + 2", "pure def epoch(n: int): int = 2 * n + 3")},
    "mint-mutant-crossing-ahead-of-the-mint": {
        "invariant": "CrossBehindMint", "after": 5,
        "mutation": ('pure def canCross(i: Inc): bool = i.phase == "minted"',
                     'pure def canCross(i: Inc): bool = i.phase == "minted" or i.phase == "acknowledged"')},
}


def cases(Case):
    yield Case("mint-typecheck", command="typecheck", family="mint")
    yield Case("mint-safety", invariant="safety", family="mint", depth=int(CONSTANTS["BOUND"]) + 1)
    yield Case("mint-bound", invariant="BoundCutsNoHistory", expected="violation", family="mint",
               trace=int(CONSTANTS["BOUND"]) + 1)
    for witness in WITNESSES:
        yield Case(f"mint-reach-{witness}", invariant="unreached", expected="violation", family="mint",
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, settings, outcome) in RUNS.items():
        settings = {**settings, "BOUND": str(len(recipe))}
        yield Case(name, invariant="runSafety", family="mint", recipe=recipe, settings=settings,
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="mint", recipe=recipe,
                   settings=settings, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, mutant in MUTANTS.items():
        yield Case(name, invariant=mutant["invariant"], expected="violation", family="mint",
                   mutations=[mutant["mutation"]], after=mutant["after"])


def inputs(case, source):
    text = (source / "mint.qnt").read_text()
    for old, new in case.mutations:
        if text.count(old) != 1:
            raise ValueError(f"{case.name}: mutation target is not unique")
        text = text.replace(old, new)
    extra = case.extra
    if case.recipe:
        extra += "  action recipe = any {\n" + "".join(
            f"    all {{ turn == {at}, {action} }},\n" for at, action in enumerate(case.recipe)) + "  }\n"
    bindings = ", ".join(f"{name} = {value}" for name, value in {**CONSTANTS, **case.settings}.items())
    return {"mint.qnt": text, "case.qnt": f'module mintCase {{\n  import mint({bindings}).* from "./mint"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "mint.qnt"]
    return [quint, "verify", "case.qnt", "--main", "mintCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])
