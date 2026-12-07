"""Check the finite watermark-client model: safety, each invariant, a reachability witness per step choice and outcome, directed runs and one mutation per invariant."""

CONSTANTS = {"BOUND": "9"}
INVARIANTS = ("NoAdoptionBelowMark", "RefusalWithdraws", "WithdrawnIsSilent", "MarkIsDurable", "NoAdoptionBelowFloor",
              "ClearIsAdmitted", "ClearFollowsPresence", "DropKeepsValue", "NameFollowsUnnamed")
WITNESSES = ("witnessRead", "witnessStaleAdmitted", "witnessStaleRegression", "witnessUnavailable", "witnessBumped",
             "witnessRefused", "witnessLostAcknowledged", "witnessLostRegression", "witnessLostThenRead",
             "witnessDoubleWinRegression", "witnessDoubleWinCommitted", "witnessUnknownCommitted",
             "witnessUnknownUncommitted", "witnessOther", "witnessOtherKeeps", "witnessOtherFlips",
             "witnessReusedVersion", "witnessLowerVersion", "witnessLowerValue", "witnessLog",
             "witnessWithdrawn", "witnessRestartKeepsMark", "witnessRestartAboveStore", "witnessLogBreak",
             "witnessLogMend", "witnessDropped", "witnessDropRefused", "witnessDropUnknownCommitted",
             "witnessClearAdmitted", "witnessEarlyClearRefused", "witnessUnsteppedClearRefused", "witnessOtherPublishes",
             "witnessOtherDrops", "witnessOtherClearsEarly", "witnessOtherRenames", "witnessMarkedClearRefused",
             "witnessUnnamedBeneathFloor", "witnessOtherBumpsUnnamed", "witnessRenamedBehindUnnamed")
# Six versions: two published checkpoints, the client's bump and drop, and a checkpoint named behind the clear.
SIX_VERSIONS = ("pure val VERSIONS = 4", "pure val VERSIONS = 6")
# Two checkpoints are published, the client reads the second, adopts it by its bump and drops it.
DROPPED_SECOND = ["otherPublishes", "otherPublishes", "readPass", "bumpPass", "dropPass"]
# Another writer names again the checkpoint that version 2 named, the first, or that version 3 named, the second.
RENAMES_FIRST = 'otherNames("otherRenames", cks[1])'
RENAMES_SECOND = 'otherNames("otherRenames", cks[2])'
# The client reads a published checkpoint and adopts it by its bump.
ADOPTED = ["otherPublishes", "readPass", "bumpPass"]
# A process reads a named record at version 3 and value 1 while the record stands at version 4 and value 2 with no
# checkpoint. The earlier process read version 2; its bumpDoubleWin produced the UNNAMED record at version 4.
ONE_VERSION_CLEAR = ["other", "readPass", "otherPublishes", "bumpDoubleWin", "restart", "readStale", "readPass"]
# The client's lost bump marks version 4 at value 2 with the named checkpoint. Another writer's bump commits an
# UNNAMED record at the same version and value.
MARKED_CLEAR = ["otherPublishes", "other", "readPass", "bumpLost", "otherBumpsUnnamed", "readPass"]
RENAMED_BEHIND_FLIP = ["otherPublishes", "otherFlips", "readPass", RENAMES_FIRST, "readPass"]
RENAMED_BEHIND_FLIP_OUTCOME = ('ev.res == "Checkpoint" and withdrawn and floor == UNNAMED and pres == UNNAMED and obs '
                               'and mark == {ver: 3, e: 10} and seen == {ver: 4, e: 10, ck: {at: 0, n: 1}}')
UNNAMED_FLOOR = ("o and p.n == 0 and got.ck.n > 0 and got.ver > m.ver and got.e >= m.e and got.ck.at < m.e", "false")
# The client's lost bump adopts the checkpoint as its floor. Version 3 then holds an UNNAMED record at the
# capturing value.
BENEATH_FLOOR = ["otherPublishes", "readPass", "bumpLost", "otherClearsEarly", "readPass"]
BENEATH_FLOOR_OUTCOME = ('ev.res == "Checkpoint" and withdrawn and seen == {ver: 3, e: 0, ck: UNNAMED} '
                         'and floor == {at: 0, n: 1} and mark == {ver: 3, e: 1}')
