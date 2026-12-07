"""Check the finite model of the end that binds its instance: safety in each root, a reachability witness per outcome, directed runs, one mutation per invariant and the Rust replay of its regenerated traces."""

CONSTANTS = {"BOUND": "9", "ROOT": "1"}
# The model's roots by the number `ROOT` takes (`start` in `endbind.qnt`).
ROOTS = {"stuck": "1", "free": "2", "stored": "3", "ended": "4"}
# The steps each root's searches take. `free` and `stored` hold more entries that take an instance, so each of
# their steps has more successors, and they search one step less.
BOUNDS = {"stuck": "9", "free": "8", "stored": "8", "ended": "9"}
# The ignored test that regenerates the traces `endbind_fixtures.py` declares, requires them to equal the committed
# ones and replays them against the reconciler.
REPLAY_TEST = "failover::reconcile_tests::endbind_replay::generated_endbind_traces_replay"


def end(proc, host, lookup, requests=0):
    """The steps of one end of `host`'s latest entry with the directory's instance `lookup`: its start and
    `requests` requests. A whole end takes four, a refused one two, and one over an ended entry three."""
    return [f'begin({proc}, "end", {host}, {lookup})'] + [f"request({proc})"] * requests


def gone(proc, host, requests=0):
    """The steps of one gone mark of `host`'s latest entry: its start and `requests` requests, three for a whole
    one and one for a host with no detach witness."""
    return [f'begin({proc}, "gone", {host}, 0)'] + [f"request({proc})"] * requests


def ends(act, operation, res):
    return f'st.ev.act == "{act}" and st.ev.op == "{operation}" and st.ev.res == "{res}"'


def holds(entry, host, kind, inst):
    return f'st.entries[{entry}] == {{host: {host}, kind: "{kind}", inst: {inst}}}'


# An entry `e` took its first instance in the last step.
BOUND_NOW = "st.was[e].inst == 0 and st.entries[e].inst != 0"
# An entry of the given kind binds the instance the end's directory listed.
LISTED = 'st.entries.indices().exists(e => st.entries[e].kind == "{}" and st.entries[e].inst == st.ev.lookup)'
# The entry a `bind` step named, before the step.
NAMED = "st.was[st.ev.seq]"
# A `bind` step proposed an instance for its host's live attach that binds none, and an entry of the given kind
# binds that instance.
OVER = ('st.ev.act == "bind" and st.ev.res == "{}" and first(st.was, st.ev.seq) and '
        'st.was.indices().exists(o => st.was[o].kind == "{}" and st.was[o].inst == st.ev.inst)')
