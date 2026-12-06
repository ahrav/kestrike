"""Check the finite volume-loss model: safety from each root, a reachability witness per path, directed runs, at least one mutation per statement of each invariant, the guarded and blocked cases that complete under a mutation, and the Rust replay of its regenerated traces."""

# The ignored test that regenerates the traces `loss_fixtures.py` declares, requires them to equal the committed ones
# and replays them against the reconciler.
REPLAY_TEST = "failover::reconcile_tests::loss_replay::generated_loss_traces_replay"
CONSTANTS = {"BOUND": "9"}


def op(proc, name, shard, requests):
    """The actions of one step of process `proc`: its start and `requests` store requests."""
    return [f'begin({proc}, "{name}", {shard})'] + [f"request({proc})"] * requests


def typed(name, shard, vol, requests):
    """The actions of one step of the operator whose caller names `shard` by hand for `vol`: its start and `requests`
    store requests."""
    return [f'typed("{name}", {shard}, {vol})'] + ["request(0)"] * requests


# Shard 1 has an open receipt.
OPENED = ["lose(1)"] + op(1, "replacement", 1, 3)
# Reconciler 1 stands at the provider call of the issued attempt 1.
ISSUED = OPENED + op(1, "create", 1, 3)
# Reconciler 1's provider call creates volume 3.
CREATED = ISSUED + ['call(1, "make", true)', "request(1)", "request(1)"]
# Reconciler 1's flip step named volume 3 the spare of shard 1.
SPARED = CREATED + op(1, "flip", 1, 4)
# Shard 1 has a held receipt.
HELD = ["lose(1)", "impair(2)"] + op(1, "replacement", 1, 3)
# The operator released the hold of shard 1's receipt while volume 2 stays impaired.
RELEASED = HELD + op(0, "release", 1, 2)
# Reconciler 2 latched the hold while reconciler 1 stands at its provider call.
LATCHED = ISSUED + ["impair(2)"] + op(2, "create", 1, 2)
# Reconciler 2 latched the hold over the receipt that records volume 3.
COVERED = CREATED + ["impair(2)"] + op(2, "create", 1, 2)
# Reconciler 1's abandon step stands at the retirement write of volume 3.
FAILED = CREATED + ["lose(3)"] + op(1, "abandon", 1, 3)
# Reconciler 2's flip step stands at its spare write while reconciler 1 stands at the retirement write.
RACING = FAILED + op(2, "flip", 1, 3)
# A flip of a volume no shard record names yet: the shard read, the volume read, the receipt read, the spare write, the
# shard reread, the read of the unused spare, the read of the displaced volume, the fence write, the displaced volume's
# naming write, the receipt recheck and the flip write.
FLIP = op(1, "flip", 1, 11)
# Reconciler 1's flip stands at its receipt recheck after its fence raised the version of volume 3's record, which the
# control plane reported lost, and after it named shard 1 on volume 1, which it displaces.
FENCED = CREATED + ["lose(3)"] + op(1, "flip", 1, 9)
# Reconciler 1's flip activated volume 3 after the control plane reported it lost.
FLIPPED = CREATED + ["lose(3)"] + FLIP
# Reconciler 2 stands at its provider call under attempt 1's token after reconciler 1 recorded volume 3, the control
# plane reported it lost, and reconciler 1 retired it and opened attempt 2.
STALE = (ISSUED + op(2, "create", 1, 2) + ['call(1, "make", true)', "request(1)", "request(1)", "lose(3)"]
         + op(1, "abandon", 1, 7))
# Both reconcilers' flips of volume 3 stand at their flip writes: reconciler 2's found volume 3 named spare and volume
# 1 named for shard 1, so it wrote neither the spare nor the displaced volume's name.
DUELING = CREATED + op(1, "flip", 1, 10) + op(2, "flip", 1, 7)
# The operator's steps under a shard typed by hand, around reconciler 1's flip of shard 1 to volume 3. Before the flip:
# a retirement of volume 3 under shard 2, the flip steps for volume 3 under shard 2 and a retirement of volume 2, whose
# record names no shard, under shard 1, each refused. After it: a retirement of volume 1 under shard 2, refused; under
# shard 1, whose flip named it, committed; again under shard 1, settled; and again under shard 2, refused.
TYPED_BEFORE = typed("retire", 2, 3, 2) + typed("flip", 2, 3, 2) + typed("retire", 1, 2, 2)
TYPED_SHARD = (CREATED + TYPED_BEFORE + FLIP + typed("retire", 2, 1, 2) + typed("retire", 1, 1, 3)
               + typed("retire", 1, 1, 2) + typed("retire", 2, 1, 2))