RUNS = {
    # A restarted process enforces the mark its predecessor recorded: a read that misses the last commit regresses.
    "watermark-run-restart-keeps-the-mark": (["readPass", "bumpPass", "restart", "readStale", "readPass"],
                                             'ev.res == "Withdrawn" and withdrawn and mark == {ver: 2, e: 1}'),
    # A lost write leaves the mark above the store: the next read regresses, and so does the read of the next
    # process, which starts from the log.
    "watermark-run-lost-write": (["readPass", "bumpLost", "readPass", "restart", "readPass"],
                                 'ev.res == "Regression" and withdrawn and hist.length() == 1 and logMark.ver == 2'),
    # A doubly won write commits over another writer's value at a version the client did not expect.
    "watermark-run-double-win": (["readPass", "other", "bumpDoubleWin", "bumpPass"],
                                 'ev.res == "Withdrawn" and hist.length() == 3 and late == 0'),
    # After a lost write another writer's flip commits at the version the client was acknowledged, with a higher
    # value: the read regresses on the reused version alone.
    "watermark-run-reused-version": (["readPass", "bumpLost", "otherFlips", "readPass"],
                                     'ev.res == "Regression" and hist.length() == 2 and mark == {ver: 2, e: 1}'),
    # A read that misses a commit which kept the value regresses on the version alone.
    "watermark-run-lower-version": (["otherKeeps", "readPass", "readStale", "readPass"],
                                    'ev.res == "Withdrawn" and mark == {ver: 2, e: 0} and late == 0'),
    # A failed record of the raised mark withdraws the client with the write committed and the log unchanged.
    "watermark-run-log-failure": (["readPass", "logBreak", "bumpPass", "readPass", "logMend", "restart", "readPass"],
                                  'ev.res == "Ok" and mark == {ver: 2, e: 1} and logMark == mark'),
    # A bump whose reply is lost behind another writer's commit appends nothing: the record is above the held version
    # by that writer's value alone, and the trace does not meet the committed-timeout witness.
    "watermark-run-timeout-after-other": (["readPass", "other", "bumpTimeoutCommit"],
                                          'ev.res == "Unknown" and hist.length() == 2 and held.ver == 1 and late == 0 '
                                          'and not(witnessUnknownCommitted)'),
    # The client's own drop clears the checkpoint it adopted and keeps the record's value; the next process admits
    # the cleared record from the log and keeps the dropped checkpoint as its floor.
    "watermark-run-drop-admitted-after-restart": (ADOPTED + ["dropPass", "restart", "readPass"],
                                                  'ev.res == "Ok" and floor == {at: 0, n: 1} and mark == {ver: 4, e: 1} '
                                                  'and cks[3].n == 0 and hist[3] == 1 and seen.ck.n == 0'),
    # A drop whose reply is lost after its commit leaves the client's mark below the record; the next process reads
    # the cleared record and admits it.
    "watermark-run-drop-unknown-then-read": (ADOPTED + ["dropTimeoutCommit", "restart", "readPass"],
                                             'ev.res == "Ok" and floor == {at: 0, n: 1} and mark == {ver: 4, e: 1} '
                                             'and cks[3].n == 0'),
    # A process that read a named record refuses the record that loses that checkpoint at the capturing session's
    # own value. It adopted nothing: the refusal rests on the checkpoint it observed.
    "watermark-run-early-clear-refused": (["otherPublishes", "readPass", "otherClearsEarly", "readPass"],
                                          'ev.res == "Checkpoint" and withdrawn and floor == UNNAMED '
                                          'and pres == {at: 0, n: 1} and mark == {ver: 2, e: 0}'),
    # The observed checkpoint is the process's memory: the next process, which adopted nothing, admits that record.
    "watermark-run-restarted-reader-holds-no-presence": (["otherPublishes", "readPass", "restart", "otherClearsEarly",
                                                          "readPass"],
                                                         'ev.res == "Ok" and floor == UNNAMED and mark == {ver: 3, e: 0}'),
    # Behind its own drop the client's floor still refuses the older checkpoint.
    "watermark-run-older-behind-the-clear": (DROPPED_SECOND + [RENAMES_FIRST, "readPass"],
                                             'ev.res == "Checkpoint" and withdrawn and seen.ck == {at: 0, n: 1} '
                                             'and floor == {at: 0, n: 2}'),
    "watermark-run-dropped-named-again": (DROPPED_SECOND + [RENAMES_SECOND, "readPass"],
                                          'ev.res == "Checkpoint" and withdrawn and seen.ck == {at: 0, n: 2} '
                                          'and floor == {at: 0, n: 2} and pres == UNNAMED and obs '
                                          'and mark == {ver: 5, e: 1}'),
    "watermark-run-restarted-reader-admits-the-dropped-name": (DROPPED_SECOND + ["restart", RENAMES_SECOND, "readPass"],
                                                               'ev.res == "Ok" and seen.ck == {at: 0, n: 2} '
                                                               'and floor == {at: 0, n: 2} and mark == {ver: 6, e: 1}'),
    "watermark-run-renamed-behind-an-observed-flip-refused": (RENAMED_BEHIND_FLIP, RENAMED_BEHIND_FLIP_OUTCOME),
    "watermark-run-published-behind-an-observed-flip-admitted": (
        ["otherPublishes", "otherFlips", "readPass", "otherPublishes", "readPass"],
        'ev.res == "Ok" and seen == {ver: 4, e: 10, ck: {at: 10, n: 2}} and floor == UNNAMED and was == UNNAMED '
        'and had'),
    "watermark-run-named-behind-an-observed-record-at-zero-admitted": (
        ["readPass", "otherPublishes", "readPass"],
        'ev.res == "Ok" and seen == {ver: 2, e: 0, ck: {at: 0, n: 1}} and was == UNNAMED and had'),
    # A clear keeps the record's value. An UNNAMED record one version and one value above the observed named record
    # is a bump's write.
    "watermark-run-one-version-clear-refused": (ONE_VERSION_CLEAR,
                                                'ev.res == "Checkpoint" and withdrawn and floor == UNNAMED '
                                                'and pres == {at: 1, n: 1} and mark == {ver: 3, e: 1} '
                                                'and seen == {ver: 4, e: 2, ck: UNNAMED}'),
    # Another writer's bump and another tenure's drop stand two versions and one value above the observed named
    # record.
    "watermark-run-two-version-clear-admitted": (["other", "otherPublishes", "readPass", "other", "otherDrops",
                                                  "readPass"],
                                                 'ev.res == "Ok" and seen == {ver: 5, e: 2, ck: UNNAMED} '
                                                 'and was == {at: 1, n: 1} and under == {ver: 3, e: 1} '
                                                 'and mark == {ver: 5, e: 2}'),
    # The presence rule refuses the UNNAMED record at the marked version and value.
    "watermark-run-marked-version-clear-refused": (MARKED_CLEAR,
                                                   'ev.res == "Checkpoint" and withdrawn '
                                                   'and seen == {ver: 4, e: 2, ck: UNNAMED} '
                                                   'and mark == {ver: 4, e: 2} and pres == {at: 0, n: 1}'),
    # The floor refuses the UNNAMED record as a checkpoint regression; the mark alone reads a regression.
    "watermark-run-unnamed-beneath-the-floor-refused": (BENEATH_FLOOR, BENEATH_FLOOR_OUTCOME),
}
# The mutations of the model's text a run's instance takes beside its recipe.
RUN_MUTATIONS = {"watermark-run-older-behind-the-clear": [SIX_VERSIONS],
                 "watermark-run-dropped-named-again": [SIX_VERSIONS],
                 "watermark-run-restarted-reader-admits-the-dropped-name": [SIX_VERSIONS],
                 "watermark-run-two-version-clear-admitted": [SIX_VERSIONS]}