# Each witness names a state the model must reach from the root it stands under: an outcome of a request, of a
# delivery or of another writer's proposal.
WITNESSES = {
    "stuck": {
        "EndedAsItStands": 'st.ev.act == "write" and st.ev.op == "end" and st.ev.res == "" and st.entries == '
        'st.was.replaceAt(1, {host: 2, kind: "ended", inst: 2})',
        "BoundInTheEndingWrite": 'st.ev.act == "write" and st.ev.op == "end" and '
        f'st.entries.indices().exists(e => {BOUND_NOW} and st.entries[e].kind == "ended")',
        "EndReturned": ends("read", "end", "ended"),
        "EndRefusedWithNoRow": ends("read", "end", "norow"),
        "EndRefusedOverALiveAttachsInstance": ends("read", "end", "taken") + " and " + LISTED.format("attach"),
        "EndRefusedForTheOwner": ends("read", "end", "named"),
        "EndWriteRefused": ends("write", "end", "condition"),
        "GoneRefusedWithNoWitness": ends("read", "gone", "nowitness"),
        "UnknownCommitted": 'st.ev.act == "commit" and st.entries != st.was',
        "UnknownLost": 'st.ev.act == "lost"',
        "Held": 'st.ev.act == "hold"',
        "DeliveryCommitted": 'st.ev.act == "deliver" and st.ev.res == "committed"',
        "DeliveryRefused": 'st.ev.act == "deliver" and st.ev.res == "refused"',
        "FirstInstanceAsItStaysAnAttach": 'st.ev.act == "bind" and st.ev.res == "admitted" and st.ev.kind == "attach"',
        "FirstInstanceInTheWriteThatEndsIt": 'st.ev.act == "bind" and st.ev.res == "admitted" and st.ev.kind == "ended"',
        "SecondInstanceRefused": f'st.ev.act == "bind" and st.ev.res == "refused" and {NAMED}.inst != 0 and st.ev.inst != 0',
        "LostInstanceRefused": f'st.ev.act == "bind" and st.ev.res == "refused" and {NAMED}.inst != 0 and st.ev.inst == 0',
        "FirstInstanceRefusedOverALiveAttachsInstance": OVER.format("refused", "attach"),
    },
    "free": {
        "BoundToAGoneEntrysInstance": 'st.ev.act == "write" and st.ev.op == "end" and st.entries.indices().exists(e => '
        f'{BOUND_NOW} and st.entries.indices().exists(g => st.entries[g].kind == "gone" and '
        "st.entries[g].inst == st.entries[e].inst))",
        "FirstInstanceAGoneEntryHeld": OVER.format("admitted", "gone"),
    },
    "stored": {
        "InstanceRefusedOnAnEndedEntry": f'st.ev.act == "bind" and st.ev.res == "refused" and {NAMED}.kind == "ended" '
        f"and {NAMED}.inst == 0",
        "InstanceRefusedOnAHiddenAttach": f'st.ev.act == "bind" and st.ev.res == "refused" and {NAMED}.kind == "attach" '
        f"and {NAMED}.inst == 0",
        "EndFoundAStoredEntry": ends("read", "end", "found") + " and st.entries[1].inst == 0",
        "NoWitnessForAStoredEntry": ends("read", "gone", "nowitness") + " and st.ev.h == 2",
        "HiddenAttachStaysAsTheLiveOneEnds": 'st.ev.act == "write" and st.ev.op == "end" and '
        + holds(4, 3, "ended", 3) + " and " + holds(2, 3, "attach", 0),
    },
    "ended": {
        "EndFoundTheEntryEnded": ends("read", "end", "found"),
        "EndRefusedOverAnEndedEntrysInstance": ends("read", "end", "taken") + " and " + LISTED.format("ended"),
        "EndRefusedWithNoLiveEntry": ends("read", "end", "nolive"),
        "GoneMarked": ends("write", "gone", "gone"),
        "GoneFound": ends("read", "gone", "found"),
        "FirstInstanceRefusedOverAnEndedEntrysInstance": OVER.format("refused", "ended"),
        "GoneWriteRefused": ends("write", "gone", "condition"),
    },
}
# The change's own history: the end of host 3's entry refuses with no row and over the instance host 2's attach
# binds, host 2's entry ends as it stands, the end of host 3's refuses over the instance that ended entry binds, and
# then binds instance 3 in the write that ends it; a second end finds it ended, and the gone mark lands.
BINDING_END = (end(0, 3, 0, 2) + end(0, 3, 2, 2) + end(0, 2, 0, 4) + end(0, 3, 2, 2) + end(0, 3, 3, 4) + end(1, 3, 0, 3)
               + gone(1, 3, 3))