# The operator's flip steps under shard 2 for volume 1, shard 1's first volume, around reconciler 1's flip of shard 1
# to volume 3. Before the flip the record of volume 1 reads provisioned and names no shard, and the spare naming
# refuses it. The flip's write names shard 1 on it and leaves it active, and the same steps then refuse it as a
# volume in use.
UNUSED_FIRST = typed("flip", 2, 1, 2) + CREATED + FLIP + typed("flip", 2, 1, 2)
# Each root pairs a fixed action prefix with the number of free actions its search takes after that prefix.
ROOTS = {
    "init": ([], 13),
    "opened": (OPENED, 9),
    "issued": (ISSUED, 9),
    "created": (CREATED, 9),
    "spared": (SPARED, 9),
    "held": (HELD, 9),
    "released": (RELEASED, 9),
    "latched": (LATCHED, 9),
    "covered": (COVERED, 9),
    "failed": (FAILED, 9),
    "racing": (RACING, 9),
    "fenced": (FENCED, 9),
    "flipped": (FLIPPED, 9),
    "dueling": (DUELING, 9),
    "stale": (STALE, 9),
}
ALL_IDLE = "PROCS.forall(p => st.procs.get(p) == IDLE)"
# The state each nonempty root's prefix leaves, checked at the prefix's last turn of its safety search.
STANDS = {
    "opened": "st.rcpts.get(1) == {exists: true, attempt: 1, phase: \"open\", vol: 0, held: false, released: false, "
              f"ver: 1}} and {ALL_IDLE}",
    "issued": 'st.rcpts.get(1).phase == "issued" and st.procs.get(1).pc == "call" and st.procs.get(1).rc.attempt == 1',
    "created": 'st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 '
               f"and st.vrecs.get(3).state == PROVISIONED and {ALL_IDLE}",
    "spared": 'st.shards.get(1).spare == 3 and st.procs.get(1).op == "flip" and st.procs.get(1).pc == "reread"',
    "held": f'st.rcpts.get(1).held and st.rcpts.get(1).phase == "open" and {ALL_IDLE}',
    "released": "st.rcpts.get(1).released and not(st.rcpts.get(1).held) and st.vols.get(2).health == IMPAIRED "
                f"and {ALL_IDLE}",
    "latched": 'st.rcpts.get(1).held and st.rcpts.get(1).phase == "issued" and st.procs.get(1).pc == "call" '
               "and st.procs.get(2) == IDLE",
    "covered": 'st.rcpts.get(1).held and st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 '
               f"and {ALL_IDLE}",
    "failed": 'st.procs.get(1).op == "abandon" and st.procs.get(1).pc == "retire" and st.procs.get(1).vol == 3',
    "racing": 'st.procs.get(1).pc == "retire" and st.procs.get(1).vol == 3 and st.procs.get(2).op == "flip" '
              'and st.procs.get(2).pc == "spare" and st.procs.get(2).vol == 3',
    "fenced": 'st.procs.get(1).op == "flip" and st.procs.get(1).pc == "recheck" and st.shards.get(1).spare == 3 '
              "and st.vrecs.get(3) == {state: PROVISIONED, ver: 2, shard: 1} and volRecs.get(1).shard == 1 "
              "and st.vols.get(3).health == LOST",
    "flipped": "st.shards.get(1).g == 2 and st.shards.get(1).active == 3 and st.vols.get(3).health == LOST "
               f"and {ALL_IDLE}",
    "dueling": 'PROCS.exclude(Set(OPERATOR)).forall(p => st.procs.get(p).op == "flip" and st.procs.get(p).pc == "flip" '
               "and st.procs.get(p).vol == 3) and st.shards.get(1).g == 1 and st.shards.get(1).spare == 3",
    "stale": 'st.procs.get(2).pc == "call" and st.procs.get(2).rc.attempt == 1 and st.procs.get(1) == IDLE '
             'and st.rcpts.get(1).attempt == 2 and st.rcpts.get(1).phase == "open" '
             "and st.vrecs.get(3).state == RETIRED",
}
# Each root's search must reach every witness mapped to that root.
WITNESSES = {
    "witnessHostLossRetains": "init",
    "witnessImpairedRetains": "init",
    "witnessIsolatedStart": "init",
    "witnessCorrelatedStart": "init",
    "witnessLatchDue": "opened",
    "witnessReplacementLatch": "opened",
    "witnessCreateLatch": "opened",
    "witnessHeldRefused": "held",
    "witnessHoldOutlivesRecovery": "held",
    "witnessRelease": "held",
    "witnessCreateAfterRelease": "latched",
    "witnessOpensOverReleased": "released",
    "witnessCallOverLatchedHold": "latched",
    "witnessIssued": "opened",
    "witnessMade": "issued",
    "witnessProviderFailed": "issued",
    "witnessMadeUnknown": "issued",
    "witnessKeptVolume": "issued",
    "witnessKeptFailed": "issued",
    "witnessStaleToken": "stale",
    "witnessRecorded": "issued",
    "witnessRecordRefused": "latched",
    "witnessFailedRaise": "issued",
    "witnessCrash": "opened",
    "witnessUnknownWrite": "opened",
    "witnessRetired": "failed",
    "witnessAbandoned": "failed",
    "witnessAbandonOpensHeld": "failed",
    "witnessNextTokenMakes": "failed",
    "witnessAbandonReplayed": "failed",
    "witnessAbandonHeld": "failed",
    "witnessProvisionFound": "issued",
    "witnessProvisionRetired": "stale",
    "witnessSpareNamed": "created",
    "witnessFlipOverNamedSpare": "spared",
    "witnessFlipped": "spared",
    "witnessFlipRefused": "dueling",
    "witnessFenceRefusesRetire": "racing",
    "witnessFlipRefusesHeld": "covered",
    "witnessBothHeld": "held",
    "witnessAbandonNamedActive": "flipped",
    "witnessAbandonNamedSpare": "fenced",
    "witnessReleaseAbsent": "init",
    "witnessReleaseUnheld": "opened",
    "witnessRetireForeignUnnamed": "init",
    "witnessRetireForeignNamed": "created",
    "witnessRetireForeignRetired": "stale",
    "witnessRetireNamed": "opened",
    "witnessDisplacedRetired": "flipped",
    "witnessRetireSettled": "flipped",
    "witnessRetireAbsent": "issued",
    "witnessSpareForeign": "created",
    "witnessSpareUnnamed": "init",
    "witnessDisplacedNamed": "spared",
    "witnessDisplacedFoundNamed": "fenced",
}
# Each directed run and the state its last action must reach.
RUNS = {
    "loss-run-host-loss": (
        ["hostLoss(1)"] + op(1, "replacement", 1, 1) + op(2, "create", 1, 1) + op(1, "abandon", 1, 1),
        "not(st.rcpts.get(1).exists) and st.calls == Set() and st.shards.get(1).g == 1"),
    "loss-run-isolated-replacement": (
        ISSUED + ['call(1, "make", false)'] + op(2, "create", 1, 2) + ['call(2, "make", true)', "request(2)",
                                                                       "request(2)"] + FLIP,
        "st.shards.get(1) == {g: 2, active: 3, spare: 0, ver: 3} and st.made.size() == 1 "
        "and st.rcpts.get(1).attempt == 1"),
    "loss-run-correlated-release": (
        HELD + op(1, "create", 1, 1) + ["recover(2)"] + op(1, "create", 1, 1) + op(0, "release", 1, 2)
        + op(1, "create", 1, 3) + ['call(1, "make", true)', "request(1)", "request(1)"] + FLIP,
        "st.shards.get(1).active == 3 and st.rcpts.get(1).released and not(st.rcpts.get(1).held)"),
    "loss-run-latch-after-issue": (
        LATCHED + ['call(1, "make", true)', "request(1)", "request(1)"] + op(2, "create", 1, 1)
        + op(0, "release", 1, 2) + op(2, "create", 1, 2) + ['call(2, "make", true)', "request(2)", "request(2)",
                                                            "request(2)"],
        'st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 and st.rcpts.get(1).released '
        "and st.made.size() == 1"),
    "loss-run-stale-token": (
        STALE + ['call(2, "make", true)', "request(2)", "request(2)", "request(2)"],
        'st.ev.pc == "reread" and st.ev.res == "stale" and st.rcpts.get(1).attempt == 2 and st.made.size() == 1'),
    "loss-run-crash-at-call": (
        ISSUED + ["crash(1)"] + op(2, "create", 1, 2) + ['call(2, "make", true)', "request(2)", "request(2)"],
        'st.rcpts.get(1).attempt == 1 and st.rcpts.get(1).phase == "created" and st.rcpts.get(1).vol == 3 '
        "and st.made == Set({shard: 1, attempt: 1, vol: 3})"),
    "loss-run-retirement": (
        CREATED + ["lose(3)"] + op(1, "abandon", 1, 7) + op(1, "create", 1, 3) + ['call(1, "fail", true)', "request(1)"]
        + op(1, "create", 1, 3) + ['call(1, "make", true)', "request(1)", "request(1)"] + FLIP,
        "st.shards.get(1).active == 4 and st.rcpts.get(1).attempt == 3 and st.vrecs.get(3).state == RETIRED"),
    "loss-run-typed-shard": (
        TYPED_SHARD,
        "volRecs.get(1) == {state: RETIRED, ver: 3, shard: 1} and volRecs.get(2) == {state: ACTIVE, ver: 1, shard: 0} "
        "and volRecs.get(3) == {state: PROVISIONED, ver: 2, shard: 1} "
        "and shardRecs.get(2) == {g: 1, active: 2, spare: 0, ver: 1} and retireWrites == Set({shard: 1, vol: 1}) "
        'and ev.pc == "settle" and ev.res == "foreign"'),
    "loss-run-unused-first-volume": (
        UNUSED_FIRST,
        "volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1} and shardRecs.get(1) == {g: 2, active: 3, spare: 0, ver: 3} "
        "and shardRecs.get(2) == {g: 1, active: 2, spare: 0, ver: 1} and spareWrites.size() == 1 "
        'and ev.op == "flip" and ev.pc == "volume" and ev.res == "conflict" and ev.vol == 1'),
}
# Each directed run's intermediate checks: the turn after an action and the state it must reach.
CHECKPOINTS = {
    "loss-run-isolated-replacement": [
        (len(ISSUED) + 1, 'st.ev.act == "call" and st.ev.res == "unknown" and not(st.ev.kept) '
                          'and st.made == Set({shard: 1, attempt: 1, vol: 3}) and st.rcpts.get(1).phase == "issued"'),
        (len(ISSUED) + 5, 'st.ev.act == "call" and st.ev.proc == 2 and st.ev.kept and st.ev.res == "volume" '
                          "and st.made.size() == 1 and st.procs.get(2).vol == 3"),
    ],
    "loss-run-crash-at-call": [
        (len(ISSUED) + 1, 'st.ev.act == "crash" and st.ev.proc == 1 and st.procs.get(1) == IDLE '
                          'and st.rcpts.get(1).phase == "issued" and st.calls == Set() and st.made == Set()'),
    ],
    "loss-run-typed-shard": [
        (len(CREATED) + 3, 'ev.op == "retire" and ev.pc == "named" and ev.res == "foreign" and ev.vol == 3'),
        (len(CREATED) + 6, 'ev.op == "flip" and ev.pc == "volume" and ev.res == "foreign" '
                           "and shardRecs.get(2).spare == 0"),
        (len(CREATED) + 9, 'ev.op == "retire" and ev.pc == "named" and ev.res == "foreign" and ev.vol == 2 '
                           "and volRecs.get(2).shard == 0"),
        (len(CREATED + TYPED_BEFORE + FLIP) + 3, 'ev.op == "retire" and ev.res == "foreign" and ev.vol == 1 '
                                                 "and volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1}"),
        (len(CREATED + TYPED_BEFORE + FLIP) + 7, 'ev.pc == "retire" and ev.res == "retire" '
                                                 "and volRecs.get(1).state == RETIRED"),
        (len(CREATED + TYPED_BEFORE + FLIP) + 10, 'ev.pc == "settle" and ev.res == "settled"'),
    ],
    "loss-run-unused-first-volume": [
        (3, 'ev.op == "flip" and ev.pc == "volume" and ev.res == "foreign" and ev.vol == 1 '
            "and volRecs.get(1) == {state: PROVISIONED, ver: 1, shard: 0} and shardRecs.get(2).spare == 0 "
            "and spareWrites == Set()"),
        (3 + len(CREATED) + 10, 'ev.pc == "displace" and ev.res == "ok" '
                                "and volRecs.get(1) == {state: ACTIVE, ver: 2, shard: 1}"),
    ],
}
# Each invariant `safety` conjoins and the statements it conjoins in turn; an invariant with none is one statement.
CLAUSES = {
    "HostLossCreatesNothing": ("receiptNeedsLoss", "callNeedsLoss", "flipNeedsLoss"),
    "CorrelatedHold": ("opensHeld", "latchFollows", "latchKeeps", "callNeedsIsolation", "holdNeedsImpairment"),
    "HeldReadCreatesNothing": (),
    "OnlyOperatorReleases": ("clearIsRelease", "markIsRelease"),
    "ReleaseIsFinal": ("releasedUnheld", "releaseStays"),
    "CreateAfterIssue": ("callCarriesIssued", "callFollowsIssue"),
    "OneVolumePerToken": (),
    "AttemptAdvancesOnlyOnTerminal": ("advanceIsTerminal", "retiredIsLost"),
    "EveryVolumeRecorded": ("madeIsRecorded", "createdIsMade", "recordedHasRecord"),
    "ActivatesOnlyUnheld": ("spareReadUnheld", "flipReadUnheld", "activeNotRetired", "activatesOnce"),
    "ShardFromRecords": ("madeKeepsShard", "flipNamesShard", "displacedLeftActive"),
    "RetireUnderNamedShard": ("retireNamesShard", "namedActiveNotRetired"),
    "NameUnderNamedShard": (),
}
INVARIANTS = tuple(CLAUSES)
STATEMENTS = tuple(statement for invariant, clauses in CLAUSES.items() for statement in clauses or (invariant,))
# The witnesses that reach the states each statement constrains: the left side of its implication, or a member of the
# set it ranges over.
REACHED_BY = {
    "receiptNeedsLoss": ("witnessIsolatedStart", "witnessHostLossRetains", "witnessImpairedRetains"),
    "callNeedsLoss": ("witnessMade",),
    "flipNeedsLoss": ("witnessFlipped",),
    "opensHeld": ("witnessCorrelatedStart", "witnessAbandonOpensHeld"),
    "latchFollows": ("witnessLatchDue",),
    "latchKeeps": ("witnessReplacementLatch", "witnessCreateLatch"),
    "callNeedsIsolation": ("witnessCreateAfterRelease",),
    "holdNeedsImpairment": ("witnessCorrelatedStart", "witnessReplacementLatch", "witnessCreateLatch",
                            "witnessAbandonOpensHeld"),
    "HeldReadCreatesNothing": ("witnessMade", "witnessCallOverLatchedHold"),
    "clearIsRelease": ("witnessRelease",),
    "markIsRelease": ("witnessRelease",),
    "releasedUnheld": ("witnessRelease", "witnessOpensOverReleased"),
    "releaseStays": ("witnessOpensOverReleased",),
    "callCarriesIssued": ("witnessMade",),
    "callFollowsIssue": ("witnessMade", "witnessKeptVolume"),
    "OneVolumePerToken": ("witnessKeptVolume", "witnessMadeUnknown"),
    "advanceIsTerminal": ("witnessFailedRaise", "witnessAbandoned", "witnessProvisionRetired"),
    "retiredIsLost": ("witnessRetired",),
    "madeIsRecorded": ("witnessNextTokenMakes", "witnessStaleToken"),
    "createdIsMade": ("witnessRecorded",),
    "recordedHasRecord": ("witnessRecorded",),
    "spareReadUnheld": ("witnessSpareNamed",),
    "flipReadUnheld": ("witnessFlipped",),
    "activeNotRetired": ("witnessFlipped", "witnessAbandonNamedActive"),
    "activatesOnce": ("witnessFlipped", "witnessFlipRefused"),
    "madeKeepsShard": ("witnessRecorded", "witnessSpareForeign"),
    "flipNamesShard": ("witnessFlipped", "witnessDisplacedNamed", "witnessDisplacedFoundNamed"),
    "displacedLeftActive": ("witnessFlipped", "witnessDisplacedNamed"),
    "retireNamesShard": ("witnessRetired", "witnessDisplacedRetired"),
    "namedActiveNotRetired": ("witnessRetireNamed", "witnessRetireForeignUnnamed", "witnessAbandonNamedActive"),
    "NameUnderNamedShard": ("witnessSpareNamed", "witnessSpareForeign", "witnessSpareUnnamed"),
}
EVIDENCE = "= p.lost.contains(rec.active)"
LATCH = 'else if (p.others > 0 and not(r.released) and not(r.held)) go({...p, rc: r}, "latch")'
HOLD = 'else if (p.others > 0 and not(r.released)) go({...p, rc: r}, "hold")'
START_WRITE = "held: p.others > 0, released: false, ver: 1}"
LATCH_WRITE = 'else if (p.pc == "latch") {...p.rc, held: true'
HOLD_WRITE = 'else if (p.pc == "hold") {...p.rc, held: true'
RECORD_WRITE = '{...p.rc, phase: "created", vol: p.vol, ver: p.rc.ver + 1}'
RELEASE_WRITE = "{...p.rc, held: false, released: true, ver: p.rc.ver + 1}"
NEXT_HOLD = "held: others > 0 and not(r.released)"
KNOWN = "val known = st.prov.keys().contains(t)"
NAMED = "if (rec.active == p.vol or rec.spare == p.vol)"
LOST_REPLY = "val after = if (not(reply)) IDLE"
# The two acknowledgements that lead a flip to its receipt recheck: the fence's, when the flip owes the displaced
# volume no write, and the displaced volume's naming write.
FENCE_SKIPS_RECHECK = [('if (p.dver > 0) "displace" else "recheck")', 'if (p.dver > 0) "displace" else "flip")'),
                       ('go({...p, dver: 0}, "recheck")', 'go({...p, dver: 0}, "flip")')]
