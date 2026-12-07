"""Check the finite visit model: safety, a reachability witness per outcome, directed runs and one mutation per invariant."""

CONSTANTS = {"BOUND": "8"}
WITNESSES = ("witnessPublished", "witnessLeased", "witnessRetired", "witnessRetiredLeased", "witnessCertified",
             "witnessCertifyIdle", "witnessDropped", "witnessRead", "witnessHeldByAnchor", "witnessHeldByRight",
             "witnessNothingRetired", "witnessPartialOfThree", "witnessSecondPartial", "witnessReturned",
             "witnessReturnedDirect")
RUNS = {
    "visit-run-three-extents": (["publish(0, 3, false)", "invalidate(0)", "visit", "certify", "visit", "visit", "visit", "visit"],
                                "st.ev.res == \"Idle\" and st.ret.ver == 0 and st.charge == 0"),
    "visit-run-right-held": (["publish(0, 2, true)", "invalidate(0)", "certify", "visit", "read", "release", "visit", "visit"],
                             "st.ev.res == \"Returned\" and st.charge == 0"),
}
MUTANTS = {
    "OneExtentPerVisit": (["publish(0, 3, false)", "invalidate(0)", "certify", "visit"],
                          ("{...st, ret: {...st.ret, held: st.ret.held - 1}, charge: st.charge - 1,\n          ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 1)}",
                           "{...st, ret: {...st.ret, held: st.ret.held - 2}, charge: st.charge - 2,\n          ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 2)}"), {}),
    "BlockersHold": (["publish(0, 2, true)", "invalidate(0)", "certify", "visit"],
                     ("if (st.ret.ver == 0 or blocked(st.ret))", "if (st.ret.ver == 0 or st.ret.anchor)"), {}),
    "SlotUntilLastExtent": (["publish(0, 1, false)", "invalidate(0)", "certify", "visit"],
                            ("else {...st, ret: GONE, charge: st.charge - 1,", "else {...st, ret: {...st.ret, held: 0}, charge: st.charge - 1,"), {}),
    "ChargeFollowsExtents": (["publish(0, 2, false)", "invalidate(0)", "certify", "visit"],
                             ("held: st.ret.held - 1}, charge: st.charge - 1,", "held: st.ret.held - 1}, charge: st.charge,"), {}),
}


def cases(Case):
    yield Case("visit-typecheck", command="typecheck", family="visit")
    yield Case("visit-safety", invariant="safety", family="visit")
    for witness in WITNESSES:
        yield Case(f"visit-reach-{witness}", invariant="unreached", expected="violation", family="visit",
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome) in RUNS.items():
        yield Case(name, invariant="runSafety", family="visit", recipe=recipe, settings={"BOUND": str(len(recipe))},
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="visit", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (recipe, mutation, settings) in MUTANTS.items():
        yield Case(f"visit-mutant-{name}", invariant=name, expected="violation", family="visit", recipe=recipe,
                   settings={"BOUND": str(len(recipe)), **settings}, mutations=[mutation])


def inputs(case, source):
    text = (source / "visit.qnt").read_text()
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
    bindings = ", ".join(f"{name} = {value}" for name, value in {**CONSTANTS, **case.settings}.items())
    return {"visit.qnt": text, "case.qnt": f'module visitCase {{\n  import visit({bindings}).* from "./visit"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "visit.qnt"]
    return [quint, "verify", "case.qnt", "--main", "visitCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])