RUNS = {
    "endbind-run-binding-end": (
        "stuck", BINDING_END,
        'st.ev.res == "gone" and ' + holds(1, 2, "ended", 2) + " and " + holds(2, 3, "gone", 3) + " and st.ver == 4"),
    # Two ends of one entry read the record; one writes, the other's write refuses on its condition, and its retry
    # finds the entry ended.
    "endbind-run-racing-ends": (
        "stuck", end(0, 3, 3, 2) + end(1, 3, 3, 2) + ["request(1)", "request(0)", "request(1)"] + end(0, 3, 3, 3),
        'st.ev.res == "found" and ' + holds(2, 3, "ended", 3) + " and st.ver == 2"),
    # The instance a gone entry binds is free: host 3's entry ends bound to it, and host 2's own later attach then
    # finds it taken.
    "endbind-run-gone-instance-is-free": (
        "free", end(0, 3, 2, 4) + end(1, 2, 2, 2),
        'st.ev.res == "taken" and ' + holds(3, 3, "ended", 2) + " and " + holds(2, 2, "attach", 0)),
    # A stored record: the ended entry that names none takes no instance, no witness and no gone mark, and an end
    # over it returns with no write; the hidden attach takes none, and host 3's live attach ends bound.
    "endbind-run-stored-record": (
        "stored", ['bind(1, "ended", 2)', 'bind(1, "gone", 2)'] + gone(0, 2, 1) + end(0, 2, 2, 3)
        + ['bind(2, "attach", 3)', 'bind(2, "ended", 3)'] + end(1, 3, 3, 4),
        'st.ev.res == "ended" and ' + holds(1, 2, "ended", 0) + " and " + holds(2, 3, "attach", 0) + " and "
        + holds(4, 3, "ended", 3) + " and st.ver == 2"),
}
FIRST = "es[e].inst == 0 and live(es, es[e].host) == e"
# The successor rule's clause on the instance a live attach takes, and the rule without it.
FREE = ("(first(es, e) and not(taken(es, inst)))", "first(es, e)")
BINDS = '    else {...p, pc: 2, ver: s.ver, seq: last, kind: "ended", inst: p.lookup}\n'
NO_ROW = ('    else if (p.lookup == 0) ended(p, "norow")\n',
          '    else if (p.lookup == 0) {...p, pc: 2, ver: s.ver, seq: last, kind: "ended", inst: 0}\n')
TAKEN = ('    else if (taken(es, p.lookup)) ended(p, "taken")\n', "")
# Each mutant changes one rule of the model and must violate the invariant it names at its recipe's last step.
MUTANTS = {
    "end-drops-the-binding": ("stuck", "EndBinds", end(0, 3, 3, 3), (BINDS, BINDS.replace("inst: p.lookup", "inst: 0"))),
    "end-without-a-row-ends-unbound": ("stuck", "EndBinds", end(0, 3, 0, 3), NO_ROW),
    "binding-ahead-of-the-end": ("stuck", "BindsInTheEndingWrite", end(0, 3, 3, 3),
                                 (BINDS, BINDS.replace('kind: "ended"', 'kind: "attach"'))),
    "end-binds-a-taken-instance-twice": ("stuck", "EndBindsAFreeInstance", end(0, 3, 2, 3), TAKEN),
    "held-end-lands-on-a-moved-record": (
        "free", "EndBindsAFreeInstance", end(0, 3, 2, 2) + ['unknown(0, "hold")', 'bind(2, "attach", 2)', "deliver"],
        ("st' = {...(if (lands(st, st.held)) committed(st, st.held) else st), was:", "st' = {...committed(st, st.held), was:")),
    "end-without-a-row": ("stuck", "NoRowRefuses", end(0, 3, 0, 2), NO_ROW),
    "end-binds-a-taken-instance": ("stuck", "TakenRefuses", end(0, 3, 2, 2), TAKEN),
    "rule-binds-an-ended-entry": ("stored", "EndedTakesNone", ['bind(1, "ended", 2)'],
                                  (FIRST, "es[e].inst == 0 and latest(es, es[e].host) == e")),
    "rule-binds-a-hidden-attach": ("stored", "NoLiveAttachTakesNone", ['bind(2, "attach", 3)'],
                                   (FIRST, 'es[e].inst == 0 and es[e].kind == "attach"')),
    "rule-binds-a-second-instance": ("stuck", "BoundTakesNoSecond", ['bind(1, "attach", 3)'],
                                     (FIRST, "live(es, es[e].host) == e")),
    "rule-binds-an-ended-entrys-instance": ("ended", "OneEntryBindsAnInstance", ['bind(2, "attach", 2)'], FREE),
    "rule-binds-a-live-attachs-instance": ("stuck", "OneEntryBindsAnInstance", ['bind(2, "ended", 2)'], FREE),
    "rule-moves-a-witnessed-entry": ("ended", "WitnessHolds",
                                     gone(0, 2, 1) + ['bind(2, "attach", 2)', "request(0)"], FREE),
    "witness-without-an-instance": (
        "stored", "GoneNamesItsInstance", gone(0, 2, 3),
        ('    else if (es[last].kind != "ended" or es[last].inst == 0) -1\n',
         '    else if (es[last].kind != "ended") -1\n    else if (es[last].inst == 0) last\n')),
}
# A model that refuses more breaks no invariant: an end and a rule that count a gone entry's instance as taken must
# complete the search of the `free` root with `BoundToAGoneEntrysInstance` and `FirstInstanceAGoneEntryHeld`
# unreached.
BLOCKED = {
    "end-counts-a-gone-instance": (
        "free", ("BoundToAGoneEntrysInstance", "FirstInstanceAGoneEntryHeld"),
        ('es[e].inst == inst and (es[e].kind == "attach" or es[e].kind == "ended"))', "es[e].inst == inst)")),
}


