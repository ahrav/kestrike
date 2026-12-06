"""Declare the overlap family's cases: H1 in three configurations, H2 to H4 in `D` and `U`, and each one's witnesses.

Each target case checks one target's negation as an invariant: a completed check reads "not reached" and a
violation "reached". The completed checks of `noH1` in every configuration and of `noH2` in `D` and `U` are the
property of the obligation record `overlap-former-owner-window-bounds-admission-model`, which names every case of
the family as a test or a control; the reaches of H3 and H4 in `D` and `U` are its named witnesses. The cases pin a
model at the revision the guide read (`quint/README.md`, "Former-owner overlap model", which names the revision and
the source files); a passing lane says nothing of the code behind it; a maintainer reads the mapping again when a
source the guide names changes. Each reach case must reach its witness. The record lists the reach cases among its
tests and keeps its controls for the cases that must violate an invariant; `CONTROLS` below names the witnesses
that every configuration owes. Each case of the mutants `anyRecord`, `answerTime` and `lateEnd` weakens one rule of
the renewal and must reach the target it names, or break `endBounded` where its `end` case says so. `lateEnd` ends
a renewed window one tick late, so its reach of
H1 in `L` and of H2 in `D` is a hit at the deadline tick that the target's oracle names. The two H3 mutants plant a
closed window, `[0, 0)`, at F's start: `lapsed` with F's reads spent, and `unrenewed` with its reads left and F's
naming replies refused, while N's reads stand. N's acknowledgment then finds an F that cannot admit, so H3 stays
unreached in `D` and `U`. The `lapsed` cases
fail an H3 oracle that takes a live, serving F with any window; the `unrenewed` cases fail that oracle and one that
reads F's remaining reads in place of its window.
The `lock` case of a configuration checks that N commits only while F holds no lock, which `U` must break; its
`end` case checks that a serving F's window that ends past the clock ends at or below its last naming send plus
`DELTA`; and its `bound`
case searches one step past `BOUND` under `WATCH` `every`, which takes every step an unmutated case takes, so no
history of such a case is longer than the longest of `every`; a mutant keeps every action's cap, so the same caps
bound its histories. Every step raises `turn`, so a search's depth is the steps of its longest history and the
initial state: each `bound` case declares that depth for `every` (`LONGEST` and one), and a search whose longest
history has another length fails its case.
Each target and reach case sets `WATCH` to the one target or witness
it searches; each `end` case, the mutant ones included, sets it to `END_WATCH`, `H1`, whose oracle records F's genuine
naming sends that `endBounded` reads; each `lock` case to `none`. A reach of a target case must hold more states than
its shortest trace less one, and every violation at most `BOUND + 1`. A target that no `rec` call in the model's code
records, a use of `rec` the roster scan cannot read, an unclosed string or comment, a declared witness set other
than the model's witnesses, or a shortest trace for other than the reached targets raises ValueError at import.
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
    "anyRecord": [(RENEWAL, 'val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)')],
    "answerTime": [(RENEWAL, 'val stepped = if (r.result == "naming") refresh(m, st.clock)')],
    "lateEnd": [("at + DELTA else later(m.end, at + DELTA)}", "at + DELTA + 1 else later(m.end, at + DELTA + 1)}")],
    "lapsed": [("sent: 1, lastSend: 0,", "sent: F_READS, lastSend: 0,"),
               ("start: 0, end: DELTA,", "start: 0, end: 0,")],
    "unrenewed": [('if (res == "naming") r.pre else true', 'res != "naming"'),
                  ("start: 0, end: DELTA,", "start: 0, end: 0,")],
}
MUTANT_CASES = (("L", "answerTime", "H1", "violation"), ("L", "answerTime", "end", "violation"),
                ("D", "answerTime", "H1", "violation"), ("D", "anyRecord", "H2", "violation"),
                ("D", "anyRecord", "end", "violation"),
                ("U", "answerTime", "H1", "violation"), ("U", "anyRecord", "H2", "violation"),
                ("L", "lateEnd", "H1", "violation"), ("D", "lateEnd", "H2", "violation"),
                ("D", "lapsed", "H3", "ok"), ("U", "lapsed", "H3", "ok"),
                ("D", "unrenewed", "H3", "ok"), ("U", "unrenewed", "H3", "ok"))
LOCK_OUTCOME = {"L": "ok", "D": "ok", "U": "violation"}
LONGEST = {"L": 26, "D": 26, "U": 23}
END_WATCH = "H1"
OWED_BY_CONFIG = {config: CONTROLS + OWED[config] for config in CONFIGS}


def settings(config, watch, bound=CONSTANTS["BOUND"]):
    return {"BOUND": bound, "CONFIG": f'"{config}"', "WATCH": f'"{watch}"'}


KEYWORDS = ("val", "def", "action", "temporal", "run", "nondet", "var", "const")
TOKEN = re.compile(r'\A#![^\n]*|//[^\n]*|/\*.*?\*/|("[^"]*"|::|\w+|\S)', re.S)


def recorded(text):
    """Return the targets the model's oracle records through `rec` calls and the witnesses it defines, from one pass
    over the model's code tokens. The pass skips a first-line hashbang, each `//` comment and each `/* */` comment,
    and takes a string, from a double quote to the next, as one token whatever it holds. A recorder is the call
    `rec("H1")`, with or without a comma behind the string, or `"H1".rec()`; a witness is each name that begins
    `witness` behind a definition keyword (`KEYWORDS`), alone or in a `(...)` or `{...}` pattern. An unclosed string
    or comment, a second definition of `rec`, and a use of `rec` other than its definition and a call with one
    string literal, raise ValueError with the line. The scan reads tokens alone: it refuses a form outside these, and
    the meaning of a form it accepts rests on Quint's parser."""
    def refusal(at, what):
        return ValueError(f"overlap: line {text.count(chr(10), 0, at) + 1}: {what}")
    tokens = []
    for match in TOKEN.finditer(text):
        token, at = match.group(1), match.start()
        if token == '"' or (token == "/" and text.startswith("/*", at)):
            raise refusal(at, "an unclosed string or comment")
        if token:
            tokens.append((token, at))
    names, witnesses, defined = set(), set(), 0
    for index, (token, at) in enumerate(tokens):
        if token != "rec" and token not in KEYWORDS:
            continue
        before = ["", ""] + [found for found, _ in tokens[max(index - 2, 0):index]]
        after = [found for found, _ in tokens[index + 1:index + 5]] + [""] * 4
        if token != "rec":
            stop = index + 2
            while after[0] in ("(", "{") and stop < len(tokens) and tokens[stop][0] not in (")", "}") + KEYWORDS:
                stop += 1
            witnesses.update(found for found, _ in tokens[index + 1:stop] if found.startswith("witness"))
        elif before[-1] == "def":
            defined += 1
            if defined > 1:
                raise refusal(at, "a second definition of rec")
        else:
            method = before[-1] == "." and after[:2] == ["(", ")"]
            argument = before[-2] if method else after[1]
            closed = method or (after[0] == "(" and (after[2] == ")" or after[2:4] == [",", ")"]))
            if not closed or not argument.startswith('"') or before[-1] == "::" or (before[-1] == "." and not method):
                raise refusal(at, "a use of rec other than a call with one string literal")
            names.update([argument[1:-1]] if re.fullmatch(r'"H\d"', argument) else ())
    return names, witnesses


