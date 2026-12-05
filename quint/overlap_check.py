"""Search the overlap hunt's four targets in its three configurations, with the controls each configuration owes.

Each target case checks one target's negation as an invariant: a completed check reads "not reached" and a
violation "reached". Each control case must reach its witness. Each mutant case weakens one rule of the renewal and
must reach the target it names, or, where a premise of the configuration excludes the target, leave it unreached.
The `bound` case of a configuration searches one step past `BOUND` and shows whether the step bound cuts a history.
Each case sets `WATCH` to the one target or control it searches.
"""

CONSTANTS = {"BOUND": "32", "CONFIG": '"L"', "WATCH": '"none"'}
CONFIGS = ("L", "D", "U")
TARGETS = {"L": {"H1": "ok"}, "D": {"H1": "ok", "H2": "ok", "H3": "violation", "H4": "violation"},
           "U": {"H1": "ok", "H2": "ok", "H3": "violation", "H4": "violation"}}
CONTROLS = ("witnessHitInWindow", "witnessClosedByFailedRead", "witnessAnswerAfterCommit", "witnessPastNaming",
            "witnessPastCommit")
CONTROLS_LOCKED = ("witnessAckAfterRelease", "witnessLockBarsN")
CONTROLS_UNLOCKED = ("witnessAck", "witnessLiveStall", "witnessLateDelivery")
RENEWAL = 'val stepped = if (r.result == "naming") refresh(m, r.sentAt)'
MUTANTS = {
    "anyRecord": (RENEWAL, 'val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)'),
    "answerTime": (RENEWAL, 'val stepped = if (r.result == "naming") refresh(m, st.clock)'),
}
MUTANT_CASES = (("U", "anyRecord", "H2", "violation"), ("U", "answerTime", "H1", "violation"),
                ("L", "anyRecord", "H2", "ok"), ("L", "anyRecord", "H4", "ok"))
BOUND_OUTCOME = {"L": "violation", "D": "violation", "U": "violation"}


def settings(config, watch, bound=None):
    return {"BOUND": bound or CONSTANTS["BOUND"], "CONFIG": f'"{config}"', "WATCH": f'"{watch}"'}


def cases(Case):
    yield Case("overlap-typecheck", command="typecheck", family="overlap")
    for config in CONFIGS:
        for target, expected in TARGETS[config].items():
            yield Case(f"overlap-{config}-{target}", invariant=f"no{target}", expected=expected, family="overlap",
                       settings=settings(config, target))
        owed = CONTROLS + (CONTROLS_UNLOCKED if config == "U" else CONTROLS_LOCKED)
        for witness in owed:
            yield Case(f"overlap-{config}-reach-{witness}", invariant="unreached", expected="violation",
                       family="overlap", settings=settings(config, witness),
                       extra=f"  val unreached = not({witness})\n")
        yield Case(f"overlap-{config}-bound", invariant="withinBound", expected=BOUND_OUTCOME[config],
                   family="overlap", settings=settings(config, "none", str(int(CONSTANTS["BOUND"]) + 1)))
    for config, mutant, target, expected in MUTANT_CASES:
        yield Case(f"overlap-{config}-mutant-{mutant}-{target}", invariant=f"no{target}", expected=expected,
                   family="overlap", settings=settings(config, target), mutations=[MUTANTS[mutant]])


def inputs(case, source):
    text = (source / "overlap.qnt").read_text()
    for old, new in case.mutations:
        if text.count(old) != 1:
            raise ValueError(f"{case.name}: mutation target is not unique")
        text = text.replace(old, new)
    bindings = ", ".join(f"{name} = {case.settings.get(name, value)}" for name, value in CONSTANTS.items())
    return {"overlap.qnt": text, "case.qnt": f'module overlapCase {{\n  import overlap({bindings}).* from '
                                            f'"./overlap"\n{case.extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "overlap.qnt"]
    return [quint, "verify", "case.qnt", "--main", "overlapCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant]
