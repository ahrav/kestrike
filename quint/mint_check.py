"""Check the finite single-reach tenure model: types, safety over both initial records and each of its five invariants by name (NoEpochReuse, MintAfterBump, EndedMintsNothing, CrossBehindMint and InDomain), a reachability witness per named history, directed runs of the three-run history and of a reply's stray and second delivery, the step bound's premise and the mutations that each fail one invariant."""
import re
from pathlib import Path

CONSTANTS = {"BOUND": "28", "STARTS": "Set(0, 1)"}
WITNESSES = tuple(re.findall(r"(?m)^  val (witness\w+) =", (Path(__file__).resolve().parent / "mint.qnt").read_text()))
# From `E = 1`, the first restart stops with its bump pending, the store commits that bump behind the second
# restart's read, the store refuses the second restart's bump, and the third restart crosses under pre-bump 2,
# epoch 6. From `E = 0` the first two runs are fresh, and the third, a restart, crosses under pre-bump 1, epoch 4.
# In `mint-run-stray-then-second-delivery` both restarts read version 0, so the store commits slot 1's bump and
# refuses slot 2's; the first copy of each reply reaches another slot and the second copy its sender, and both
# senders stay in flight.
RUNS = {
    "mint-run-three-runs": (
        ["read(1)", "ready(1)", "issue(1)", "stop(1)", "read(2)", "ready(2)", "decide(1)", "issue(2)", "decide(2)",
         "deliver(2, 2)", "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        'st.rec == {e: 3, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and st.incs.get(2).end == "Refused" and '
        "st.commits == Set((1, 1), (3, 2)) and st.acks == Set((3, 2)) and st.mints == Set((3, 6)) and "
        "st.crossings == Set((3, 6)) and st.quit == Set(1, 2) and st.incs.get(1).sent == 0",
        {"STARTS": "Set(1)"}),
    "mint-run-three-runs-fresh": (
        ["read(1)", "issue(1)", "stop(1)", "read(2)", "decide(1)", "issue(2)", "decide(2)", "deliver(2, 2)",
         "read(3)", "ready(3)", "issue(3)", "decide(3)", "deliver(3, 3)", "mint(3)", "crossing(3)"],
        'st.rec == {e: 2, ver: 2, bind: 3} and st.incs.get(1).end == "Unknown" and st.incs.get(2).end == "Refused" and '
        "st.commits == Set((1, 0), (3, 1)) and st.acks == Set((3, 1)) and st.mints == Set((3, 4)) and "
        "st.crossings == Set((3, 4)) and st.quit == Set(1, 2) and st.incs.get(1).sent == 0",
        {"STARTS": "Set(0)"}),
    "mint-run-stray-then-second-delivery": (
        ["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)", "decide(2)",
         "deliver(1, 2)", "deliver(1, 1)", "deliver(2, 3)", "deliver(2, 2)"],
        'st.incs.get(1) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "committed", sent: 2} and '
        'st.incs.get(2) == {phase: "issued", e: 1, ver: 0, ready: true, end: "", bump: "refused", sent: 2} and '
        'st.incs.get(3) == {phase: "idle", e: 0, ver: 0, ready: false, end: "", bump: "none", sent: 0} and '
        "st.rec == {e: 2, ver: 1, bind: 1} and not(st.wrote) and st.commits == Set((1, 1)) and st.acks == Set() and "
        "st.quit == Set() and st.mints == Set() and st.crossings == Set()",
        {"STARTS": "Set(1)"}),
}
# In `mint-mutant-lost-reply-adopts-the-record`, slots 1 and 2 read `E = 1`; slot 1 commits, accepts its own reply
# and crosses under epoch 4; the store refuses slot 2's bump and that reply is never delivered; slot 2 stops,
# adopts the record's higher `E` as its acknowledgment, and crosses under epoch 4 on the last action.
ADOPTION = ["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)", "deliver(1, 1)",
            "mint(1)", "crossing(1)", "decide(2)", "stop(2)", "mint(2)", "crossing(2)"]
REFUSAL = ["read(1)", "read(2)", "ready(1)", "ready(2)", "issue(1)", "issue(2)", "decide(1)", "decide(2)",
           "deliver(2, 2)", "mint(2)"]
LATE = ('val accepted = target == slot and i.phase == "issued" and i.sent == 0',
        'val accepted = target == slot and (i.phase == "issued" or i.end == "Unknown") and i.sent == 0')
BINDS = ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 1, bind: 1}}}")
# `after` is the number of steps in the shortest history that ends in a free-scheduler mutant's violation.
MUTANTS = {
    "mint-mutant-mint-from-the-read-phase": {
        "invariant": "MintAfterBump", "after": 3,
        "mutation": ('pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready',
                     'pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.phase == "read") and i.ready')},
    "mint-mutant-lost-reply-adopts-the-record": {
        "invariant": "NoEpochReuse", "recipe": ADOPTION, "start": 1,
        "mutation": ('held(st, slot, stopped(i))',
                     'held(st, slot, if (i.phase == "issued" and st.rec.e > i.e) {...i, phase: "acknowledged"} '
                     'else stopped(i))')},
    "mint-mutant-late-reply-acknowledges": {"invariant": "EndedMintsNothing", "after": 7, "mutation": LATE},
    "mint-mutant-late-reply-acknowledges-outside-the-flight": {"invariant": "MintAfterBump", "after": 7, "mutation": LATE},
    "mint-mutant-stopped-slot-mints": {
        "invariant": "EndedMintsNothing", "after": 7,
        "mutation": ('pure def canMint(i: Inc): bool = i.phase == "acknowledged" and i.ready',
                     'pure def canMint(i: Inc): bool = (i.phase == "acknowledged" or i.end == "Stopped") and '
                     'i.bump == "committed" and i.ready')},
    "mint-mutant-reply-to-another-slot-acknowledges": {
        "invariant": "MintAfterBump", "after": 6,
        "mutation": ('val accepted = target == slot and i.phase == "issued" and i.sent == 0',
                     'val accepted = i.phase == "issued" and i.sent == 0')},
    "mint-mutant-second-copy-acknowledges": {
        "invariant": "MintAfterBump", "after": 7,
        "mutation": ('val accepted = target == slot and i.phase == "issued" and i.sent == 0',
                     'val accepted = target == slot and i.phase == "issued"')},
    "mint-mutant-refusal-acknowledges": {
        "invariant": "MintAfterBump", "recipe": REFUSAL, "start": 1,
        "mutation": ('st\' = if (accepted and i.bump == "committed")', "st' = if (accepted)")},
    "mint-mutant-store-ignores-the-version": {
        "invariant": "NoEpochReuse", "after": 14,
        "mutation": ("val commits = st.rec.ver == i.ver", "val commits = true")},
    "mint-mutant-commit-keeps-the-binding": {
        "invariant": "InDomain", "after": 3,
        "mutation": ("ver: st.rec.ver + 1, bind: slot}", "ver: st.rec.ver + 1, bind: st.rec.bind}")},
    "mint-mutant-commit-keeps-the-first-binding": {
        "invariant": "InDomain", "after": 7,
        "mutation": ("bind: slot}", "bind: if (st.rec.bind > NOBODY) st.rec.bind else slot}")},
    "mint-mutant-commit-keeps-the-value": {
        "invariant": "InDomain", "after": 3,
        "mutation": ("rec: {e: i.e + 1, ver: st.rec.ver + 1, bind: slot}", "rec: {...st.rec, ver: st.rec.ver + 1}")},
    "mint-mutant-write-skips-a-version": {
        "invariant": "InDomain", "after": 1,
        "mutation": ("rec: {...st.rec, ver: st.rec.ver + 1}}}", "rec: {...st.rec, ver: st.rec.ver + 2}}}")},
    "mint-mutant-write-moves-the-binding": {"invariant": "InDomain", "recipe": ["write"], "start": 1, "mutation": BINDS},
    "mint-mutant-write-moves-the-fresh-binding": {"invariant": "InDomain", "recipe": ["write"], "start": 0, "mutation": BINDS},
    "mint-mutant-epoch-off-the-rule": {
        "invariant": "InDomain", "after": 6,
        "mutation": ("pure def epoch(n: int): int = 2 * n + 2", "pure def epoch(n: int): int = 2 * n + 3")},
    "mint-mutant-crossing-ahead-of-the-mint": {
        "invariant": "CrossBehindMint", "after": 5,
        "mutation": ('pure def canCross(i: Inc): bool = i.phase == "minted"',
                     'pure def canCross(i: Inc): bool = i.phase == "minted" or i.phase == "acknowledged"')},
    "mint-mutant-crossing-under-the-record": {
        "invariant": "CrossBehindMint", "after": 11,
        "mutation": ("crossings: st.crossings.union(Set((slot, epoch(i.e))))",
                     "crossings: st.crossings.union(Set((slot, epoch(st.rec.e - 1))))")},
}