def check_model(text):
    """Refuse a model whose witnesses differ from the declared controls or that records no declared target, and a
    shortest-trace table whose keys differ from the targets declared reached."""
    names, witnesses = recorded(text)
    if {witness for config in CONFIGS for witness in OWED_BY_CONFIG[config]} != witnesses:
        raise ValueError(f"overlap: the controls {sorted(witnesses)} of the model differ from the declared ones")
    missing = {target for config in CONFIGS for target in TARGETS[config]} - names
    if missing:
        raise ValueError(f"overlap: the model records no {sorted(missing)}")
    reached = {f"{config}-{target}" for config in CONFIGS for target, outcome in TARGETS[config].items()
               if outcome == "violation"}
    if set(SHORTEST) != reached:
        raise ValueError(f"overlap: the shortest traces {sorted(SHORTEST)} differ from the reached targets")


# A witness-set mismatch, a missing declared target, or a mismatch between `SHORTEST` keys and reached targets
# raises `ValueError` at import.
check_model((Path(__file__).resolve().parent / "overlap.qnt").read_text())


def cases(Case):
    owed = OWED_BY_CONFIG
    yield Case("overlap-typecheck", command="typecheck", family="overlap")
    for config in CONFIGS:
        for target, expected in TARGETS[config].items():
            shortest = SHORTEST.get(f"{config}-{target}")
            yield Case(f"overlap-{config}-{target}", invariant=f"no{target}", expected=expected, family="overlap",
                       settings=settings(config, target), after=None if shortest is None else shortest - 1)
        yield Case(f"overlap-{config}-end", invariant="endBounded", family="overlap",
                   settings=settings(config, END_WATCH))
        for witness in owed[config]:
            yield Case(f"overlap-{config}-reach-{witness}", invariant="unreached", expected="violation",
                       family="overlap", settings=settings(config, witness),
                       extra=f"  val unreached = not({witness})\n", after=1)
        yield Case(f"overlap-{config}-lock", invariant="lockExcludes", expected=LOCK_OUTCOME[config],
                   family="overlap", settings=settings(config, "none"),
                   after=1 if LOCK_OUTCOME[config] == "violation" else None)
        yield Case(f"overlap-{config}-bound", invariant="withinBound", family="overlap",
                   settings=settings(config, "every", str(int(CONSTANTS["BOUND"]) + 1)), depth=LONGEST[config] + 1)
    for config, mutant, target, expected in MUTANT_CASES:
        end = target == "end"
        yield Case(f"overlap-{config}-mutant-{mutant}-{target}", invariant="endBounded" if end else f"no{target}",
                   expected=expected, family="overlap", settings=settings(config, END_WATCH if end else target),
                   mutations=list(MUTANTS[mutant]), after=1 if expected == "violation" else None)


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