UNUSED = 'else go({...p, vver: vrec.ver}, "displaced")'
BELONGS = "bool = named == shard"
RETIRE_BELONGS = '      else if (not(belongs(p.vshard, p.shard))) done("foreign")\n'
PROVISION_WRITE = "{state: PROVISIONED, ver: 1, shard: p.shard}"
# The spare naming's judgment of the shard its volume record names, and the flip's judgment of its spare's record.
SPARE_BELONGS = ('      else if (not(belongs(vrec.shard, p.shard))) done("foreign")\n', "")
FLIP_NAMEABLE = ('      else if (not(nameable(vrec.shard, p.shard))) done("foreign")\n', "")
# The spare naming under the flip's judgment in place of its own: it refuses a record that names another shard and
# admits one that names none.
SPARE_NAMEABLE = (SPARE_BELONGS[0], '      else if (not(nameable(vrec.shard, p.shard))) done("foreign")\n')
TOKEN_OMITS_SHARD = ("(int, int) = (shard, attempt)", "(int, int) = (1, attempt)")
HOST_LOSS_EVIDENCE = [(EVIDENCE, "= p.lost.contains(rec.active) or s.hostLost.contains(p.shard)")]
# Each mutation names the statement it breaks, the root whose search must find the violation, and its replacements.
MUTANTS = {
    "decide-reads-host-loss": ("receiptNeedsLoss", "init", HOST_LOSS_EVIDENCE),
    "decide-reads-impairment": ("receiptNeedsLoss", "init", [(
        EVIDENCE, "= p.lost.contains(rec.active) or s.vols.get(rec.active).health == IMPAIRED")]),
    "create-ignores-absent": ("callNeedsLoss", "init", [(
        'if (not(r.exists)) done("absent")\n      else if (r.held) done("held")', 'if (r.held) done("held")')]),
    "start-opens-unheld": ("opensHeld", "init", [(START_WRITE, "held: false, released: false, ver: 1}")]),
    "next-attempt-opens-unheld": ("opensHeld", "failed", [(NEXT_HOLD, "held: false")]),
    "create-ignores-others": ("latchFollows", "issued", [(HOLD, "")]),
    "replacement-skips-latch": ("latchFollows", "opened", [(LATCH + "\n      ", "")]),
    "hold-drops-volume": ("latchKeeps", "created", [(
        HOLD_WRITE + ", ver: p.rc.ver + 1}", HOLD_WRITE + ', phase: "issued", vol: 0, ver: p.rc.ver + 1}')]),
    "latch-drops-volume": ("latchKeeps", "created", [(
        LATCH_WRITE + ", ver: p.rc.ver + 1}", LATCH_WRITE + ', phase: "issued", vol: 0, ver: p.rc.ver + 1}')]),
    "latch-writes-unheld": ("latchKeeps", "opened", [(LATCH_WRITE, 'else if (p.pc == "latch") {...p.rc, held: p.rc.held')]),
    "hold-writes-unheld": ("latchKeeps", "opened", [(HOLD_WRITE, 'else if (p.pc == "hold") {...p.rc, held: p.rc.held')]),
    "hold-continues-to-call": ("callNeedsIsolation", "issued", [(
        'else if (p.pc == "latch" or p.pc == "hold") done("held")',
        'else if (p.pc == "latch") done("held")\n    else if (p.pc == "hold") go(p, "shard")')]),
    "others-forced-to-zero": ("callNeedsIsolation", "opened", [("others: seen, seen: seen", "others: 0, seen: seen")]),
    "start-holds-isolated": ("holdNeedsImpairment", "init", [(START_WRITE, "held: true, released: false, ver: 1}")]),
    "replacement-latches-isolated": ("holdNeedsImpairment", "opened", [(
        LATCH, 'else if (not(r.released) and not(r.held)) go({...p, rc: r}, "latch")')]),
    "create-holds-isolated": ("holdNeedsImpairment", "opened", [(
        HOLD, 'else if (not(r.released)) go({...p, rc: r}, "hold")')]),
    "next-attempt-holds-isolated": ("holdNeedsImpairment", "issued", [(NEXT_HOLD, "held: not(r.released)")]),
    "create-ignores-held": ("HeldReadCreatesNothing", "held", [('else if (r.held) done("held")\n', "")]),
    "isolated-observation-clears-hold": ("clearIsRelease", "held", [
        (LATCH, 'else if (not(r.released) and (p.others > 0) != r.held) go({...p, rc: r}, "latch")'),
        (LATCH_WRITE, 'else if (p.pc == "latch") {...p.rc, held: p.others > 0')]),
    "release-leaves-unmarked": ("clearIsRelease", "held", [(
        RELEASE_WRITE, "{...p.rc, held: false, released: false, ver: p.rc.ver + 1}")]),
    "release-drops-volume": ("clearIsRelease", "covered", [(
        RELEASE_WRITE, '{...p.rc, held: false, released: true, phase: "issued", vol: 0, ver: p.rc.ver + 1}')]),
    "release-unheld": ("markIsRelease", "opened", [(
        'else if (r.held) go({...p, rc: r}, "release") else done("unheld")', 'else go({...p, rc: r}, "release")')]),
    "release-keeps-hold": ("markIsRelease", "held", [(
        RELEASE_WRITE, "{...p.rc, held: true, released: true, ver: p.rc.ver + 1}")]),
    "reconciler-releases": ("markIsRelease", "held", [('(p == OPERATOR) == (op == "release"), ', "")]),
    "next-attempt-ignores-release": ("releasedUnheld", "released", [(NEXT_HOLD, "held: others > 0")]),
    "latch-ignores-release": ("releasedUnheld", "released", [(
        LATCH, 'else if (p.others > 0 and not(r.held)) go({...p, rc: r}, "latch")')]),
    "hold-ignores-release": ("releasedUnheld", "released", [(HOLD, 'else if (p.others > 0) go({...p, rc: r}, "hold")')]),
    "next-attempt-drops-release": ("releaseStays", "released", [(
        NEXT_HOLD + ", ver", NEXT_HOLD + ", released: false, ver")]),
    "create-calls-over-created": ("callCarriesIssued", "created", [(
        'if (p.rc.phase == "created") done(if (rec.g == 1) "created" else "stale")\n      else if (p.rc.phase == "open")',
        'if (p.rc.phase == "open")')]),
    "create-skips-issue": ("callFollowsIssue", "opened", [(
        '(if (rec.g == 1) go(p, "issue") else done("stale"))', '(if (rec.g == 1) go(p, "call") else done("stale"))')]),
    "provider-forgets-tokens": ("OneVolumePerToken", "issued", [(KNOWN, "val known = false")]),
    "abandon-skips-retire": ("advanceIsTerminal", "created", [(
        'if (vrec.state == RETIRED) go(p, "current") else go({...p, vver: vrec.ver, vshard: vrec.shard}, "named")',
        'go(p, "current")')]),
    "dropped-create-raises-attempt": ("advanceIsTerminal", "issued", [(
        LOST_REPLY, 'val after = if (not(reply)) {...proc, pc: "raise"}')]),
    "provision-overwrites-record": ("advanceIsTerminal", "stale", [(
        "s.vrecs.get(p.vol).state == ABSENT\n", "true\n")]),
    "abandon-ignores-loss": ("retiredIsLost", "created", [(' and p.lost.contains(r.vol)', "")]),
    "unknown-raises-attempt": ("madeIsRecorded", "issued", [(
        LOST_REPLY, 'val after = if (not(reply)) {...proc, pc: "raise"}')]),
    "provider-forgets-refusals": ("madeIsRecorded", "issued", [(
        KNOWN, KNOWN + ' and not(st.prov.get(t).kind == "failed" '
        "and proc.rc.attempt < st.rcpts.get(proc.shard).attempt)")]),
    "record-writes-another-volume": ("createdIsMade", "issued", [(
        RECORD_WRITE, '{...p.rc, phase: "created", vol: p.shard, ver: p.rc.ver + 1}')]),
    "record-skips-provision": ("recordedHasRecord", "issued", [(
        'else if (out.kind == "volume") {...proc, pc: "provision", vol: out.vol}',
        'else if (out.kind == "volume") {...proc, pc: "record", vol: out.vol}')]),
    "spare-skips-receipt-read": ("spareReadUnheld", "created", [('else go(p, "receipt")', 'else go(p, "spare")')]),
    "held-check-ignores-hold": ("spareReadUnheld", "covered", [(
        '= r.held and r.phase == "created" and r.vol == vol', "= false")]),
    "spare-ignores-hold": ("spareReadUnheld", "covered", [(
        'if (heldAt(r, p.vol)) done("held") else go({...p, rc: r}, "spare")', 'go({...p, rc: r}, "spare")')]),
    "flip-ignores-hold": ("flipReadUnheld", "fenced", [(
        'if (heldAt(r, p.vol)) done("held") else go({...p, rc: r}, "flip")', 'go({...p, rc: r}, "flip")')]),
    "flip-skips-recheck": ("flipReadUnheld", "spared", FENCE_SKIPS_RECHECK),
    "flip-rechecks-before-fence": ("flipReadUnheld", "spared", [
        (UNUSED, 'else if (heldAt(r, p.vol)) done("held")\n      else go({...p, vver: vrec.ver, rc: r}, "displaced")'),
        *FENCE_SKIPS_RECHECK]),
    "flip-skips-fence": ("activeNotRetired", "racing", [(
        '0 else displaced.ver}, "fence")', '0 else displaced.ver}, "recheck")')]),
    "abandon-retires-active": ("activeNotRetired", "flipped", [(NAMED, "if (rec.spare == p.vol)")]),
    "abandon-retires-spare": ("activeNotRetired", "fenced", [(NAMED, "if (rec.active == p.vol)")]),
    "flip-write-ignores-version": ("activatesOnce", "dueling", [(
        "else s.shards.get(p.shard).ver == p.sver\n", 'else p.pc == "flip" or s.shards.get(p.shard).ver == p.sver\n')]),
    "provision-names-no-shard": ("madeKeepsShard", "issued", [(
        PROVISION_WRITE, "{state: PROVISIONED, ver: 1, shard: 0}")]),
    "provision-names-other-shard": ("madeKeepsShard", "issued", [(
        PROVISION_WRITE, "{state: PROVISIONED, ver: 1, shard: other(p.shard)}")]),
    "flip-renames-foreign-spare": ("madeKeepsShard", "created", [SPARE_BELONGS, FLIP_NAMEABLE]),
    "flip-skips-displaced-name": ("flipNamesShard", "spared", [(
        "dver: if (displaced.shard == p.shard) 0 else displaced.ver", "dver: 0")]),
    "fence-unnames-spare": ("flipNamesShard", "spared", [(
        "{...s.vrecs.get(p.vol), shard: p.shard, ver: p.vver + 1}", "{...s.vrecs.get(p.vol), shard: 0, ver: p.vver + 1}")]),
    "displace-keeps-state": ("displacedLeftActive", "spared", [(
        "state: displacedState(s.vrecs.get(first(p.shard)).state)", "state: s.vrecs.get(first(p.shard)).state")]),
    "belongs-admits-unnamed": ("retireNamesShard", "init", [(BELONGS, "bool = named == shard or named == 0")]),
    "belongs-admits-other-shard": ("retireNamesShard", "created", [(BELONGS, "bool = named != 0")]),
    "retire-ignores-shard": ("namedActiveNotRetired", "init", [
        (RETIRE_BELONGS + '      else go(p, "retire")', '      else go(p, "retire")'),
        (RETIRE_BELONGS + '      else done("settled")', '      else done("settled")')]),
    "spare-ignores-shard": ("NameUnderNamedShard", "created", [SPARE_BELONGS]),
    "spare-admits-unnamed": ("NameUnderNamedShard", "init", [SPARE_NAMEABLE]),
}
# Each recipe mutation names the statement it breaks at its recipe's last action, the recipe and its replacements.
RUN_MUTANTS = {
    "host-loss-flips": ("flipNeedsLoss", ["hostLoss(1)"] + CREATED[1:] + FLIP, HOST_LOSS_EVIDENCE),
    "token-omits-shard": (
        "createdIsMade",
        CREATED + ["lose(2)"] + op(2, "replacement", 2, 3) + op(0, "release", 2, 2) + op(2, "create", 2, 3)
        + ['call(2, "make", true)'] + ["request(2)"] * 3,
        [TOKEN_OMITS_SHARD, ('if (vrec.state == PROVISIONED and vrec.shard == p.shard) go(p, "record")',
                             'if (vrec.state == PROVISIONED) go(p, "record")')]),
}
# Each guarded search runs its root under mutations that take one judgment out and must complete with its statement
# kept, since a second judgment refuses: the statement, the root, the replacements and the refusal the same search
# must reach. The unchanged model reaches no such refusal, so it defines no witness for it. With the spare naming's
# judgment out, the flip refuses at its read of the spare, whose record names the other shard.
GUARDS = {
    "flip-refuses-foreign-spare": ("madeKeepsShard", "created", [SPARE_BELONGS],
                                   'ev.op == "flip" and ev.pc == "unused" and ev.res == "foreign"'),
}
# Each blocked search runs its root under a mutation that makes a judgment refuse what it admits, and must complete
# with its witness unreached: the witness, the root and the replacements. The flip's judgment of the shard a volume
# record names admits two records, and each has its case: with the record that names the flip's shard refused, no flip
# passes its read of the spare; with the record that names no shard refused, no flip passes its read of a displaced
# volume that no flip named.
NAMEABLE = "bool = named == 0 or named == shard"
BLOCKS = {
    "nameable-refuses-own-shard": ("witnessFlipped", "spared", [(NAMEABLE, "bool = named == 0")]),
    "nameable-refuses-unnamed": ("witnessDisplacedNamed", "spared", [(NAMEABLE, "bool = named == shard")]),
}
# Each guarded run takes its recipe under mutations and must keep its statement and end in the state it names.
GUARD_RUNS = {
    "record-name-refuses-colliding-token": (
        "createdIsMade", RUN_MUTANTS["token-omits-shard"][1], [TOKEN_OMITS_SHARD],
        'ev.op == "create" and ev.pc == "reread" and ev.res == "conflict" '
        'and receipts.get(2).phase == "issued" and volRecs.get(3).shard == 1 and madeVols.size() == 1'),
}