def cases(Case):
    yield Case("endbind-typecheck", command="typecheck", family="endbind")
    yield Case("endbind-replay", command="replay", family="endbind")
    for root, number in ROOTS.items():
        settings = {"BOUND": BOUNDS[root], "ROOT": number}
        yield Case(f"endbind-{root}-safety", invariant="safety", family="endbind", settings=settings)
        for witness, reached in WITNESSES[root].items():
            yield Case(f"endbind-{root}-reach-{witness}", invariant="unreached", expected="violation", family="endbind",
                       settings=settings, extra=f"  val unreached = not({reached})\n")
    for name, (root, recipe, outcome) in RUNS.items():
        settings = {"BOUND": str(len(recipe)), "ROOT": ROOTS[root]}
        yield Case(name, invariant="runSafety", family="endbind", recipe=recipe, settings=settings,
                   extra=f"  val runSafety = safety and (turn == {len(recipe)} implies ({outcome}))\n")
        yield Case(f"{name}-reached", invariant="runWitness", expected="violation", family="endbind", recipe=recipe,
                   settings=settings, extra=f"  val runWitness = not(turn == {len(recipe)} and ({outcome}))\n")
    for name, (root, invariant, recipe, mutation) in MUTANTS.items():
        yield Case(f"endbind-mutant-{name}", invariant=invariant, expected="violation", family="endbind", recipe=recipe,
                   settings={"BOUND": str(len(recipe)), "ROOT": ROOTS[root]}, mutations=[mutation])
    for name, (root, witnesses, mutation) in BLOCKED.items():
        reached = " or ".join(f"({WITNESSES[root][witness]})" for witness in witnesses)
        yield Case(f"endbind-mutant-{name}", invariant="unreached", family="endbind",
                   settings={"BOUND": BOUNDS[root], "ROOT": ROOTS[root]}, mutations=[mutation],
                   extra=f"  val unreached = not({reached})\n")


def inputs(case, source):
    text = (source / "endbind.qnt").read_text()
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
    bound, root = (case.settings.get(name, CONSTANTS[name]) for name in ("BOUND", "ROOT"))
    return {"endbind.qnt": text,
            "case.qnt": f'module endbindCase {{\n  import endbind(BOUND = {bound}, ROOT = {root}).* from "./endbind"\n{extra}}}\n'}


def command(case, quint, directory, port):
    if case.command == "replay":
        return ["cargo", "test", "-p", "kestrike", "--lib", "--", "--ignored", "--exact", REPLAY_TEST, "--nocapture"]
    if case.command == "typecheck":
        return [quint, "typecheck", "endbind.qnt"]
    return [quint, "verify", "case.qnt", "--main", "endbindCase", "--server-endpoint", f"127.0.0.1:{port}",
            "--backend", "tlc", "--tlc-config", str(directory / "tlc.json"), "--invariant", case.invariant] + (
                ["--step", "recipe"] if case.recipe else [])