# Each mutation, the invariant it breaks, and the one replacement of the model's text.
MUTANTS = {
    "observe-accepts-any-result": ("NoAdoptionBelowMark", ("val regresses = below(r, mark)", "val regresses = false")),
    "observe-ignores-version": ("NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.e < m.e or reused")),
    "observe-ignores-value": ("NoAdoptionBelowMark", ("r.ver < m.ver or r.e < m.e or reused", "r.ver < m.ver or reused")),
    "observe-ignores-reuse": ("NoAdoptionBelowMark", ("val reused = r.ver == m.ver and r.e != m.e", "val reused = false")),
    "refusal-keeps-serving": ("RefusalWithdraws", ("val withdraws = refused", "val withdraws = false")),
    "withdrawn-issues-request": ("WithdrawnIsSilent",
                                 ('if (withdrawn) refuseWithdrawn("readPass") else all { take("readPass", current, false), unchangedStore }',
                                  'all { take("readPass", current, false), unchangedStore }')),
    "raise-without-record": ("MarkIsDurable", ("logMark' = if (raised and logged) r else logMark,", "logMark' = logMark,")),
    "restart-from-empty-mark": ("MarkIsDurable", ("mark' = logMark, withdrawn' = false, held' = UNHELD,",
                                                  "mark' = NONE, withdrawn' = false, held' = UNHELD,")),
    "raise-floor-without-record": ("MarkIsDurable", ("logFloor' = if (raised and logged) adopts else logFloor,",
                                                     "logFloor' = logFloor,")),
    "drop-bumps-value": ("DropKeepsValue", ("val kept = held.e", "val kept = held.e + 1")),
}
# Each recipe mutation of the floor: the invariant it breaks, its recipe and its replacements of the model's text.
FLOOR_MUTANTS = {
    # The rule admits every record without a checkpoint as a clear: a process admits the record that loses the
    # checkpoint it observed at the capturing session's own value.
    "floor-admits-any-clear": ("ClearFollowsPresence", RUNS["watermark-run-early-clear-refused"][0],
                               [("pure def clears(c: Ck, e: int): bool = e > c.at",
                                 "pure def clears(c: Ck, e: int): bool = true")]),
    # The adopted checkpoint is erased by the client's own drop: the older checkpoint named behind it then passes.
    "clear-erases-floor": ("NoAdoptionBelowFloor", DROPPED_SECOND + ["restart", RENAMES_FIRST, "readPass"],
                           [SIX_VERSIONS, ("if (got.ck.n > 0) got.ck else f", "got.ck")]),
    # No record without a checkpoint is a clear, as before the fallback: a process that observed the dropped
    # checkpoint withdraws on the record another tenure cleared.
    "floor-refuses-the-clear": ("ClearIsAdmitted",
                                ["other", "otherPublishes", "other", "readPass", "otherDrops", "readPass"],
                                [SIX_VERSIONS, ("pure def clears(c: Ck, e: int): bool = e > c.at",
                                                "pure def clears(c: Ck, e: int): bool = false")]),
    # Because got.e exceeds p.at, the mutated rule admits the UNNAMED record that stands one version and one value
    # above the named record the process observed.
    "presence-ignores-the-step": ("ClearFollowsPresence", ONE_VERSION_CLEAR,
                                  [("val cleared = stepped(got, m) and clears(p, got.e)",
                                    "val cleared = clears(p, got.e)")]),
    # The mutated presence rule admits the UNNAMED record at the marked version and value.
    "presence-ignores-the-marked-version": ("ClearFollowsPresence", MARKED_CLEAR,
                                            [("p.n > 0 and got.ck.n == 0 and (conflicts or unclear)",
                                              "p.n > 0 and got.ck.n == 0 and unclear")]),
    "stepped-admits-an-equal-rise": ("ClearFollowsPresence", ONE_VERSION_CLEAR,
                                     [("got.ver - m.ver > got.e - m.e", "got.ver - m.ver >= got.e - m.e")]),
    "presence-ignores-the-observed-unnamed": ("NameFollowsUnnamed", RENAMED_BEHIND_FLIP, [UNNAMED_FLOOR]),
}
# The mutated floor admits every UNNAMED record: the read of `BENEATH_FLOOR` ends as a regression of the mark.
FLOOR_IGNORES_UNNAMED = ("val early = got.ck.n == 0 and not(clears(f, got.e))", "val early = false")