def rooted(prefix, stand=None):
    """The action that takes the prefix's actions in order and then free actions of the model's `step`. With `stand`,
    the first free action is enabled only in a state that meets it, so a prefix that ends elsewhere disables the
    search."""
    free = (f"    all {{ turn == {len(prefix)}, {stand}, step }},\n    all {{ turn > {len(prefix)}, step }},\n"
            if stand else f"    all {{ turn >= {len(prefix)}, step }},\n")
    return "  action rooted = any {\n" + "".join(
        f"    all {{ turn == {at}, {action} }},\n" for at, action in enumerate(prefix)) + free + "  }\n"


def bound(root):
    """The root's `BOUND`: its prefix and at least one free action after it."""
    prefix, free = ROOTS[root]
    if free < 1:
        raise ValueError(f"root {root}: the search must take at least one free action after its prefix")
    return len(prefix) + free


def cases(Case):
    yield Case("loss-typecheck", command="typecheck", family="loss")
    yield Case("loss-replay", command="replay", family="loss")
    for root, (prefix, _) in ROOTS.items():
        stand = f" and (turn == {len(prefix)} implies ({STANDS[root]}))" if prefix else ""
        yield Case(f"loss-safety-{root}", invariant="rootSafety", family="loss", settings={"BOUND": str(bound(root))},
                   step="rooted", extra=rooted(prefix) + f"  val rootSafety = safety{stand}\n", depth=bound(root) + 1)
    for witness, root in WITNESSES.items():
        prefix = ROOTS[root][0]
        yield Case(f"loss-reach-{witness}", invariant="unreached", expected="violation", family="loss",
                   settings={"BOUND": str(bound(root))}, step="rooted", after=len(prefix) + 1,
                   extra=rooted(prefix) + f"  val unreached = not({witness})\n")
    for name, points in CHECKPOINTS.items():
        if name not in RUNS:
            raise ValueError(f"checkpoints name {name}, which is no directed run")
        for at, _ in points:
            if not 0 < at <= len(RUNS[name][0]):
                raise ValueError(f"{name}: checkpoint turn {at} lies outside its recipe")
    for name, (recipe, outcome) in RUNS.items():
        checks = "".join(f" and (turn == {at} implies ({state}))" for at, state in CHECKPOINTS.get(name, []))
        yield Case(name, invariant="runSafety", family="loss", recipe=recipe, settings={"BOUND": str(len(recipe))},
                   extra=f"  val runSafety = safety{checks} and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="loss", recipe=recipe,
                   settings={"BOUND": str(len(recipe))},
                   extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (statement, root, mutations) in MUTANTS.items():
        prefix = ROOTS[root][0]
        yield Case(f"loss-mutant-{name}", invariant=statement, expected="violation", family="loss",
                   settings={"BOUND": str(bound(root))}, step="rooted", after=len(prefix) + 1,
                   extra=rooted(prefix, STANDS.get(root)), mutations=mutations)
    for name, (statement, recipe, mutations) in RUN_MUTANTS.items():
        yield Case(f"loss-mutant-{name}", invariant=statement, expected="violation", family="loss", recipe=recipe,
                   settings={"BOUND": str(len(recipe))}, mutations=mutations)
    for name, (statement, root, mutations, refusal) in GUARDS.items():
        prefix = ROOTS[root][0]
        yield Case(f"loss-guard-{name}", invariant="guarded", family="loss", settings={"BOUND": str(bound(root))},
                   step="rooted", mutations=mutations, depth=bound(root) + 1,
                   extra=rooted(prefix) + f"  val guarded = {statement} and (turn == {len(prefix)} implies "
                                          f"({STANDS[root]}))\n")
        yield Case(f"loss-guard-{name}-reached", invariant="unreached", expected="violation", family="loss",
                   settings={"BOUND": str(bound(root))}, step="rooted", after=len(prefix) + 1, mutations=mutations,
                   extra=rooted(prefix, STANDS[root]) + f"  val unreached = not({refusal})\n")
    for name, (witness, root, mutations) in BLOCKS.items():
        prefix = ROOTS[root][0]
        yield Case(f"loss-block-{name}", invariant="blocked", family="loss", settings={"BOUND": str(bound(root))},
                   step="rooted", mutations=mutations, depth=bound(root) + 1,
                   extra=rooted(prefix) + f"  val blocked = not({witness}) and (turn == {len(prefix)} implies "
                                          f"({STANDS[root]}))\n")
    for name, (statement, recipe, mutations, outcome) in GUARD_RUNS.items():
        yield Case(f"loss-guard-{name}", invariant="guarded", family="loss", recipe=recipe, mutations=mutations,
                   settings={"BOUND": str(len(recipe))},
                   extra=f"  val guarded = {statement} and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"loss-guard-{name}-reached", invariant="unreached", expected="violation", family="loss",
                   recipe=recipe, mutations=mutations, settings={"BOUND": str(len(recipe))},
                   extra=f"  val unreached = not(turn == {len(recipe)} and ({outcome}))\n")


def inputs(case, source):
    text = (source / "loss.qnt").read_text()
    for old, new in case.mutations:
        if text.count(old) != 1:
            raise ValueError(f"{case.name}: mutation target is not unique")
        text = text.replace(old, new)
    extra = case.extra
    if case.recipe:
        extra += "  action recipe = any {\n" + "".join(
            f"    all {{ turn == {at}, {action} }},\n" for at, action in enumerate(case.recipe)) + "  }\n"
    limit = case.settings.get("BOUND", CONSTANTS["BOUND"])
    return {"loss.qnt": text,
            "case.qnt": f'module lossCase {{\n  import loss(BOUND = {limit}).* from "./loss"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "replay":
        return ["cargo", "test", "-p", "kestrike", "--lib", "--", "--ignored", "--exact", REPLAY_TEST, "--nocapture"]
    if case.command == "typecheck":
        return [quint, "typecheck", "loss.qnt"]
    step = ["--step", "recipe"] if case.recipe else ["--step", case.step] if case.step else []
    return [quint, "verify", "case.qnt", "--main", "lossCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + step