def cases(Case):
    bound = int(CONSTANTS["BOUND"])
    yield Case("mint-typecheck", command="typecheck", family="mint")
    yield Case("mint-safety", invariant="safety", family="mint", depth=bound + 1)
    for name in ("NoEpochReuse", "MintAfterBump", "EndedMintsNothing", "CrossBehindMint", "InDomain"):
        yield Case(f"mint-holds-{name}", invariant=name, family="mint", depth=bound + 1)
    # `mint-bound` tests whether a `step` history can reach `BOUND + 1` steps.
    yield Case("mint-bound", invariant="BoundCutsNoHistory", family="mint",
               settings={"BOUND": str(bound + 1)}, depth=bound + 1,
               extra=f"  val BoundCutsNoHistory = turn <= {bound}\n")
    for witness in WITNESSES:
        yield Case(f"mint-reach-{witness}", invariant="unreached", expected="violation", family="mint", after=1,
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome, settings) in RUNS.items():
        settings = {**settings, "BOUND": str(len(recipe))}
        yield Case(name, invariant="runSafety", family="mint", recipe=recipe, settings=settings,
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="mint", recipe=recipe,
                   settings=settings, trace=len(recipe) + 1,
                   extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, mutant in MUTANTS.items():
        if ("after" in mutant) == ("recipe" in mutant):
            raise ValueError(f"{name}: the row declares both or neither of after and recipe")
        directed = "recipe" in mutant
        recipe, after, start = mutant.get("recipe", []), mutant.get("after"), mutant.get("start")
        actions = type(recipe) is list and recipe and all(type(action) is str and action for action in recipe)
        valid = (actions and type(start) is int and start in (0, 1)) if directed else (
            type(after) is int and 1 <= after <= bound)
        if set(mutant) != {"invariant", "mutation"} | ({"recipe", "start"} if directed else {"after"}) or not valid:
            raise ValueError(f"{name}: a directed row holds invariant, mutation, a recipe of one action text or more "
                             f"and start, 0 or 1; a free row holds invariant, mutation and after, 1 to {bound}")
        yield Case(name, invariant=mutant["invariant"], expected="violation", family="mint",
                   mutations=[mutant["mutation"]], after=after, recipe=recipe,
                   settings={"STARTS": f"Set({start})", "BOUND": str(len(recipe))} if directed else {})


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
