"""Check the finite buffer-pool model: safety, a reachability witness per outcome, directed runs and mutations of each invariant."""
import re
from pathlib import Path

CONSTANTS = {"BOUND": "11"}
WITNESSES = tuple(re.findall(r"(?m)^  val (witness\w+) =", (Path(__file__).resolve().parent / "pool.qnt").read_text()))
RUNS = {
    "pool-run-heldThroughDrop": (
        ["acquire", "give(0)", "give(0)", "drop(0)", "acquire", "ret(0, 0)", "ret(0, 0)", "acquire"],
        'st.ev.res == "" and st.ev.buf == 0 and st.ev.inc == 1 and st.ended == 1 and st.mismatched == 0'),
    "pool-run-olderIncarnation": (
        ["acquire", "give(0)", "drop(0)", "ret(0, 0)", "acquire", "give(0)", "ret(0, 0)", "view(0)"],
        'st.ev.res == "Refused" and st.mismatched == 1 and st.bufs.get(0) == {set: "App", nic: 1, inc: 1}'),
    "pool-run-retire": (
        ["acquire", "drop(0)", "acquire", "drop(0)", "acquire", "drop(0)", "acquire", "drop(0)", "acquire"],
        'st.bufs.get(0) == {set: "Retired", nic: 0, inc: 3} and st.retired == 1 and st.ev.buf == 1 and st.stack == []'),
    "pool-run-quarantine": (
        ["acquire", "store(0)", "detach(0)", "discard(0)", "acquire"],
        'st.ev.buf == 0 and st.ev.inc == 1 and st.bufs.get(0).set == "App"'),
    "pool-run-posting": (
        ["post", "complete(0)", "lend(0)", "drop(0)", "unlend(0)", "post", "unpost(0)"],
        'st.stack == [1, 0] and st.bufs.get(0) == {set: "Free", nic: 0, inc: 2} and st.ended == 1'),
}
# Each mutation names the invariant that rejects it, the recipe that reaches the violation and the one changed text.
MUTANTS = {
    "pool-mutant-drop-frees-held": (
        "HeldStaysOffStack", ["acquire", "give(0)", "drop(0)"],
        ('if (s.bufs.get(b).nic > 0) moved(s, b, "Nic") else freed(s, b)', "freed(s, b)")),
    "pool-mutant-return-ignores-incarnation": (
        "ReferencesCounted", RUNS["pool-run-olderIncarnation"][0][:7],
        ("val hit = if (BUFS.contains(b)) s.bufs.get(b).inc == inc and s.bufs.get(b).nic > 0 else false",
         "val hit = if (BUFS.contains(b)) s.bufs.get(b).nic > 0 else false")),
    "pool-mutant-view-ignores-references": (
        "NoMutableViewWhileHeld", ["acquire", "lend(0)", "view(0)"],
        ('if (st.bufs.get(b).nic > 0) "Refused" else "Viewed"', '"Viewed"')),
    "pool-mutant-free-loses-buffer": (
        "Partition", ["acquire", "drop(0)"],
        ("stack: s.stack.append(b)}", "stack: s.stack}")),
    "pool-mutant-free-keeps-incarnation": (
        "IncarnationIssuedOnce", ["acquire", "drop(0)", "acquire"],
        ('{set: "Free", nic: 0, inc: r.inc + 1}', '{set: "Free", nic: 0, inc: r.inc}')),
}


def cases(Case):
    yield Case("pool-typecheck", command="typecheck", family="pool")
    yield Case("pool-safety", invariant="safety", family="pool")
    for witness in WITNESSES:
        yield Case(f"pool-reach-{witness}", invariant="unreached", expected="violation", family="pool",
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome) in RUNS.items():
        yield Case(name, invariant="runSafety", family="pool", recipe=recipe, settings={"BOUND": str(len(recipe))},
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="pool", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (invariant, recipe, mutation) in MUTANTS.items():
        yield Case(name, invariant=invariant, expected="violation", family="pool", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, mutations=[mutation])


def inputs(case, source):
    text = (source / "pool.qnt").read_text()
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
    bound = case.settings.get("BOUND", CONSTANTS["BOUND"])
    return {"pool.qnt": text, "case.qnt": f'module poolCase {{\n  import pool(BOUND = {bound}).* from "./pool"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "pool.qnt"]
    return [quint, "verify", "case.qnt", "--main", "poolCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])
