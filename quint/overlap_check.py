"""Search the overlap hunt's four targets in its three configurations, with the controls each configuration owes.

Each target case checks one target's negation as an invariant: a completed check reads "not reached" and a
violation "reached". Each control case must reach its witness. Each mutant case weakens one rule of the renewal and
must reach the target it names, or break `endBounded` where its `end` case says so, or, where a premise of the
configuration excludes the target, leave it unreached. `lateEnd` ends a renewed window one tick late, so its reach of
H1 in `L` and of H2 in `D` is a hit at the deadline tick that the target's oracle names.
The `lock` case of a configuration checks that N commits only while F holds no lock, which `U` must break; its
`end` case checks that a serving F's window that ends past the clock ends at or below its last naming send plus
`DELTA`; and its `bound`
case searches one step past `BOUND` under `WATCH` `every`, which takes every step a case takes, so no history of a
case is longer than the longest of `every`. Each target and control case sets `WATCH` to the one target or control
it searches; each `end` case, the mutant ones included, sets it to `H1`, whose oracle records F's genuine naming
sends that `endBounded` reads; each `lock` case to `none`. A reach of a target case must hold more states than its
shortest trace less one, and at most `BOUND + 1`. A target that no `rec` of the model records, or a control set
other than the model's witnesses, raises ValueError.
"""

import re
from pathlib import Path

CONSTANTS = {"BOUND": "32", "CONFIG": '"L"', "WATCH": '"none"'}
CONFIGS = ("L", "D", "U")
TARGETS = {"L": {"H1": "ok"}, "D": {"H1": "ok", "H2": "ok", "H3": "violation", "H4": "violation"},
           "U": {"H1": "ok", "H2": "ok", "H3": "violation", "H4": "violation"}}
SHORTEST = {"D-H3": 8, "D-H4": 9, "U-H3": 6, "U-H4": 7}
CONTROLS = ("witnessHitInWindow", "witnessClosedByFailedRead", "witnessAnswerAfterCommit", "witnessLandedAfterEnd",
            "witnessLateDelivery", "witnessPastNaming", "witnessPastCommit")
OWED = {"L": ("witnessAckAfterRelease", "witnessLockBarsN"),
        "D": ("witnessAckAfterRelease", "witnessLockBarsN", "witnessNamingAfterCommit"),
        "U": ("witnessAck", "witnessLiveStall", "witnessNamingAfterCommit")}
RENEWAL = 'val stepped = if (r.result == "naming") refresh(m, r.sentAt)'
MUTANTS = {
    "anyRecord": (RENEWAL, 'val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)'),
    "answerTime": (RENEWAL, 'val stepped = if (r.result == "naming") refresh(m, st.clock)'),
    "lateEnd": ("at + DELTA else later(m.end, at + DELTA)}", "at + DELTA + 1 else later(m.end, at + DELTA + 1)}"),
}
MUTANT_CASES = (("L", "answerTime", "H1", "violation"), ("L", "answerTime", "end", "violation"),
                ("L", "answerTime", "H2", "ok"), ("L", "answerTime", "H3", "ok"), ("L", "answerTime", "H4", "ok"),
                ("L", "anyRecord", "H2", "ok"), ("L", "anyRecord", "H3", "ok"), ("L", "anyRecord", "H4", "ok"),
                ("D", "answerTime", "H1", "violation"), ("D", "anyRecord", "H2", "violation"),
                ("D", "anyRecord", "end", "violation"),
                ("U", "answerTime", "H1", "violation"), ("U", "anyRecord", "H2", "violation"),
                ("L", "lateEnd", "H1", "violation"), ("D", "lateEnd", "H2", "violation"))
LOCK_OUTCOME = {"L": "ok", "D": "ok", "U": "violation"}


def settings(config, watch, bound=CONSTANTS["BOUND"]):
    return {"BOUND": bound, "CONFIG": f'"{config}"', "WATCH": f'"{watch}"'}


def recorded(text):
    """Return the targets the model's oracle records through `rec` and the witnesses it defines."""
    return set(re.findall(r'rec\(\s*"(H\d)"\s*\)', text)), set(re.findall(r"(?m)^  val (witness\w+) =", text))


def check_model(text):
    """Refuse a model whose witnesses differ from the declared controls or that records no declared target."""
    names, witnesses = recorded(text)
    owed = {config: CONTROLS + OWED[config] for config in CONFIGS}
    if {witness for config in CONFIGS for witness in owed[config]} != witnesses:
        raise ValueError(f"overlap: the controls {sorted(witnesses)} of the model differ from the declared ones")
    missing = {target for config in CONFIGS for target in TARGETS[config]} - names
    if missing:
        raise ValueError(f"overlap: the model records no {sorted(missing)}")
    return owed


OWED_BY_CONFIG = check_model((Path(__file__).resolve().parent / "overlap.qnt").read_text())


def cases(Case):
    owed = OWED_BY_CONFIG
    yield Case("overlap-typecheck", command="typecheck", family="overlap")
    for config in CONFIGS:
        for target, expected in TARGETS[config].items():
            shortest = SHORTEST.get(f"{config}-{target}")
            yield Case(f"overlap-{config}-{target}", invariant=f"no{target}", expected=expected, family="overlap",
                       settings=settings(config, target), after=None if shortest is None else shortest - 1)
        yield Case(f"overlap-{config}-end", invariant="endBounded", family="overlap", settings=settings(config, "H1"))
        for witness in owed[config]:
            yield Case(f"overlap-{config}-reach-{witness}", invariant="unreached", expected="violation",
                       family="overlap", settings=settings(config, witness),
                       extra=f"  val unreached = not({witness})\n")
        yield Case(f"overlap-{config}-lock", invariant="lockExcludes", expected=LOCK_OUTCOME[config],
                   family="overlap", settings=settings(config, "none"))
        yield Case(f"overlap-{config}-bound", invariant="withinBound", family="overlap",
                   settings=settings(config, "every", str(int(CONSTANTS["BOUND"]) + 1)))
    for config, mutant, target, expected in MUTANT_CASES:
        end = target == "end"
        yield Case(f"overlap-{config}-mutant-{mutant}-{target}", invariant="endBounded" if end else f"no{target}",
                   expected=expected, family="overlap", settings=settings(config, "H1" if end else target),
                   mutations=[MUTANTS[mutant]])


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