def cases(Case):
    yield Case("watermark-typecheck", command="typecheck", family="watermark")
    yield Case("watermark-safety", invariant="safety", family="watermark")
    for name in INVARIANTS:
        yield Case(f"watermark-{name}", invariant=name, family="watermark")
    for witness in WITNESSES:
        yield Case(f"watermark-reach-{witness}", invariant="unreached", expected="violation", family="watermark",
                   extra=f"  val unreached = not({witness})\n")
    for name, (recipe, outcome) in RUNS.items():
        mutations = RUN_MUTATIONS.get(name, [])
        yield Case(name, invariant="runSafety", family="watermark", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, mutations=mutations,
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="watermark", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, mutations=mutations,
                   extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (invariant, mutation) in MUTANTS.items():
        yield Case(f"watermark-mutant-{name}", invariant=invariant, expected="violation", family="watermark",
                   mutations=[mutation])
    for name, (invariant, recipe, mutations) in FLOOR_MUTANTS.items():
        yield Case(f"watermark-mutant-{name}", invariant=invariant, expected="violation", family="watermark",
                   recipe=recipe, settings={"BOUND": str(len(recipe))}, mutations=mutations, trace=len(recipe) + 1)
    # The conjunction `safety` and a directed run's `runSafety` each reject a mutation themselves.
    yield Case("watermark-mutant-safety-observe-accepts-any-result", invariant="safety", expected="violation",
               family="watermark", mutations=[MUTANTS["observe-accepts-any-result"][1]])
    yield Case("watermark-mutant-floor-ignores-unnamed", invariant="runSafety", expected="violation",
               family="watermark", recipe=BENEATH_FLOOR, settings={"BOUND": str(len(BENEATH_FLOOR))},
               mutations=[FLOOR_IGNORES_UNNAMED], trace=len(BENEATH_FLOOR) + 1,
               extra=f"  val runSafety = safety and (turn == {len(BENEATH_FLOOR)} implies ({BENEATH_FLOOR_OUTCOME}))\n")
    flip = len(RENAMED_BEHIND_FLIP)
    yield Case("watermark-mutant-unnamed-floor-alone-refuses-the-renaming", invariant="runOutcome",
               expected="violation", family="watermark", recipe=RENAMED_BEHIND_FLIP, settings={"BOUND": str(flip)},
               mutations=[UNNAMED_FLOOR], trace=flip + 1,
               extra=f"  val runOutcome = turn == {flip} implies ({RENAMED_BEHIND_FLIP_OUTCOME})\n")
    # The committed-timeout witness holds only where the bump commits: with a timeout that never commits, no state
    # meets it.
    yield Case("watermark-uncommitted-timeout-is-unwitnessed", invariant="unreached", family="watermark",
               mutations=[('bump("bumpTimeoutCommit", hist.length() == held.ver, false)',
                           'bump("bumpTimeoutCommit", false, false)')],
               extra="  val unreached = not(witnessUnknownCommitted)\n")
    recipe = RUNS["watermark-run-restart-keeps-the-mark"][0]
    # A restart that starts from the empty mark leaves `mark` unequal to the logged mark, so `MarkIsDurable`, a conjunct of
    # `safety`, fails in the restart's own state, before the reads after it.
    yield Case("watermark-run-restart-keeps-the-mark-from-empty-mark", invariant="runSafety", expected="violation",
               family="watermark", recipe=recipe, settings={"BOUND": str(len(recipe))},
               mutations=[MUTANTS["restart-from-empty-mark"][1]], trace=recipe.index("restart") + 2,
               extra=f"  val runSafety = safety and (turn == {len(recipe)} implies true)\n")


def inputs(case, source):
    text = (source / "watermark.qnt").read_text()
    for old, new in case.mutations:
        if text.count(old) != 1:
            raise ValueError(f"{case.name}: mutation target is not unique")
        text = text.replace(old, new)
    extra = case.extra
    if case.recipe:
        extra += "  action recipe = any {\n" + "".join(
            f"    all {{ turn == {at}, {action} }},\n" for at, action in enumerate(case.recipe)) + "  }\n"
    bound = case.settings.get("BOUND", CONSTANTS["BOUND"])
    return {"watermark.qnt": text,
            "case.qnt": f'module watermarkCase {{\n  import watermark(BOUND = {bound}).* from "./watermark"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "typecheck":
        return [quint, "typecheck", "watermark.qnt"]
    return [quint, "verify", "case.qnt", "--main", "watermarkCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])
