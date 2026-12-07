"""Traces of the binding-end model for the replay against `Reconciler`: the directed recipes and seeded runs of `step`.

Each trace is one `quint run --mbt` of `endbind.qnt` in one root. A directed trace follows one recipe; a seeded trace
takes `STEPS` steps of the model's own `step` under the seed its name carries. Every trace records under
`#meta.endbind` the model's digest, its root and its recipe or seed, and the Rust replay refuses a trace whose digest
differs from the model's.

    python3 quint/endbind_fixtures.py --quint QUINT --output DIRECTORY
"""

import argparse
import hashlib
import importlib.util
import json
import subprocess
from pathlib import Path
from types import SimpleNamespace

SOURCE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("endbind_check", SOURCE / "endbind_check.py")
endbind_check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(endbind_check)

FIXTURES = "crates/kestrike/src/failover/endbind_replay_fixtures"
STEPS = 24
# Four seeded runs in each root.
SEEDS = {root: tuple(range(0x3155 + 32 * at, 0x3159 + 32 * at)) for at, root in enumerate(endbind_check.ROOTS)}
end, gone = endbind_check.end, endbind_check.gone
RECIPES = {name.removeprefix("endbind-run-").replace("-", "_"): (root, recipe)
           for name, (root, recipe, _) in endbind_check.RUNS.items()}
RECIPES.update({
    # Unknown outcomes of the end's write: a lost binding end leaves the entry as it was, a committed one ends it
    # bound and the retry finds it ended; a held end of a bound entry lands, and its retry finds it ended.
    "unknown_outcomes_of_the_end": ("stuck", end(0, 3, 3, 2) + ['unknown(0, "lost")'] + end(0, 3, 3, 2)
                                    + ['unknown(0, "commit")'] + end(0, 3, 3, 3) + end(1, 2, 0, 2)
                                    + ['unknown(1, "hold")', "deliver"] + end(1, 2, 0, 3)),
    # A held binding end meets a record that moved: another writer gave the live attach its first instance as it
    # stayed an attach, the delivery refuses, and the next end takes the entry as it stands, with no row.
    "held_end_refused_after_a_binding": ("stuck", end(0, 3, 3, 2) + ['unknown(0, "hold")', 'bind(2, "attach", 3)',
                                                                     "deliver"] + end(0, 3, 0, 4)),
    # Other writers' proposals at the successor rule: a bound attach takes no second instance and loses none, as
    # it stays an attach or ends; a live attach that binds none takes its first in the write that ends it; the
    # ended entry takes no other. Then the owner's entry refuses its end, the gone mark lands, and an end of a
    # host whose latest entry is gone refuses.
    "other_writers_proposals": ("stuck", ['bind(1, "attach", 3)', 'bind(1, "ended", 3)', 'bind(1, "attach", 0)',
                                          'bind(1, "ended", 0)', 'bind(2, "ended", 3)', 'bind(2, "ended", 1)',
                                          'bind(2, "gone", 1)'] + end(0, 1, 1, 2) + gone(0, 3, 3) + end(0, 3, 3, 2)),
    # Two gone marks of one entry: the second finds it gone, and a third takes no witness.
    "racing_gone_marks": ("ended", gone(0, 2, 1) + gone(1, 2, 3) + ["request(0)"] + gone(0, 2, 1)),
    # Between a gone mark's witness and its mark another writer proposes, for a live attach that binds none, the
    # witnessed instance, which the ended entry binds, and the instance the owner's live attach binds, each as the
    # attach stays and in the write that ends it: the rule refuses all four. The mark lands, and the instance,
    # now a gone entry's, is the live attach's to take.
    "gone_mark_meets_a_shared_instance": ("ended", gone(0, 2, 1) + ['bind(2, "attach", 2)', 'bind(2, "ended", 2)',
                                                                    'bind(2, "attach", 1)', 'bind(2, "ended", 1)']
                                          + ["request(0)"] * 2 + ['bind(2, "attach", 2)'] + gone(0, 2, 1)),
    # The gone mark's write: held and refused at its delivery after the record moved, lost, and, of two marks that
    # read the record, one held and delivered and the other refused on its condition.
    "gone_write_outcomes": ("ended", gone(0, 2, 2) + ['unknown(0, "hold")', 'bind(2, "attach", 3)', "deliver"]
                            + gone(0, 2, 2) + ['unknown(0, "lost")'] + gone(0, 2, 2) + gone(1, 2, 2)
                            + ['unknown(1, "hold")', "deliver", "request(0)"] + gone(1, 2, 1)),
    # An end refuses over the instance an ended entry binds; once that entry is gone its instance is free, and the
    # end binds it.
    "end_meets_an_ended_entrys_instance": ("ended", end(0, 3, 2, 2) + end(0, 2, 0, 3) + gone(0, 2, 3) + end(0, 2, 0, 2)
                                           + end(1, 3, 2, 4)),
})


def run(quint, directory, trace, steps, seed, root, recipe):
    """Write one trace of `steps` steps in `root`; a recipe restricts the scheduler to its schedule."""
    case = SimpleNamespace(name=trace.name, mutations=[], extra="", recipe=recipe,
                           settings={"BOUND": str(steps), "ROOT": endbind_check.ROOTS[root]})
    directory.mkdir(parents=True)
    for filename, text in endbind_check.inputs(case, SOURCE).items():
        (directory / filename).write_text(text)
    step = ["--step", "recipe"] if recipe else []
    subprocess.run([quint, "run", "case.qnt", "--main", "endbindCase", *step, "--backend", "typescript", "--mbt",
                    "--invariant", "safety", "--seed", hex(seed), "--max-samples", "1", "--max-steps", str(steps),
                    "--n-traces", "1", "--out-itf", str(trace)], cwd=directory, check=True, timeout=120,
                   stdout=subprocess.DEVNULL)
    return json.loads(trace.read_text())


def fixtures():
    """Each committed trace: its model and the root, seed, step count and, for a directed trace, the recipe it
    records under `#meta.endbind`."""
    declared = {name: {"root": root, "seed": hex(0x3154), "steps": len(recipe), "recipe": recipe}
                for name, (root, recipe) in RECIPES.items()}
    declared.update({f"step_{root}_{seed:x}": {"root": root, "seed": hex(seed), "steps": STEPS}
                     for root, seeds in SEEDS.items() for seed in seeds})
    return {name: ("endbind.qnt", metadata) for name, metadata in declared.items()}


def generate(quint, output):
    seen = []
    for name, (model, metadata) in fixtures().items():
        trace = output / (name + ".itf.json")
        steps = metadata["steps"]
        data = run(quint, output / name, trace, steps, int(metadata["seed"], 16), metadata["root"], metadata.get("recipe"))
        if len(data["states"]) != steps + 1:
            raise ValueError(f"{name}: the trace stopped before its final action")
        if data["states"] in seen:
            raise ValueError(f"{name}: the trace repeats another trace's states")
        seen.append(data["states"])
        digest = hashlib.sha256((SOURCE / model).read_bytes()).hexdigest()
        # The run's timestamps differ between runs and carry no state.
        data["#meta"] = {"format": data["#meta"]["format"], "endbind": {"model_sha256": digest, **metadata}}
        trace.write_text(json.dumps(data, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--quint", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    generate(args.quint, args.output.resolve())
